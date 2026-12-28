using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.JavaScript;

namespace Space3d.Browser;

/// <summary>What web/loader.js calls. The only file that knows the browser.</summary>
public static unsafe partial class Shell
{
    // A multiplayer game: the engine asks for the input of a tick, and runs the movement of this player's thing for
    // the ticks it predicts. Both work on memory of C#, which loader.js copies from and to the engine's.
    const int InputRoom = NetProtocol.MostInputBytes, StateRoom = NetProtocol.MostStateBytes, ErrorRoom = 1024;

    static readonly byte* Region = Zeroed(Wire.RegionBytes);
    static readonly byte* InputBytes = Zeroed(InputRoom);
    static readonly Pose* Moved = (Pose*)Zeroed(sizeof(Pose));
    static readonly byte* StateBytes = Zeroed(StateRoom);
    static readonly byte* ProblemBytes = Zeroed(ErrorRoom);
    static readonly Engine Engine = new(Region, &Ask);
    static readonly Session Session = new(Engine);
    /// <summary>What the loaded game shares on the network, when it is a multiplayer game.</summary>
    static NetProtocol? shared;

    static byte* Zeroed(int bytes)
    {
        // Never moved and never seen by the garbage collector.
        var start = (byte*)NativeMemory.AlignedAlloc((nuint)bytes, 16);
        NativeMemory.Clear(start, (nuint)bytes);
        return start;
    }

    static void Main() { }

    [JSImport("call", "space3d")]
    private static partial int Call(int op, int length);

    static int Ask(uint op, int length) => Call((int)op, length);

    [JSExport]
    internal static string Hash() => Wire.Hash.ToString("x16");

    [JSExport]
    internal static int Address() => (int)Region;

    /// <summary>Take the game. Gives an error text, or nothing.</summary>
    [JSExport]
    internal static string Load(byte[] dll, int seed)
    {
        try
        {
            var game = Assembly.Load(dll);
            var found = NetProtocol.IfAny(game);
            Session.Use(game, (uint)seed);
            (shared, Engine.Networked) = (found, found != null);
            return "";
        }
        catch (Exception error)
        {
            return error.Message;
        }
    }

    [JSExport]
    internal static int Start() => Session.Start();

    [JSExport]
    internal static int Tick() => Session.Tick();

    [JSExport]
    internal static string Error() => Session.Error;

    /// <summary>What ran when .NET itself had to give up, for the page.</summary>
    [JSExport]
    internal static string Where() => Session.Where();

    /// <summary>What a multiplayer game shares on the network, for the engine; empty for the others.</summary>
    [JSExport]
    [return: JSMarshalAs<JSType.Array<JSType.Number>>]
    internal static byte[] Shared() => shared?.Description ?? [];

    /// <summary>
    /// Of a multiplayer game: the server's address and the player's name, as the page was told them (they win over
    /// the game's), the "server" of game.json or else a game server's own address (the game's code wins over both),
    /// and the origin of the page (for when nothing else names a server). Empty when not told.
    /// </summary>
    [JSExport]
    internal static void Network(string server, string name, string gameServer, string origin) =>
        (Engine.Server, Engine.PlayerName, Engine.GameServer, Engine.PageOrigin) =
            (Told(server), Told(name), Told(gameServer), Told(origin));

    static string? Told(string text) => text.Length > 0 ? text : null;

    /// <summary>Where the input, the pose and the struct of a movement are, its error, and how long that may be.</summary>
    [JSExport]
    [return: JSMarshalAs<JSType.Array<JSType.Number>>]
    internal static int[] MovementMemory() => [(int)InputBytes, (int)Moved, (int)StateBytes, (int)ProblemBytes, ErrorRoom];

    /// <summary>What the player holds down in this tick, packed where the input is; its length.</summary>
    [JSExport]
    internal static int Sample() => Session.Sample(new Span<byte>(InputBytes, InputRoom));

    /// <summary>
    /// A movement function on the movement memory, for a tick that the engine predicts. Gives 0, or the length of the
    /// text of what it threw, which is then where the error is; the game stops.
    /// </summary>
    [JSExport]
    internal static int Move(int movement, int inputLength, int stateLength, float dt)
    {
        try
        {
            Session.Move(shared!, (uint)movement, new ReadOnlySpan<byte>(InputBytes, inputLength), ref *Moved,
                new Span<byte>(StateBytes, stateLength), dt);
            return 0;
        }
        catch (Exception thrown)
        {
            return (int)NetProtocol.Report(thrown, new Span<byte>(ProblemBytes, ErrorRoom));
        }
    }

    /// <summary>For measuring: does nothing, so its price is that of the way here.</summary>
    [JSExport]
    internal static int Nothing() => 0;

    /// <summary>For measuring: how often the collector ran, for the young objects (0) or for all (1).</summary>
    [JSExport]
    internal static int Collections(int generation) => GC.CollectionCount(generation);

    /// <summary>For measuring: bytes that C# has made so far. Counted only at a collection, in steps of about 4 MB.</summary>
    [JSExport]
    internal static double Made() => GC.GetTotalAllocatedBytes();

    /// <summary>For measuring: bytes in use, after a full collection.</summary>
    [JSExport]
    internal static double InUse() => GC.GetTotalMemory(true);
}
