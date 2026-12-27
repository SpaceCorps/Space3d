using System.Buffers.Binary;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Tests;

/// <summary>The modes of a game, and looking for a match as a player's program does.</summary>
public unsafe class ModeTests
{
    static byte* region;
    /// <summary>What the engine says of the sign-in and of the connection.</summary>
    static byte[] account = [], connection = [];

    static int Ask(uint op, int length)
    {
        var reply = op == Op.NetAccount ? account : op == Op.NetPoll ? connection : Words(0);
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
            if (word is float real) BinaryPrimitives.WriteSingleLittleEndian(number, real);
            else BinaryPrimitives.WriteInt32LittleEndian(number, text?.Length ?? (int)word);
            bytes.AddRange(number);
            if (text == null) continue;
            bytes.AddRange(text);
            bytes.AddRange(new byte[-text.Length & 3]);
        }
        return [.. bytes];
    }

    /// <summary>The engine says this of the sign-in, and nothing of a room.</summary>
    static void Says(NetStatus status, string why, float waited)
    {
        account = Words(1, (int)status, why, "Ann", waited, 0);
        connection = Words((int)NetStatus.Offline, 0, 0, 0, "");
    }

    /// <summary>The command at the start of the buffer: what it is, and its texts.</summary>
    static (uint Op, string[] Texts) Command()
    {
        var at = new Span<byte>(region + Wire.CommandsAt, 4096);
        var first = BinaryPrimitives.ReadUInt32LittleEndian(at);
        var texts = new List<string>();
        for (var read = 4; read < 4 + 4 * (int)(first >> 16);)
        {
            var length = BinaryPrimitives.ReadInt32LittleEndian(at[read..]);
            texts.Add(Encoding.UTF8.GetString(at.Slice(read + 4, length)));
            read += 4 + (length + 3 & ~3);
        }
        return (first & 0xffff, [.. texts]);
    }

    static Assembly Compile(string code)
    {
        var compiled = Play.Compile(code);
        return Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
    }

    /// <summary>Forget the commands so far, so that the next one is read.</summary>
    static void Forget(Engine engine)
    {
        engine.Forget();
        new Span<byte>(region + Wire.CommandsAt, 4096).Clear();
    }

    /// <summary>What each command in the buffer is.</summary>
    static List<uint> Ops()
    {
        var at = new Span<byte>(region + Wire.CommandsAt, 4096);
        var ops = new List<uint>();
        for (var read = 0; BinaryPrimitives.ReadUInt32LittleEndian(at[read..]) is var first && first != 0;)
        {
            ops.Add(first & 0xffff);
            read += 4 + 4 * (int)(first >> 16);
        }
        return ops;
    }

    [Fact]
    public void A_match_is_looked_for_at_the_server_of_the_last_Connect()
    {
        var game = Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        try
        {
            var engine = new Engine(region, &Ask) { Networked = true };
            var net = new World(engine, game, 1).Network;
            net.Connect("https://example.com", null);
            Forget(engine);
            net.Match("duel", null);
            var (op, texts) = Command();
            Assert.Equal((Op.NetMatch, "https://example.com"), (op, texts[0]));
        }
        finally
        {
            NativeMemory.Free(region);
        }
    }

    [Theory]
    [InlineData(null, null, "https://page.example.com", "https://page.example.com")]
    [InlineData(null, "https://json.example.com", "https://page.example.com", "https://json.example.com")]
    [InlineData("https://code.example.com", "https://json.example.com", "https://page.example.com", "https://code.example.com")]
    [InlineData(null, null, "http://localhost:4780", "http://127.0.0.1:7777")]
    public void A_server_named_nowhere_is_where_the_page_is(string? url, string? json, string page, string address)
    {
        var game = Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        try
        {
            var engine = new Engine(region, &Ask) { Networked = true, GameServer = json, PageOrigin = page };
            new World(engine, game, 1).Network.Connect(url, null);
            var (op, texts) = Command();
            Assert.Equal((Op.NetSignIn, address), (op, texts[0]));
        }
        finally
        {
            NativeMemory.Free(region);
        }
    }

    [Fact]
    public void A_match_on_the_developers_way_leaves_the_room_alone()
    {
        var game = Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        var before = Engine.Current;
        try
        {
            var engine = new Engine(region, &Ask) { Networked = true };
            // Where the warning goes.
            Engine.Current = engine;
            var net = new World(engine, game, 1).Network;
            net.Connect("ws://127.0.0.1:7777/play", "ann");
            Forget(engine);
            net.Match("duel", null);
            net.Match("duel", null);
            // Only the warning goes to the engine, once, and nothing that leaves the room.
            Assert.Equal([Op.Log], Ops());
            Assert.Equal((NetStatus.Connecting, ""), (net.Status, net.Why));

            // Without a room, the game is told why, also in the ticks that follow, while the engine still says why an
            // earlier search ended.
            var other = new World(engine, game, 1).Network;
            Says(NetStatus.Offline, "no match found", 0);
            other.Poll();
            other.Match("duel", "ws://127.0.0.1:7777/play");
            other.Poll();
            Assert.Equal(NetStatus.Offline, other.Status);
            Assert.Contains("has no matches", other.Why);
            // Until the game asks for something else.
            other.Leave();
            other.Poll();
            Assert.Equal("no match found", other.Why);
        }
        finally
        {
            Engine.Current = before;
            NativeMemory.Free(region);
        }
    }

    [Fact]
    public void A_match_is_searched_for_until_the_engine_says_otherwise()
    {
        var game = Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        try
        {
            var net = new World(new Engine(region, &Ask) { Networked = true }, game, 1).Network;
            var statuses = new List<NetStatus>();
            net.StatusChanged += statuses.Add;

            Assert.Throws<ArgumentException>(() => net.Match("no way", "https://example.com"));
            Assert.Throws<ArgumentException>(() => net.Connect("https://example.com", null, ""));
            Assert.Equal((0u, 0), (Command().Op, statuses.Count));

            net.Match("duel", "https://example.com");
            var (op, texts) = Command();
            Assert.Equal(Op.NetMatch, op);
            Assert.Equal(["https://example.com", "duel"], [texts[0], texts[4]]);
            Assert.Equal((NetStatus.Searching, 0f), (net.Status, net.Waited));

            Says(NetStatus.Searching, "", 3.5f);
            net.Poll();
            Assert.Equal((NetStatus.Searching, 3.5f), (net.Status, net.Waited));

            Says(NetStatus.Offline, "no match found", 0);
            net.Poll();
            Assert.Equal((NetStatus.Offline, "no match found", 0f), (net.Status, net.Why, net.Waited));
            Assert.Equal([NetStatus.Searching, NetStatus.Offline], statuses);
        }
        finally
        {
            NativeMemory.Free(region);
        }
    }

    [Fact]
    public void A_room_class_says_the_modes_of_the_game()
    {
        var game = Compile("""
            [NetMode("play", Players = 4)]
            [NetMode("duel", Teams = 2, TeamSize = 1)]
            [NetMode("crowd")]
            public sealed class AnyRoom : NetRoom;
            public sealed class Screen : Game;
            """);
        Assert.Equal(
            [new NetModeSpec("play", 0, 4), new NetModeSpec("duel", 2, 1), new NetModeSpec("crowd", 0, 16)],
            NetProtocol.Of(game).Modes);
        Assert.Empty(NetProtocol.Of(Compile("public sealed class AnyRoom : NetRoom; public sealed class Screen : Game;")).Modes);
    }

    [Theory]
    [InlineData("""[NetMode("a", Players = 2, Teams = 2, TeamSize = 1)]""", "has both Players and teams")]
    [InlineData("""[NetMode("a", Teams = 2)]""", "Teams and TeamSize go together")]
    [InlineData("""[NetMode("a b")]""", "a mode is named with")]
    [InlineData("""[NetMode("a", Players = -1)]""", "not negative")]
    [InlineData("""[NetMode("a", Teams = 100, TeamSize = 100)]""", "at most 1024 players")]
    [InlineData("""[NetMode("a")] [NetMode("a", Players = 2)]""", "two [NetMode(\"a\")]")]
    public void A_mode_that_cannot_be_played_is_an_error_at_start(string modes, string why)
    {
        var game = Compile($"{modes} public sealed class AnyRoom : NetRoom; public sealed class Screen : Game;");
        var error = Assert.Throws<InvalidOperationException>(() => NetProtocol.Of(game));
        Assert.Contains(why, error.Message);
    }

    /// <summary>The developer's room is of "play", or else of the first mode.</summary>
    [Theory]
    [InlineData("""[NetMode("duel", Teams = 2, TeamSize = 1)]""", "duel")]
    [InlineData("""[NetMode("duel", Teams = 2, TeamSize = 1)] [NetMode("play", Players = 8)]""", "play")]
    [InlineData("", "play")]
    public void A_room_knows_its_mode(string modes, string mode)
    {
        var game = Compile($$"""
            {{modes}}
            public sealed class ModeRoom : NetRoom
            {
                public static string Came = "";
                public override void Joined(NetPlayer player) => Came = $"{Mode} {TeamOf(player)}";
            }
            public sealed class Screen : Game;
            """);
        using var server = NetSession.Server(game);
        server.Join("ann");
        var came = game.GetType("ModeRoom")!.GetField("Came")!;
        server.Until(() => (string)came.GetValue(null)! != "", "joined");
        Assert.Equal($"{mode} -1", came.GetValue(null));
    }
}
