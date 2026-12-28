// What the server and every player of the arena know: what is sent, and how a player moves.

/// <summary>What a player holds down, sent to the server with every tick.</summary>
[NetInput]
public struct Walk
{
    public Vector2 Stick;
}

/// <summary>On each player's thing, for everyone: how often they greeted.</summary>
[Replicated]
public struct Score
{
    public int Greetings;
}

/// <summary>A player greets everyone.</summary>
[NetMessage(SentBy.Client)]
public struct Greet
{
    [MaxLength(80)] public string Words;
}

/// <summary>The server tells everyone who greeted.</summary>
[NetMessage(SentBy.Server)]
public struct Greeted
{
    public NetEntity Who;
    // A name has at most 32 characters, and some of them count twice.
    [MaxLength(64)] public string Name;
    [MaxLength(80)] public string Words;
}

public static class Rules
{
    /// <summary>Half the side of the floor.</summary>
    public const float Half = 7.5f;

    /// <summary>
    /// The same on the server and on the player's own screen, which does not wait for the server: so it uses only
    /// what it is given.
    /// </summary>
    [Movement]
    public static void Move(in Walk walk, ref Pose pose, float dt)
    {
        var stick = walk.Stick;
        if (stick.LengthSquared() > 1) stick = Vector2.Normalize(stick);
        var at = pose.Position + new Vector3(stick.X, 0, -stick.Y) * 5 * dt;
        pose.Position = new Vector3(Math.Clamp(at.X, -Half, Half), at.Y, Math.Clamp(at.Z, -Half, Half));
    }
}
