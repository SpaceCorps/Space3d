// Made by space3d-dotnet-gen from src/crates/space3d-dotnet-wire. Do not edit.
using System.Numerics;
using System.Runtime.InteropServices;

namespace Space3d;

internal static class Wire
{
    public const ulong Hash = 0x61b67740eb911032;
    public const int MaxActions = 32;
    public const int MaxEvents = 1024;
    public const int MaxRows = 16384;
    public const int CommandBytes = 262144;
    public const int CallBytes = 65536;
    public const int ActionsAt = 64;
    public const int EventsAt = 576;
    public const int RowsAt = 25152;
    public const int OutAt = 1335872;
    public const int CommandsAt = 1335888;
    public const int CallAt = 1598032;
    public const int RegionBytes = 1663568;
    public const int Held = 1;
    public const int Pressed = 2;
    public const int Released = 4;
    public const int TouchBegan = 1;
    public const int TouchEnded = 2;
    public const int Alive = 1;
    public const int Body = 2;
    public const int ChangedPosition = 1;
    public const int ChangedRotation = 2;
    public const int ChangedScale = 4;
    public const int ChangedVelocity = 8;
    public const int ChangedSpin = 16;
    public const int PartButton = 0;
    public const int PartLeft = 1;
    public const int PartRight = 2;
    public const int PartUp = 3;
    public const int PartDown = 4;
    public const int PartDrag = 5;
    public const int ValueBool = 0;
    public const int ValueNumber = 1;
    public const int ValueText = 2;
    public const int ValueNumbers = 3;
    public const int CornerTopLeft = 0;
    public const int CornerTopRight = 1;
    public const int CornerBottomLeft = 2;
    public const int CornerBottomRight = 3;
    public const int CornerCentre = 4;
    public const int AppRuns = 0;
    public const int AppPaused = 1;
    public const int AppResumed = 2;
    public const int NetOffline = 0;
    public const int NetConnecting = 1;
    public const int NetOnline = 2;
    public const int NetReconnecting = 3;
    public const int NetSearching = 4;
    public const int NetLobby = 5;
    public const int NetCame = 1;
    public const int NetWent = 2;
    public const int NetChanged = 3;
    public const int NetMessage = 4;
    public const int DataFailed = 0;
    public const int DataValue = 1;
    public const int DataDone = 2;
    public const int DataScores = 3;
}

internal static class Op
{
    /// <summary>path text, placed u32, at vec3, count u32, count x (slot u32, generation u32)</summary>
    public const uint Spawn = 1;
    /// <summary>slot u32, generation u32</summary>
    public const uint Despawn = 2;
    /// <summary>slot u32, generation u32, red f32, green f32, blue f32, alpha f32</summary>
    public const uint Colour = 3;
    /// <summary>path text, volume f32, pitch f32</summary>
    public const uint Sound = 4;
    /// <summary>name text, value text, corner u32, size f32, red f32, green f32, blue f32, alpha f32</summary>
    public const uint Text = 5;
    /// <summary>action u32, part u32, key text</summary>
    public const uint Bind = 6;
    /// <summary>red f32, green f32, blue f32, intensity f32</summary>
    public const uint Ambient = 7;
    /// <summary>level u32, line text</summary>
    public const uint Log = 8;
    /// <summary>url text, name text</summary>
    public const uint NetConnect = 9;
    /// <summary></summary>
    public const uint NetLeave = 10;
    /// <summary>message u32, length u32, bytes</summary>
    public const uint NetSend = 11;
    /// <summary>id u32, at vec3, count u32, count x (slot u32, generation u32)</summary>
    public const uint NetBind = 12;
    /// <summary>url text, name text, profile text, folder text, mode text</summary>
    public const uint NetSignIn = 13;
    /// <summary></summary>
    public const uint NetSignOut = 14;
    /// <summary>url text, name text, profile text, folder text, id u32, key text</summary>
    public const uint NetLoad = 15;
    /// <summary>url text, name text, profile text, folder text, id u32, key text, value text</summary>
    public const uint NetSave = 16;
    /// <summary>url text, name text, profile text, folder text</summary>
    public const uint NetName = 17;
    /// <summary>url text, name text, profile text, folder text, id u32, board text, top u32</summary>
    public const uint NetLeaderboard = 18;
    /// <summary>url text, name text, profile text, folder text, id u32, board text</summary>
    public const uint NetMyScore = 19;
    /// <summary>url text, name text, profile text, folder text, mode text</summary>
    public const uint NetMatch = 20;
    /// <summary>url text, name text, profile text, folder text, mode text, most u32</summary>
    public const uint NetHost = 21;
    /// <summary>url text, name text, profile text, folder text, code text</summary>
    public const uint NetJoin = 22;
    /// <summary>ready u32</summary>
    public const uint NetReady = 23;
    /// <summary></summary>
    public const uint NetStartLobby = 24;
    /// <summary>action u32, corner u32, label text</summary>
    public const uint ScreenButton = 25;
    /// <summary></summary>
    public const uint Quit = 26;
    /// <summary>url text, name text, profile text, folder text, id u32</summary>
    public const uint NetDeleteAccount = 27;
    /// <summary>path text, from u32 gives length u32, then the bytes that fit of: count u32, count x (name text, body u32, position vec3, rotation quat, scale vec3, components u32, components x (name text, fields u32, fields x (name text, value)))</summary>
    public const uint Describe = 64;
    /// <summary>count u32, count x (origin vec3, direction vec3, longest f32, ignored slot + 1 u32) gives count x (hit slot + 1 u32, generation u32, distance f32, point vec3, normal vec3)</summary>
    public const uint Rays = 65;
    /// <summary>gives nothing</summary>
    public const uint Flush = 66;
    /// <summary>gives status u32, more u32, player lo u32, player hi u32, reason text, then records (NET_CAME, NET_WENT, NET_CHANGED, NET_MESSAGE)</summary>
    public const uint NetPoll = 67;
    /// <summary>id u32, state u32 gives there u32, then the bytes</summary>
    public const uint NetState = 68;
    /// <summary>gives owns u32, status u32, reason text, name text, waited f32, lobby u32</summary>
    public const uint NetAccount = 69;
    /// <summary>gives there u32, id u32, outcome u32, then text, or for DATA_SCORES: count u32, count x (rank lo u32, rank hi u32, score lo u32, score hi u32, me u32, name text)</summary>
    public const uint NetData = 70;
    /// <summary>gives there u32, then code text, hosting u32, most u32, me lo u32, me hi u32, count u32, count x (player lo u32, player hi u32, ready u32, host u32, name text)</summary>
    public const uint NetLobbyState = 71;
}

[StructLayout(LayoutKind.Explicit, Size = 52)]
internal struct Header
{
    [FieldOffset(0)] public uint HashLow;
    [FieldOffset(4)] public uint HashHigh;
    [FieldOffset(8)] public uint Tick;
    [FieldOffset(12)] public uint Frame;
    [FieldOffset(16)] public float Step;
    [FieldOffset(20)] public uint RowsUsed;
    [FieldOffset(24)] public uint EventsUsed;
    [FieldOffset(28)] public uint EventsWaiting;
    [FieldOffset(32)] public float MouseX;
    [FieldOffset(36)] public float MouseY;
    [FieldOffset(40)] public float Width;
    [FieldOffset(44)] public float Height;
    [FieldOffset(48)] public uint AppState;
}

[StructLayout(LayoutKind.Explicit, Size = 16)]
internal struct Action
{
    [FieldOffset(0)] public float X;
    [FieldOffset(4)] public float Y;
    [FieldOffset(8)] public uint Bits;
    [FieldOffset(12)] public uint Spare;
}

[StructLayout(LayoutKind.Explicit, Size = 24)]
internal struct Event
{
    [FieldOffset(0)] public uint Kind;
    [FieldOffset(4)] public uint ASlot;
    [FieldOffset(8)] public uint AGeneration;
    [FieldOffset(12)] public uint BSlot;
    [FieldOffset(16)] public uint BGeneration;
    [FieldOffset(20)] public uint Spare;
}

[StructLayout(LayoutKind.Explicit, Size = 80)]
public struct Row
{
    [FieldOffset(0)] public Vector3 Position;
    [FieldOffset(12)] public uint Flags;
    [FieldOffset(16)] public Quaternion Rotation;
    [FieldOffset(32)] public Vector3 Scale;
    [FieldOffset(44)] public uint Changed;
    [FieldOffset(48)] public Vector3 Velocity;
    [FieldOffset(60)] public uint Generation;
    [FieldOffset(64)] public Vector3 Spin;
    [FieldOffset(76)] public uint Spare;
}

[StructLayout(LayoutKind.Explicit, Size = 16)]
internal struct Out
{
    [FieldOffset(0)] public uint CommandsUsed;
    [FieldOffset(4)] public uint RowsChanged;
    [FieldOffset(8)] public uint RowsUsed;
    [FieldOffset(12)] public uint Spare;
}

/// <summary>What the engine counted. Times are in milliseconds.</summary>
public readonly record struct Counts(
    double Ticks,
    double Pack,
    double Rules,
    double Commands,
    double Rows,
    double Frame,
    double Things,
    double Entities,
    double Bodies,
    double Meshes,
    double Sounds,
    double Sounding,
    double Stale,
    double NotFinite);

/// <summary>Where a text or a button stands on the screen.</summary>
public enum Corner
{
    TopLeft = 0,
    TopRight = 1,
    BottomLeft = 2,
    BottomRight = 3,
    Centre = 4,
}
