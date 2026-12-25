using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Player;

/// <summary>What the command line asks for.</summary>
internal sealed record Options(string Folder, bool Watch, List<Step> Steps, uint? Seed);

/// <summary>The game in its window: the engine calls <see cref="Start"/>, <see cref="Tick"/> and <see cref="Frame"/>.</summary>
internal sealed unsafe class Player
{
    readonly Options options;
    readonly string? bundle;
    GCHandle self;
    nint app;
    Session? session;
    GameFolder? game;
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
        fixed (byte* start = title)
            app = Native.s3d_window(&Start, &Tick, GCHandle.ToIntPtr(self), start, (uint)title.Length);
        session = new Session(new Engine(Native.s3d_region(app), &Ask));
        numbers = (Counts*)Native.s3d_numbers(app);
        if (game != null)
        {
            foreach (var (path, bytes) in game.Files) File(0, path, bytes);
            session.Use(game.Code, options.Seed ?? game.Seed);
            Native.s3d_begin(app);
        }
        var room = stackalloc byte[1000];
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
            game?.Context.Unload();
            (game, error, step) = (next, "", 0);
            problems.Clear();
        }
        catch (Exception failed)
        {
            error = failed is BadImageFormatException or FileLoadException ? $"The game's dll cannot be loaded: {failed.Message}" : failed.Message;
            Console.Error.WriteLine($"space3d player: {error}");
        }
    }

    static Player Of(nint who) => (Player)GCHandle.FromIntPtr(who).Target!;

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Start(nint who) => Of(who).Ended(Of(who).session!.Start());

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Tick(nint who) => Of(who).Ended(Of(who).session!.Tick());

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Frame(nint who, nint mail)
    {
        try
        {
            Of(who).Each(mail);
        }
        catch (Exception failed)
        {
            Console.Error.WriteLine($"space3d player: {failed}");
        }
        return 1;
    }

    static int Ask(uint op, int length) => Native.s3d_call(op, (uint)length);

    int Ended(int code)
    {
        if (code != 0 && session!.Error != told)
        {
            told = session.Error;
            Console.Error.WriteLine($"space3d player: the game stopped: {told}");
        }
        return code;
    }

    /// <summary>Once a frame, before its tick.</summary>
    void Each(nint mail)
    {
        last = *numbers;
        if (options.Watch && looked.ElapsedMilliseconds >= 250) Watch(mail);
        else if (game != null) Play(mail);
        var words = stackalloc byte[1000];
        while (Native.s3d_mail_problem(mail, words, 1000) is > 0 and var length)
        {
            problems.Add(Encoding.UTF8.GetString(words, (int)length));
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

    /// <summary>--watch: load the game again once its files stand still after a change.</summary>
    void Watch(nint mail)
    {
        looked.Restart();
        var now = GameFolder.Stamp(options.Folder);
        // A build writes game.json last; two equal looks make sure that it is all written.
        var ready = now != loaded && now == seen && now.Length > 0;
        seen = now;
        if (!ready) return;
        var before = game;
        TryLoad();
        if (game == null || game == before) return;
        foreach (var (path, bytes) in game.Files) File(mail, path, bytes);
        session!.Use(game.Code, options.Seed ?? game.Seed);
        told = "";
        Native.s3d_mail_begin(mail);
        Console.Error.WriteLine("space3d player: the game was built again, and starts again");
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
