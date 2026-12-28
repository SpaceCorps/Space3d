using System.ComponentModel;
using System.Diagnostics;

namespace Space3d;

/// <summary>
/// Ends a loop that does not end by itself: in a browser it would hang the whole page. The compile service puts
/// <c>if (--Guard.Left &lt; 0) Guard.Check(file, line);</c> into every <c>while</c>, <c>do</c> and <c>for</c>.
/// </summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class Guard
{
    /// <summary>Rounds until somebody looks at the clock.</summary>
    const int Rounds = 1000;

    /// <summary>For the compile service.</summary>
    public static int Left = Rounds;

    static int seconds = 5;
    /// <summary>Each thread its own: a server runs rooms on several at once.</summary>
    [ThreadStatic]
    static long end;

    /// <summary>
    /// A start or a tick begins: its first look at the clock, after some rounds, starts its time. The rounds are not
    /// counted anew here: on a server the calls of other rooms would do that all the time, and a slow loop would
    /// never get to look.
    /// </summary>
    internal static void Begin(int seconds)
    {
        Guard.seconds = seconds;
        end = 0;
    }

    /// <summary>For the compile service.</summary>
    public static void Check(string file, int line)
    {
        var now = Environment.TickCount64;
        if (end == 0 || Debugger.IsAttached) end = now + seconds * 1000;
        // `Left` stays below 0, so a loop around this one that catches everything ends as well.
        if (now >= end) throw new InvalidOperationException($"This loop does not end: {file}:{line} went round for {seconds} seconds.");
        Left = Rounds;
    }
}
