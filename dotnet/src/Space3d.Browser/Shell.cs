using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.JavaScript;

namespace Space3d.Browser;

/// <summary>What web/loader.js calls. The only file that knows the browser.</summary>
public static unsafe partial class Shell
{
    static readonly byte* Region = Zeroed(Wire.RegionBytes);
    static readonly Session Session = new(new Engine(Region, &Ask));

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
            Session.Use(Assembly.Load(dll), (uint)seed);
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
