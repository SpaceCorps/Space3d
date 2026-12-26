using System.Numerics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Hosting;

/// <summary>
/// One game in the engine's window. The program says which game with <see cref="Use"/> and calls <see cref="Run"/>,
/// and the engine calls the game back.
/// </summary>
public sealed unsafe class GameHost
{
    /// <summary>The engine library, as the calls of this library name it.</summary>
    public const string Library = Native.Library;

    GCHandle self;
    nint app;
    /// <summary>What the running frame is told through; 0 between frames.</summary>
    nint mail;
    Engine? engine;
    Session? session;
    LoadedGame? game;
    /// <summary>What the game shares on the network, when it is a multiplayer game.</summary>
    NetProtocol? protocol;
    Counts* numbers;
    Counts last;
    readonly List<string> problems = [];
    string refused = "", told = "", shown = "";

    /// <summary>Of a multiplayer game: the server's address and the player's name. They win over the game's own.</summary>
    public string? Server { get; init; }
    public string? PlayerName { get; init; }
    /// <summary>
    /// Where this device keeps the accounts of multiplayer games. Empty when there is no such place: then an account
    /// lasts one run.
    /// </summary>
    public string DataFolder { get; init; } = "";
    /// <summary>What the random numbers start from, instead of the seed of the game.</summary>
    public uint? Seed { get; init; }
    /// <summary>Where the lines about what happens go.</summary>
    public Action<string> Tell { get; init; } = line => Console.Error.WriteLine($"space3d: {line}");
    /// <summary>
    /// Called once a frame, before its tick. Only in it, <see cref="Ticks"/>, <see cref="Press"/> and
    /// <see cref="MoveMouse"/> act on that frame.
    /// </summary>
    public System.Action? EachFrame { get; init; }

    /// <summary>
    /// The game to play: given before <see cref="Run"/>, or in <see cref="EachFrame"/> in place of the one that plays,
    /// and then it starts with this frame. It throws when the game cannot be played, and the one before stays.
    /// </summary>
    public void Use(LoadedGame next)
    {
        var running = app == 0 ? 0 : Mail;
        var shared = NetProtocol.IfAny(next.Code);
        // The engine's network is made with the window.
        if (running != 0 && !(shared?.Description ?? []).AsSpan().SequenceEqual(protocol?.Description ?? []))
            throw new InvalidOperationException("What the game shares on the network changed: start the player again.");
        (game, protocol, refused) = (next, shared, "");
        problems.Clear();
        if (running != 0) Begin(running);
    }

    /// <summary>A line about what happens. It never fails: there is nowhere to say that it did.</summary>
    public void Say(string line)
    {
        try
        {
            Tell(line);
        }
        catch (Exception) { }
    }

    /// <summary>Why there is no game, or no newer one: told, and shown over the picture until a game is used.</summary>
    public void Refuse(string why)
    {
        refused = why;
        Say(why);
    }

    /// <summary>
    /// Open the window and play until it is closed; once, and on a desktop on the first thread of the program. The
    /// exit code of a program: 0, 1 when the game stopped with an error, and 2 when it could not be played.
    /// </summary>
    public int Run()
    {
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
            Say(Encoding.UTF8.GetString(room, (int)why));
            return 2;
        }
        engine = new Engine(Native.s3d_region(app), &Ask)
        {
            Networked = protocol != null,
            Server = Server,
            PlayerName = PlayerName,
            DataFolder = DataFolder,
        };
        session = new Session(engine);
        numbers = (Counts*)Native.s3d_numbers(app);
        if (game != null) Begin(0);
        var length = Native.s3d_run(app, &Frame, GCHandle.ToIntPtr(self), room, 1000);
        app = 0;
        self.Free();
        if (length > 0)
        {
            Say(Encoding.UTF8.GetString(room, (int)length));
            return 2;
        }
        var stopped = session.Error.Length > 0 ? ", stopped by an error" : "";
        Say($"{last.Ticks:0} ticks, {last.Things:0} things, {last.Sounds:0} sounds{stopped}");
        return session.Error.Length > 0 ? 1 : game == null ? 2 : 0;
    }

    /// <summary>In <see cref="EachFrame"/>: the ticks since the game began.</summary>
    public uint Ticks => Native.s3d_mail_ticks(Mail);

    /// <summary>In <see cref="EachFrame"/>: press or release a key or a mouse button, before the tick.</summary>
    public void Press(Key key, bool down)
    {
        var name = Encoding.UTF8.GetBytes(key.ToString());
        fixed (byte* start = name) Native.s3d_mail_key(Mail, start, (uint)name.Length, down ? 1u : 0u);
    }

    /// <summary>In <see cref="EachFrame"/>: move the mouse, in pixels from the top left, before the tick.</summary>
    public void MoveMouse(Vector2 to) => Native.s3d_mail_mouse(Mail, to.X, to.Y);

    nint Mail => mail != 0 ? mail : throw new InvalidOperationException("This is for EachFrame only.");

    /// <summary>Give the engine the files and begin the game: before the loop (0), or with a frame.</summary>
    void Begin(nint frame)
    {
        foreach (var (path, bytes) in game!.Files) File(frame, path, bytes);
        engine!.GameServer = game.Server;
        session!.Use(game.Code, Seed ?? game.Seed);
        told = "";
        if (frame == 0) Native.s3d_begin(app);
        else Native.s3d_mail_begin(frame);
    }

    void File(nint frame, string path, byte[] bytes)
    {
        var name = Encoding.UTF8.GetBytes(path);
        fixed (byte* at = name, start = bytes)
        {
            if (frame == 0) Native.s3d_file(app, at, (uint)name.Length, start, (uint)bytes.Length);
            else Native.s3d_mail_file(frame, at, (uint)name.Length, start, (uint)bytes.Length);
        }
    }

    static GameHost Of(nint who) => (GameHost)GCHandle.FromIntPtr(who).Target!;

    // The engine calls these three, and .NET ends the program on the spot if an exception gets out of one.

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Start(nint who)
    {
        GameHost? host = null;
        try
        {
            host = Of(who);
            return host.Ended(host.session!.Start());
        }
        catch (Exception failed)
        {
            host?.Say(failed.ToString());
            return 1;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Tick(nint who)
    {
        GameHost? host = null;
        try
        {
            host = Of(who);
            return host.Ended(host.session!.Tick());
        }
        catch (Exception failed)
        {
            host?.Say(failed.ToString());
            return 1;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Frame(nint who, nint mail)
    {
        GameHost? host = null;
        try
        {
            host = Of(who);
            host.Each(mail);
        }
        catch (Exception failed)
        {
            host?.Say(failed.ToString());
        }
        return 1;
    }

    // The input and the movement of a multiplayer game, which the engine asks for in its own tick.

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Sample(nint who, byte* to, uint room)
    {
        GameHost? host = null;
        try
        {
            host = Of(who);
            return (uint)host.session!.Sample(new Span<byte>(to, (int)room));
        }
        catch (Exception failed)
        {
            host?.Say(failed.ToString());
            return 0;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Movement(nint who, uint movement, byte* input, uint inputLength, Pose* pose, byte* state, uint stateLength, float dt, byte* error, uint errorRoom)
    {
        try
        {
            var host = Of(who);
            host.session!.Move(host.protocol!, movement, new ReadOnlySpan<byte>(input, (int)inputLength), ref *pose,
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
            Say($"the game stopped: {told}");
        }
        return code;
    }

    /// <summary>Once a frame, before its tick.</summary>
    void Each(nint frame)
    {
        last = *numbers;
        mail = frame;
        try
        {
            EachFrame?.Invoke();
        }
        finally
        {
            mail = 0;
        }
        var words = stackalloc byte[1000];
        while (Native.s3d_mail_problem(frame, words, 1000) is > 0 and var length)
        {
            var problem = Encoding.UTF8.GetString(words, (int)length);
            // Each once: a missing sound is one again in every tick.
            if (problems.Contains(problem)) continue;
            problems.Add(problem);
            if (problems.Count > 5) problems.RemoveAt(0);
        }
        Show(frame);
    }

    /// <summary>What went wrong, over the picture.</summary>
    void Show(nint frame)
    {
        var text = string.Join('\n', new[] { refused, session!.Error }.Concat(problems).Where(part => part.Length > 0));
        if (text == shown) return;
        shown = text;
        var bytes = Encoding.UTF8.GetBytes(text);
        fixed (byte* start = bytes) Native.s3d_mail_message(frame, start, (uint)bytes.Length);
    }
}
