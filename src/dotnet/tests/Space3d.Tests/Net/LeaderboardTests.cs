using System.Buffers.Binary;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Tests;

/// <summary>The leaderboards as a player's program asks for them, and what it gets of the engine's answers.</summary>
public unsafe class LeaderboardTests
{
    static byte* region;
    /// <summary>What the engine still has to answer of the calls of the player service.</summary>
    static readonly Queue<byte[]> answers = new();

    /// <summary>An engine with a player who is in no room, and the answers above.</summary>
    static int Ask(uint op, int length)
    {
        var reply = op == Op.NetData ? (answers.TryDequeue(out var next) ? next : Words(0))
            : op == Op.NetAccount ? Words(0, 0, "", "", 0, 0)
            : Words((int)NetStatus.Offline, 0, 0, 0, "");
        reply.CopyTo(new Span<byte>(region + Wire.CallAt, Wire.CallBytes));
        return reply.Length;
    }

    /// <summary>Numbers as four bytes each, texts as their length and their UTF-8, filled to four bytes.</summary>
    static byte[] Words(params object[] words)
    {
        var bytes = new List<byte>();
        foreach (var word in words)
        {
            var text = word is string said ? Encoding.UTF8.GetBytes(said) : null;
            var number = new byte[4];
            BinaryPrimitives.WriteInt32LittleEndian(number, text?.Length ?? (int)word);
            bytes.AddRange(number);
            if (text == null) continue;
            bytes.AddRange(text);
            bytes.AddRange(new byte[-text.Length & 3]);
        }
        return [.. bytes];
    }

    [Fact]
    public void The_rows_of_a_board_reach_who_asked_for_them()
    {
        var compiled = Play.Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        var game = Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        try
        {
            var net = new World(new Engine(region, &Ask) { Networked = true }, game, 1).Network;
            NetScore[]? top = null;
            var mine = new List<NetScore?>();
            var failures = new List<string>();
            net.Leaderboard("race.best", rows => top = rows, 3, failures.Add);
            net.MyScore("race.best", mine.Add, failures.Add);
            net.MyScore("race.other", mine.Add, failures.Add);
            net.Leaderboard("race.best", _ => Assert.Fail("it failed"), 10, failures.Add);
            Assert.Throws<ArgumentException>(() => net.Leaderboard("a board", _ => { }, 10, null));
            Assert.Throws<ArgumentException>(() => net.Leaderboard("race.best", _ => { }, 101, null));
            Assert.Throws<ArgumentException>(() => net.MyScore("", _ => { }, null));

            // By their numbers, in the order they were asked: a rank and a score are two words each, the lower first.
            answers.Enqueue(Words(1, 1, Wire.DataScores, 2, 1, 0, -1, 0, 0, "Zoë", 2, 0, -5, -1, 1, "me"));
            answers.Enqueue(Words(1, 2, Wire.DataScores, 1, 2, 0, 0, 1, 1, "me"));
            answers.Enqueue(Words(1, 3, Wire.DataScores, 0));
            answers.Enqueue(Words(1, 4, Wire.DataFailed, "no server"));
            net.Poll();

            Assert.NotNull(top);
            Assert.Equal([new NetScore(1, "Zoë", uint.MaxValue, false), new NetScore(2, "me", -5, true)], top);
            Assert.Equal([new NetScore(2, "me", 1L << 32, true), null], mine);
            Assert.Equal(["no server"], failures);
        }
        finally
        {
            NativeMemory.Free(region);
        }
    }
}
