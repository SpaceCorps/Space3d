using System.Numerics;
using System.Runtime.InteropServices;

namespace Space3d;

// What a multiplayer game declares once, for its server and its client. NetProtocol reads it.

/// <summary>
/// A struct that the server puts on things and every player sees (<c>NetRoom.Set</c>). Its fields are flat: numbers,
/// bools, enums, vectors, quaternions, <see cref="Colour"/> and <see cref="NetEntity"/>. At most 256 bytes.
/// </summary>
[AttributeUsage(AttributeTargets.Struct)]
public sealed class ReplicatedAttribute : Attribute
{
    /// <summary>Only the player who controls the thing gets it.</summary>
    public bool OwnerOnly { get; set; }
}

/// <summary>
/// What a player holds down, sent with every tick: one struct per game, of flat fields, at most 64 bytes. When a
/// packet is lost the server repeats the last one, so a press that counts once (<c>Input.Pressed</c>) goes in a
/// message instead.
/// </summary>
[AttributeUsage(AttributeTargets.Struct)]
public sealed class NetInputAttribute : Attribute;

/// <summary>
/// A mode of the game, on its <see cref="NetRoom"/> class: what <see cref="Net.Connect"/> and <see cref="Net.Match"/>
/// ask for by name. <c>[NetMode("play", Players = 8)]</c> is rooms of up to 8 players, each on their own;
/// <c>[NetMode("duel", Teams = 2, TeamSize = 1)]</c> is matches of two teams of one player each. Without
/// <see cref="Players"/> or teams a room takes 16 players. A game without any has the one mode "play" with 16.
/// </summary>
[AttributeUsage(AttributeTargets.Class, AllowMultiple = true)]
public sealed class NetModeAttribute(string mode) : Attribute
{
    /// <summary>The name: 1 to 32 of <c>A-Z a-z 0-9 _ . -</c>.</summary>
    public string Mode { get; } = mode;

    /// <summary>
    /// The players that a room takes, on no team. A match of <see cref="Net.Match"/> starts when it is full, or
    /// after a minute with at least two.
    /// </summary>
    public int Players { get; set; }

    /// <summary>The teams of a match, with <see cref="TeamSize"/>. A match starts when every team is full.</summary>
    public int Teams { get; set; }

    /// <summary>The players of a team.</summary>
    public int TeamSize { get; set; }
}

/// <summary>Who may send a message.</summary>
public enum SentBy
{
    /// <summary>Players to the server.</summary>
    Client = 1,
    /// <summary>The server to players.</summary>
    Server = 2,
    Both = 3,
}

/// <summary>
/// A message: a struct of flat fields, and of strings and arrays with a <see cref="MaxLengthAttribute"/>.
/// </summary>
[AttributeUsage(AttributeTargets.Struct)]
public sealed class NetMessageAttribute(SentBy by) : Attribute
{
    public SentBy By { get; } = by;

    /// <summary>Arrives, in order. Otherwise it may be lost.</summary>
    public bool Reliable { get; set; } = true;
}

/// <summary>
/// How long a string or an array of a message may be: a string as its <c>Length</c> counts it, of which a player's
/// name can take 64 (it has at most 32 characters). Messages have at most 4096 bytes, so keep it short.
/// </summary>
[AttributeUsage(AttributeTargets.Field | AttributeTargets.Property | AttributeTargets.Parameter)]
public sealed class MaxLengthAttribute(int length) : Attribute
{
    public int Length { get; } = length;
}

/// <summary>A field that other players see change at once, not moved smoothly from one value to the next.</summary>
[AttributeUsage(AttributeTargets.Field | AttributeTargets.Property | AttributeTargets.Parameter)]
public sealed class SnapAttribute : Attribute;

/// <summary>
/// The movement of a player's thing: <c>static void Move(in MyInput input, ref Pose pose, ref MyState state, float
/// dt)</c>, or without the state. The server runs it, and the player's own client runs it at once, so that pressing
/// a key shows without waiting for the server. Use only what it is given: no statics, no random numbers, no time.
/// </summary>
[AttributeUsage(AttributeTargets.Method)]
public sealed class MovementAttribute : Attribute;

/// <summary>Where a networked thing is.</summary>
[StructLayout(LayoutKind.Sequential)]
public struct Pose
{
    public Vector3 Position;
    public Quaternion Rotation;
    public Vector3 Scale;

    public Pose(Vector3 position)
    {
        Position = position;
        Rotation = Quaternion.Identity;
        Scale = Vector3.One;
    }
}

/// <summary>A networked thing.</summary>
public readonly record struct NetEntity(ulong Id)
{
    public static readonly NetEntity None = default;

    public bool IsNone => Id == 0;
}

/// <summary>A player in a room.</summary>
public readonly record struct NetPlayer(ulong Id, string Name);

/// <summary>
/// How a player did in a match, for <see cref="NetRoom.EndMatch"/>: their score, and their place, where 1 is first
/// (players with one place share it) and 0 is none.
/// </summary>
public readonly record struct NetResult(NetPlayer Player, long Score, int Place = 0);

/// <summary>
/// A row of a leaderboard (<see cref="Net.Leaderboard"/>): the rank, where 1 is the best and players with one score share
/// it, the player's name, their score, and whether the row is this player's.
/// </summary>
public readonly record struct NetScore(long Rank, string Name, long Score, bool Me);
