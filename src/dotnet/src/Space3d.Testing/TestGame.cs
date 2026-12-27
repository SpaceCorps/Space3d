using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Testing;

/// <summary>
/// A game without a window. The same keys at the same ticks give the same world, bit for bit.
/// It is no sandbox: the code of the game runs with all rights of this process. A game that somebody else wrote
/// belongs into a container of its own, without secrets and without a network.
/// </summary>
/// <remarks>Games on several threads take turns: the library knows one running game at a time.</remarks>
public sealed unsafe class TestGame : IDisposable
{
    static readonly Lock Turn = new();
    nint app;
    readonly GCHandle self;
    readonly Session session;
    /// <summary>Where each finger on the screen is.</summary>
    readonly Dictionary<int, System.Numerics.Vector2> fingers = [];
    bool touchAsMouse;

    /// <summary>A game with the files in the folder <c>assets</c> of its own folder.</summary>
    public TestGame(Assembly game, string folder, uint seed = 1) : this(game, Files(folder), seed) { }

    static IEnumerable<(string, byte[])> Files(string folder) =>
        Directory.GetFiles(Path.Combine(folder, "assets"), "*", SearchOption.AllDirectories)
            .Select(file => (Path.GetRelativePath(folder, file).Replace('\\', '/'), File.ReadAllBytes(file)));

    public TestGame(Assembly game, IEnumerable<(string Path, byte[] Bytes)> files, uint seed = 1)
    {
        self = GCHandle.Alloc(this);
        using var turn = Turn.EnterScope();
        app = Native.s3d_new(&Start, &Tick, GCHandle.ToIntPtr(self));
        session = new Session(new Engine(Native.s3d_region(app), &Ask));
        session.Use(game, seed);
        foreach (var (path, bytes) in files)
        {
            var name = Encoding.UTF8.GetBytes(path);
            fixed (byte* pathStart = name, start = bytes)
                Native.s3d_file(app, pathStart, (uint)name.Length, start, (uint)bytes.Length);
        }
        Restart();
    }

    static TestGame Of(nint who) => (TestGame)GCHandle.FromIntPtr(who).Target!;

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Start(nint who) => Of(who).session.Start();

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static int Tick(nint who) => Of(who).session.Tick();

    static int Ask(uint op, int length) => Native.s3d_call(op, (uint)length);

    /// <summary>The engine, while it is there.</summary>
    nint App => app != 0 ? app : throw new ObjectDisposedException(nameof(TestGame));

    World Playing => session.World ?? throw new InvalidOperationException(app == 0 ? "The game is disposed." : $"No game runs. {session.Error}");

    /// <summary>What went wrong. Empty while all is well.</summary>
    public string Error => session.Error;

    /// <summary>What went wrong while the game plays on, like a sound that is not there. Each is given once.</summary>
    public string[] Problems()
    {
        List<string> all = [];
        var text = stackalloc byte[1000];
        while (Native.s3d_problem(App, text, 1000) is > 0 and var length) all.Add(Encoding.UTF8.GetString(text, (int)length));
        return [.. all];
    }

    public Counts Counts => *(Counts*)Native.s3d_numbers(App);

    public TGame Game<TGame>() where TGame : Game => (TGame)Playing.Game;
    /// <summary>The game, when its class is only known by name: compiled from text.</summary>
    public Game AnyGame => Playing.Game;
    public Entity Find(string name) => Playing.Find(name);
    public IEnumerable<Entity> AllThings => Playing.Things.Where(thing => thing.Alive);
    public bool Has(string name) => Playing.Things.Exists(thing => thing.Alive && thing.Name == name);

    /// <summary>Begin again, with the next step.</summary>
    public void Restart() => Native.s3d_begin(App);

    /// <summary>Run this many ticks. False when the game does not play (any more).</summary>
    public bool Step(int ticks = 1)
    {
        using var turn = Turn.EnterScope();
        return Native.s3d_step(App, (uint)ticks) != 0;
    }

    /// <summary>The app leaves the screen, as a phone's does: <see cref="Space3d.Game.Paused"/> runs, and no tick.</summary>
    public void Pause() => Away(1);
    /// <summary>The app comes back: <see cref="Space3d.Game.Resumed"/> runs.</summary>
    public void Resume() => Away(0);
    /// <summary>The game asked to be closed with <see cref="Space3d.App.Quit"/>.</summary>
    public bool QuitAsked => Playing.QuitAsked;

    void Away(uint away)
    {
        using var turn = Turn.EnterScope();
        Native.s3d_background(App, away);
    }

    /// <summary>
    /// The middle of the button that <see cref="Space3d.Input.ScreenButton"/> put on the screen, in pixels of a
    /// picture of 1280 by 720; null until a tick has placed it.
    /// </summary>
    public System.Numerics.Vector2? ButtonCentre(string name)
    {
        var at = stackalloc float[2];
        if (Native.s3d_button(App, (uint)Playing.Action(name, false), at) == 0) return null;
        return new System.Numerics.Vector2(at[0], at[1]);
    }

    public void Down(Key key) => Press(key, 1);
    public void Up(Key key) => Press(key, 0);

    /// <summary>Move the mouse. In pixels from the top left of a picture of 1280 by 720.</summary>
    public void Mouse(System.Numerics.Vector2 at) => Native.s3d_mouse(App, at.X, at.Y);

    /// <summary>
    /// A finger is the mouse too (<see cref="Key.MouseLeft"/>, <see cref="Space3d.Input.Mouse"/>), as in a phone's
    /// app, but not one on a button of <see cref="Space3d.Input.ScreenButton"/>. Off, as on a desktop, until it is
    /// set.
    /// </summary>
    public bool TouchAsMouse
    {
        get => touchAsMouse;
        set
        {
            Native.s3d_touch_mouse(App, value ? 1u : 0u);
            touchAsMouse = value;
        }
    }

    /// <summary>
    /// Put a finger on the screen, or move it if it is there. In pixels; up is -Y. Each <paramref name="number"/> is
    /// another finger.
    /// </summary>
    public void Finger(System.Numerics.Vector2 at, int number = 0)
    {
        Native.s3d_finger(App, (uint)number, fingers.ContainsKey(number) ? 1u : 0u, at.X, at.Y);
        fingers[number] = at;
    }

    public void LiftFinger(int number = 0)
    {
        if (fingers.Remove(number, out var at)) Native.s3d_finger(App, (uint)number, 2, at.X, at.Y);
    }

    void Press(Key key, uint down)
    {
        var name = Encoding.UTF8.GetBytes(key.ToString());
        fixed (byte* start = name)
            if (Native.s3d_key(App, start, (uint)name.Length, down) == 0) throw new ArgumentException($"The engine has no key {key}.");
    }

    /// <summary>A number over the exact bits of everything in the engine and in the fields of the behaviours.</summary>
    public ulong Fingerprint()
    {
        var hash = Native.s3d_fingerprint(App);
        void Eat(uint word) => hash = (hash ^ word) * 0x100000001b3;
        foreach (var thing in Playing.Things)
        {
            if (!thing.Alive) continue;
            foreach (var one in thing.Behaviours.Cast<object>().Append(AnyGame))
                for (var type = one.GetType(); type != typeof(Behaviour) && type != typeof(Game) && type != null; type = type.BaseType)
                    foreach (var field in type.GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly))
                        switch (field.GetValue(one))
                        {
                            case int value: Eat((uint)value); break;
                            case bool value: Eat(value ? 1u : 0u); break;
                            case float value: Eat(BitConverter.SingleToUInt32Bits(value)); break;
                            case System.Numerics.Vector3 value:
                                for (var i = 0; i < 3; i++) Eat(BitConverter.SingleToUInt32Bits(value[i]));
                                break;
                            case string value: foreach (var letter in value) Eat(letter); break;
                        }
        }
        return hash;
    }

    public void Dispose()
    {
        if (app == 0) return;
        using var turn = Turn.EnterScope();
        // First, so that whoever kept a thing finds it gone and does not read memory that is free.
        session.End();
        Native.s3d_free(app);
        app = 0;
        self.Free();
    }
}
