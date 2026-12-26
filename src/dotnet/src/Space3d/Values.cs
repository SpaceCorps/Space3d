using System.Numerics;

namespace Space3d;

/// <summary>A linear colour.</summary>
public readonly record struct Colour(float R, float G, float B, float A = 1f)
{
    public static readonly Colour White = new(1, 1, 1);
}

/// <summary>Keys, by their place on a US keyboard, and the buttons of the mouse.</summary>
public enum Key
{
    KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM,
    KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ArrowLeft, ArrowRight, ArrowUp, ArrowDown, Space, Enter, Escape, Tab, Backspace, ShiftLeft, ControlLeft,
    MouseLeft, MouseRight, MouseMiddle,
}

/// <summary>Four keys that work as a stick.</summary>
public readonly record struct Keys(Key Left, Key Right, Key Up, Key Down)
{
    public static readonly Keys Wasd = new(Key.KeyA, Key.KeyD, Key.KeyW, Key.KeyS);
    public static readonly Keys Arrows = new(Key.ArrowLeft, Key.ArrowRight, Key.ArrowUp, Key.ArrowDown);
}

/// <summary>Directions in the world.</summary>
public static class Dir
{
    public static readonly Vector3 Up = new(0, 1, 0);
    public static readonly Vector3 Down = new(0, -1, 0);
}

/// <summary>Maths that gives the same bits everywhere (<c>Vector3.Lerp</c> does not promise that).</summary>
public static class Maths
{
    public static float Clamp01(float t) => t < 0 ? 0 : t > 1 ? 1 : t;

    public static float Lerp(float from, float to, float t) => from + (to - from) * Clamp01(t);

    public static Vector3 Lerp(Vector3 from, Vector3 to, float t)
    {
        t = Clamp01(t);
        return new(from.X + (to.X - from.X) * t, from.Y + (to.Y - from.Y) * t, from.Z + (to.Z - from.Z) * t);
    }
}

/// <summary>Random numbers from the seed of the game: the same game, the same numbers.</summary>
internal sealed class Random32(uint seed)
{
    uint state = seed == 0 ? 1 : seed;

    /// <summary>From 0 up to, not including, 1.</summary>
    public float Next()
    {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        return (state >> 8) * (1f / 16777216f);
    }

    public float Range(float from, float to) => from + (to - from) * Next();

    /// <summary>A whole number from 0 up to, not including, <paramref name="count"/>.</summary>
    public int Below(int count) => (int)(Next() * count);
}
