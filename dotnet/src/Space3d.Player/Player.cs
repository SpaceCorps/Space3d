using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;

namespace Space3d.Player;

/// <summary>What the command line asks for.</summary>
internal sealed record Options(string Folder, bool Watch, List<Step> Steps, uint? Seed)
{
    /// <summary>Of a multiplayer game: the server's address, and the player's name.</summary>
    public string? Server { get; init; }
    public string? Name { get; init; }
}

/// <summary>The game in its window: the engine calls <see cref="Start"/>, <see cref="Tick"/> and <see cref="Frame"/>.</summary>
internal sealed unsafe class Player
{
    readonly Options options;
    readonly string? bundle;
    GCHandle self;
    nint app;
    Engine? engine;
    Session? session;
    GameFolder? game;
    /// <summary>What the game shares on the network, when it is a multiplayer game.</summary>
    NetProtocol? protocol;
    Counts* numbers;
    Counts last;
    readonly List<string> problems = [];
    string error = "", told = "", shown = "";
    int step;
    // --watch: what was loaded, what the folder held at the last look, and when to look again.
    string loaded = "", seen = "";
    readonly Stopwatch looked = Stopwatch.StartNew();

    public Player(Options options, string? bundle)
    {
        this.options = options;
        this.bundle = bundle;
    }

    /// <summary>Open the window and play until it is closed. The exit code of the program.</summary>
    public int Run()
    {
        TryLoad();
        if (game == null && Unattended && !options.Watch) return 2;
        self = GCHandle.Alloc(this);
        var title = Encoding.UTF8.GetBytes(game?.Title ?? "Space3d");
        var room = stackalloc byte[1000];
        uint why = 0;
        fixed (byte* start = title, description = protocol?.Description)
        {
            var network = new NetSetup
            {
                Protocol = description,
                ProtocolLength = (uint)(protocol?.Description.Length ?? 0),
                Input = &Sample,
                Movement = &Movement,
                Context = GCHandle.ToIntPtr(self),
            };
            app = Native.s3d_window(&Start, &Tick, GCHandle.ToIntPtr(self), start, (uint)title.Length,
                protocol == null ? null : &network, room, 1000, &why);
        }
        if (app == 0)
        {
            self.Free();
            Console.Error.WriteLine($"space3d player: {Encoding.UTF8.GetString(room, (int)why)}");
            return 2;
        }
        engine = new Engine(Native.s3d_region(app), &Ask)
        {
            Networked = protocol != null,
            Server = options.Server,
            PlayerName = options.Name,
            DataFolder = DataFolder(),
        };
        session = new Session(engine);
        numbers = (Counts*)Native.s3d_numbers(app);
        if (game != null)
        {
            foreach (var (path, bytes) in game.Files) File(0, path, bytes);
            engine.GameServer = game.Server;
            session.Use(game.Code, options.Seed ?? game.Seed);
            Native.s3d_begin(app);
        }
        var length = Native.s3d_run(app, &Frame, GCHandle.ToIntPtr(self), room, 1000);
        app = 0;
        self.Free();
        if (length > 0)
        {
            Console.Error.WriteLine($"space3d player: {Encoding.UTF8.GetString(room, (int)length)}");
            return 2;
        }
        var stopped = session.Error.Length > 0 ? ", stopped by an error" : "";
        Console.Error.WriteLine($"space3d player: {last.Ticks:0} ticks, {last.Things:0} things, {last.Sounds:0} sounds{stopped}");
        return session.Error.Length > 0 ? 1 : game == null ? 2 : 0;
    }

    /// <summary>
    /// Where this device keeps the accounts of multiplayer games: SPACE3D_DATA_DIR, or else Space3d in the user's
    /// local data. Empty when there is no such place: then an account lasts one run.
    /// </summary>
    static string DataFolder()
    {
        if (Environment.GetEnvironmentVariable("SPACE3D_DATA_DIR") is { Length: > 0 } given) return Path.GetFullPath(given);
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        return local.Length > 0 ? Path.Combine(local, "Space3d") : "";
    }

    /// <summary>Nobody watches: a run for a check, which ends by itself.</summary>
    static bool Unattended =>
        Environment.GetEnvironmentVariable("SPACE3D_HEADLESS") is { Length: > 0 } headless && headless != "0"
        || Environment.GetEnvironmentVariable("SPACE3D_EXIT_AFTER_FRAMES") is { Length: > 0 };

    void TryLoad()
    {
        try
        {
            loaded = seen = GameFolder.Stamp(options.Folder);
            var next = GameFolder.Load(options.Folder, bundle);
            var shared = NetProtocol.IfAny(next.Code);
            // The engine's network is made with the window.
            if (app != 0 && !(shared?.Description ?? []).AsSpan().SequenceEqual(protocol?.Description ?? []))
                throw new InvalidOperationException("What the game shares on the network changed: start the player again.");
            game?.Context.Unload();
            (game, protocol, error, step) = (next, shared, "", 0);
            problems.Clear();
        }
        catch (Exception failed)
        {
            error = failed switch
            {
                BadImageFormatException or FileLoadException => $"The game's dll cannot be loaded: {failed.Message}",
                JsonException => $"The game's game.json cannot be read: {failed.Message}",
                _ => failed.Message,
            };
            Tell(error);
        }
    }

    static Player Of(nint who) => (Player)GCHandle.FromIntPtr(who).Target!;

    // The engine calls these three, and .NET ends the program on the spot if an exception gets out of one.

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Start(nint who)
    {
        try
        {
            var player = Of(who);
            return player.Ended(player.session!.Start());
        }
        catch (Exception failed)
        {
            Tell(failed.ToString());
            return 1;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Tick(nint who)
    {
        try
        {
            var player = Of(who);
            return player.Ended(player.session!.Tick());
        }
        catch (Exception failed)
        {
            Tell(failed.ToString());
            return 1;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Frame(nint who, nint mail)
    {
        try
        {
            Of(who).Each(mail);
        }
        catch (Exception failed)
        {
            Tell(failed.ToString());
        }
        return 1;
    }

    /// <summary>A line for the terminal or the log. It never fails: there is nowhere to say that it did.</summary>
    static void Tell(string line)
    {
        try
        {
            Console.Error.WriteLine($"space3d player: {line}");
        }
        catch (Exception) { }
    }

    // The input and the movement of a multiplayer game, which the engine asks for in its own tick.

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Sample(nint who, byte* to, uint room)
    {
        try
        {
            return (uint)Of(who).session!.Sample(new Span<byte>(to, (int)room));
        }
        catch (Exception failed)
        {
            Tell(failed.ToString());
            return 0;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Movement(nint who, uint movement, byte* input, uint inputLength, Pose* pose, byte* state, uint stateLength, float dt, byte* error, uint errorRoom)
    {
        try
        {
            var player = Of(who);
            player.session!.Move(player.protocol!, movement, new ReadOnlySpan<byte>(input, (int)inputLength), ref *pose,
                new Span<byte>(state, (int)stateLength), dt);
            return 0;
        }
        catch (Exception thrown)
        {
            return NetProtocol.Report(thrown, new Span<byte>(error, (int)errorRoom));
        }
    }

    static int Ask(uint op, int length) => Native.s3d_call(op, (uint)length);

    int Ended(int code)
    {
        if (code != 0 && session!.Error != told)
        {
            told = session.Error;
            Tell($"the game stopped: {told}");
        }
        return code;
    }

    /// <summary>Once a frame, before its tick.</summary>
    void Each(nint mail)
    {
        last = *numbers;
        var again = options.Watch && looked.ElapsedMilliseconds >= 250 && Watch(mail);
        // A game that starts again counts its ticks from 0, but only from the next frame on.
        if (!again && game != null) Play(mail);
        var words = stackalloc byte[1000];
        while (Native.s3d_mail_problem(mail, words, 1000) is > 0 and var length)
        {
            var problem = Encoding.UTF8.GetString(words, (int)length);
            // Each once: a missing sound is one again in every tick.
            if (problems.Contains(problem)) continue;
            problems.Add(problem);
            if (problems.Count > 5) problems.RemoveAt(0);
        }
        Show(mail);
    }

    /// <summary>The keys and the mouse that are due, before this tick.</summary>
    void Play(nint mail)
    {
        var ticks = Native.s3d_mail_ticks(mail);
        for (; step < options.Steps.Count && options.Steps[step].Tick <= ticks; step++)
        {
            var next = options.Steps[step];
            if (next.Mouse is { } at) Native.s3d_mail_mouse(mail, at.X, at.Y);
            if (next.Key is not { } key) continue;
            var name = Encoding.UTF8.GetBytes(key.ToString());
            fixed (byte* start = name) Native.s3d_mail_key(mail, start, (uint)name.Length, next.Down ? 1u : 0u);
        }
    }

    /// <summary>
    /// --watch: load the game again once its files stand still after a change. True when it was loaded.
    /// </summary>
    bool Watch(nint mail)
    {
        looked.Restart();
        var now = GameFolder.Stamp(options.Folder);
        // Two equal looks: a build may still be writing.
        var ready = now != loaded && now == seen && now.Length > 0;
        seen = now;
        if (!ready) return false;
        var before = game;
        TryLoad();
        if (game == null || game == before) return false;
        foreach (var (path, bytes) in game.Files) File(mail, path, bytes);
        engine!.GameServer = game.Server;
        session!.Use(game.Code, options.Seed ?? game.Seed);
        told = "";
        Native.s3d_mail_begin(mail);
        Tell("the game was built again, and starts again");
        return true;
    }

    void File(nint mail, string path, byte[] bytes)
    {
        var name = Encoding.UTF8.GetBytes(path);
        fixed (byte* at = name, start = bytes)
        {
            if (mail == 0) Native.s3d_file(app, at, (uint)name.Length, start, (uint)bytes.Length);
            else Native.s3d_mail_file(mail, at, (uint)name.Length, start, (uint)bytes.Length);
        }
    }

    /// <summary>What went wrong, over the picture.</summary>
    void Show(nint mail)
    {
        var text = string.Join('\n', new[] { error, session!.Error }.Concat(problems).Where(part => part.Length > 0));
        if (text == shown) return;
        shown = text;
        var bytes = Encoding.UTF8.GetBytes(text);
        fixed (byte* start = bytes) Native.s3d_mail_message(mail, start, (uint)bytes.Length);
    }
}
