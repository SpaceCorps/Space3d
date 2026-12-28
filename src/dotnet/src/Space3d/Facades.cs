using System.Numerics;

namespace Space3d;

/// <summary>What the player presses. Name the controls in <see cref="Game.Setup"/>.</summary>
public static unsafe class Input
{
    /// <summary>Make a stick of keys: arrows, WASD, or both.</summary>
    public static void Stick(string name, params ReadOnlySpan<Keys> keys)
    {
        var action = World.Current.Action(name, true);
        foreach (var four in keys)
        {
            Engine.Current.Bind(action, Wire.PartLeft, four.Left);
            Engine.Current.Bind(action, Wire.PartRight, four.Right);
            Engine.Current.Bind(action, Wire.PartUp, four.Up);
            Engine.Current.Bind(action, Wire.PartDown, four.Down);
        }
    }

    /// <summary>Let a finger be this stick too: it is dragged from where it came down.</summary>
    public static void Drag(string name) => Engine.Current.Bind(World.Current.Action(name, true), Wire.PartDrag, null);

    /// <summary>Make a button of one or more keys or mouse buttons.</summary>
    public static void Button(string name, params ReadOnlySpan<Key> keys)
    {
        var action = World.Current.Action(name, true);
        foreach (var key in keys) Engine.Current.Bind(action, Wire.PartButton, key);
    }

    /// <summary>
    /// A button on the screen that a finger or the mouse presses, for the control <paramref name="name"/>: read it
    /// with <see cref="Pressed"/>, <see cref="Held"/> and <see cref="Released"/>, together with any keys that
    /// <see cref="Button"/> gave it. It stays until it is removed, and asking again changes it.
    /// </summary>
    public static void ScreenButton(string name, string label, Corner corner = Corner.BottomRight) =>
        World.Current.ScreenButton(name, label, corner);

    /// <summary>Take the button of <see cref="ScreenButton"/> off the screen.</summary>
    public static void RemoveScreenButton(string name) => World.Current.ScreenButton(name, "", Corner.BottomRight);

    /// <summary>Where the stick is: right is +X, up is +Y, never longer than 1.</summary>
    public static Vector2 Stick(string name)
    {
        var action = Read(name);
        var stick = new Vector2(action->X, action->Y);
        var length = stick.Length();
        return length > 1 ? stick / length : stick;
    }

    /// <summary>The button is down.</summary>
    public static bool Held(string name) => (Read(name)->Bits & Wire.Held) != 0;

    /// <summary>The button went down: true for one tick for each press.</summary>
    public static bool Pressed(string name) => (Read(name)->Bits & Wire.Pressed) != 0;

    /// <summary>The button went up: true for one tick.</summary>
    public static bool Released(string name) => (Read(name)->Bits & Wire.Released) != 0;

    /// <summary>Where the mouse was last, in pixels from the left and from the top of the picture.</summary>
    public static Vector2 Mouse => new(Engine.Current.Header->MouseX, Engine.Current.Header->MouseY);

    /// <summary>How wide and high the picture is, in pixels.</summary>
    public static Vector2 ScreenSize => new(Engine.Current.Header->Width, Engine.Current.Header->Height);

    static Action* Read(string name) => Engine.Current.Actions + World.Current.Action(name, false);
}

/// <summary>The clock of the game, in fixed ticks.</summary>
public static unsafe class Time
{
    /// <summary>Seconds of one tick.</summary>
    public static float Step => Engine.Current.Header->Step;

    /// <summary>Ticks since the game started.</summary>
    public static int Tick => World.Current.Tick;

    /// <summary>Seconds since the game started.</summary>
    public static float Now => Tick * Step;
}

/// <summary>What a ray met.</summary>
/// <param name="Hit">It met something.</param>
/// <param name="Distance">How far from the start.</param>
/// <param name="Point">Where.</param>
/// <param name="Normal">Away from the surface there, 1 long.</param>
public readonly record struct RayHit(bool Hit, float Distance, Vector3 Point, Vector3 Normal)
{
    // Numbers and no object, so that `stackalloc RayHit[8]` works.
    internal uint Slot { get; init; }
    internal uint Generation { get; init; }

    /// <summary>The thing, or null when nothing was hit.</summary>
    public Entity? Entity => World.Current.At(Slot, Generation);
}

/// <summary>A ray to cast.</summary>
public readonly record struct Ray(Vector3 From, Vector3 Direction, float Length)
{
    /// <summary>A ray that goes through one thing, mostly the one that asks.</summary>
    public Ray(Vector3 from, Vector3 direction, float length, Entity? ignore) : this(from, direction, length) =>
        Ignored = ignore is { Alive: true } ? (uint)ignore.Slot + 1 : 0;

    /// <summary>Slot + 1, or 0.</summary>
    internal uint Ignored { get; init; }
}

/// <summary>Questions to the physics, as it is after the step of this tick.</summary>
public static unsafe class Physics
{
    const int RequestWords = 8, AnswerWords = 9;

    /// <summary>The most rays in one question.</summary>
    public const int MostRays = Wire.CallBytes / 4 / AnswerWords - 1;

    public static RayHit Ray(Vector3 from, Vector3 direction, float length, Entity? ignore = null)
    {
        var ray = new Ray(from, direction, length, ignore);
        RayHit hit = default;
        Rays(new ReadOnlySpan<Ray>(in ray), new Span<RayHit>(ref hit));
        return hit;
    }

    /// <summary>Many rays with one question: much cheaper than one by one.</summary>
    public static void Rays(ReadOnlySpan<Ray> rays, Span<RayHit> hits)
    {
        if (rays.Length > MostRays) throw new ArgumentException($"At most {MostRays} rays at once.");
        var engine = Engine.Current;
        engine.CallWords[0] = (uint)rays.Length;
        var words = engine.CallFloats + 1;
        for (var i = 0; i < rays.Length; i++, words += RequestWords)
        {
            var ray = rays[i];
            *(Vector3*)words = ray.From;
            *(Vector3*)(words + 3) = ray.Direction;
            words[6] = ray.Length;
            ((uint*)words)[7] = ray.Ignored;
        }
        engine.Ask(Op.Rays, 4 + rays.Length * RequestWords * 4);
        words = engine.CallFloats + 1;
        for (var i = 0; i < rays.Length; i++, words += AnswerWords)
        {
            var slot = ((uint*)words)[0];
            if (slot == 0)
            {
                hits[i] = default;
                continue;
            }
            // No thing has generation 0: what C# cannot name has none.
            hits[i] = new RayHit(true, words[2], *(Vector3*)(words + 3), *(Vector3*)(words + 6)) { Slot = slot - 1, Generation = ((uint*)words)[1] };
        }
    }
}

/// <summary>Sounds from files.</summary>
public static class Sound
{
    public static void Play(string file, float volume = 1, float pitch = 1) => Engine.Current.Sound(file, volume, pitch);
}

/// <summary>Texts on the screen. Each has a name and stays until it is changed or removed.</summary>
public static class Ui
{
    public static void Text(string name, string text, Corner corner = Corner.TopLeft, float size = 24, Colour? colour = null) =>
        World.Current.Text(name, text, corner, size, colour ?? Colour.White);

    public static void Remove(string name) => World.Current.Text(name, "", Corner.TopLeft, 24, Colour.White);
}

/// <summary>The program that the game runs in.</summary>
public static class App
{
    /// <summary>
    /// Close the game: the window of a desktop game, or an Android app. An iPhone app and a web page do not close
    /// themselves, and stay. Called from <see cref="Game.Paused"/>, it closes the app when that is back.
    /// </summary>
    public static void Quit()
    {
        // Null on a server of a multiplayer game: there is nothing to close there.
        if (Engine.Current is { }) World.Current.Quit();
    }
}

/// <summary>Light from everywhere.</summary>
public static class Light
{
    public static void Ambient(Colour colour, float intensity) => Engine.Current.Ambient(colour, intensity);
}

/// <summary>Random numbers that are the same in every run of the game.</summary>
public static class Rng
{
    public static float Range(float from, float to) => World.Current.Random.Range(from, to);
    public static int Below(int count) => World.Current.Random.Below(count);
}

/// <summary>Lines for the console.</summary>
public static class Log
{
    public static void Info(string line)
    {
        // Null on a server of a multiplayer game: there is no engine of a shell there.
        if (Engine.Current is { } engine) engine.Log(0, line);
        else Console.WriteLine(line);
    }

    public static void Warn(string line)
    {
        if (Engine.Current is { } engine) engine.Log(1, line);
        else Console.Error.WriteLine(line);
    }
}
