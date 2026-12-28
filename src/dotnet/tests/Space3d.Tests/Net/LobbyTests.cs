using System.Buffers.Binary;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Tests;

/// <summary>Lobbies, as a player's program asks for them and hears of them.</summary>
public unsafe class LobbyTests
{
    static byte* region;
    /// <summary>What the engine says of the sign-in, of the connection and of the lobby.</summary>
    static byte[] account = [], connection = [], lobby = [];
    /// <summary>How often the engine was asked who is in the lobby.</summary>
    static int asked;

    static int Ask(uint op, int length)
    {
        if (op == Op.NetLobbyState) asked++;
        var reply = op == Op.NetAccount ? account : op == Op.NetPoll ? connection : op == Op.NetLobbyState ? lobby : Words(0);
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

    /// <summary>The engine says this of the sign-in, with the number of the lobby, and nothing of a room.</summary>
    static void Says(NetStatus status, string why = "", int number = 0)
    {
        account = Words(1, (int)status, why, "Ann", 0f, number);
        connection = Words((int)NetStatus.Offline, 0, 0, 0, "");
    }

    /// <summary>The commands in the buffer: what each is, and its words.</summary>
    static List<(uint Op, byte[] Words)> Commands()
    {
        var at = new Span<byte>(region + Wire.CommandsAt, 4096);
        var commands = new List<(uint, byte[])>();
        for (var read = 0; BinaryPrimitives.ReadUInt32LittleEndian(at[read..]) is var first && first != 0;)
        {
            var bytes = 4 * (int)(first >> 16);
            commands.Add((first & 0xffff, at.Slice(read + 4, bytes).ToArray()));
            read += 4 + bytes;
        }
        return commands;
    }

    /// <summary>The five texts of a command that goes into a room, and what follows them.</summary>
    static (string[] Texts, byte[] After) Texts(byte[] words)
    {
        var texts = new string[5];
        var read = 0;
        for (var i = 0; i < texts.Length; i++)
        {
            var length = BinaryPrimitives.ReadInt32LittleEndian(words.AsSpan(read));
            texts[i] = Encoding.UTF8.GetString(words, read + 4, length);
            read += 4 + (length + 3 & ~3);
        }
        return (texts, words[read..]);
    }

    static uint Number(byte[] words) => BinaryPrimitives.ReadUInt32LittleEndian(words);

    /// <summary>Forget the commands so far, so that the next ones are read.</summary>
    static void Forget(Engine engine)
    {
        engine.Forget();
        new Span<byte>(region + Wire.CommandsAt, 4096).Clear();
    }

    const string Modes = """
        [NetMode("play", Players = 4)]
        [NetMode("duel", Teams = 2, TeamSize = 1)]
        public sealed class AnyRoom : NetRoom;
        public sealed class Screen : Game;
        """;

    /// <summary>A game of these classes as a player's program runs it, against this engine.</summary>
    static void Run(string code, System.Action<Engine, NetPlay> check)
    {
        var compiled = Play.Compile(code);
        var game = Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        var before = Engine.Current;
        try
        {
            var engine = new Engine(region, &Ask) { Networked = true };
            // Where warnings go.
            Engine.Current = engine;
            (lobby, asked) = (Words(0), 0);
            check(engine, new World(engine, game, 1).Network);
        }
        finally
        {
            Engine.Current = before;
            NativeMemory.Free(region);
        }
    }

    [Fact]
    public void A_lobby_takes_no_more_players_than_its_mode() => Run(Modes, (engine, net) =>
    {
        net.Host("play", 8, "https://example.com");
        var (op, words) = Assert.Single(Commands());
        var (texts, after) = Texts(words);
        Assert.Equal((Op.NetHost, "https://example.com", "play", 4u), (op, texts[0], texts[4], Number(after)));
        Assert.Equal(NetStatus.Connecting, net.Status);

        // The same again changes nothing; fewer players is another lobby.
        Forget(engine);
        net.Host("play", 8, "https://example.com");
        Assert.Empty(Commands());
        net.Host("play", 2, "https://example.com");
        Assert.Equal(2u, Number(Texts(Assert.Single(Commands()).Words).After));

        Assert.Throws<ArgumentException>(() => net.Host("play", 0, null));
        Assert.Throws<ArgumentException>(() => net.Host("no way", 4, null));
    });

    [Theory]
    [InlineData("duel", "has teams")]
    [InlineData("other", "no mode 'other'")]
    public void A_mode_with_teams_has_no_lobbies(string mode, string why) => Run(Modes, (engine, net) =>
    {
        net.Host(mode, 4, "https://example.com");
        net.Host(mode, 4, "https://example.com");
        // Only the warning goes to the engine, once, and the game is told why.
        Assert.Equal([Op.Log], Commands().Select(command => command.Op));
        Assert.Equal(NetStatus.Offline, net.Status);
        Assert.Contains(why, net.Why);

        // It stays said while there is nothing else to say.
        Says(NetStatus.Offline);
        net.Poll();
        Assert.Contains(why, net.Why);
        net.Leave();
        net.Poll();
        Assert.Equal("", net.Why);
    });

    [Fact]
    public void There_are_no_lobbies_on_the_developers_way() => Run(Modes, (engine, net) =>
    {
        net.Connect("ws://127.0.0.1:7777/play", "ann");
        Forget(engine);
        net.Host("play", 4, null);
        net.Join("ABC234", null);
        // Both are refused in the same words, so warned of once, and the game stays where it is.
        Assert.Equal([Op.Log], Commands().Select(command => command.Op));
        Assert.Equal((NetStatus.Connecting, ""), (net.Status, net.Why));
    });

    [Fact]
    public void A_code_goes_in_capitals() => Run(Modes, (engine, net) =>
    {
        net.Join("  ", "https://example.com");
        Assert.Contains("no lobby with the code", net.Why);
        Forget(engine);
        net.Join(" abc234 ", "https://example.com");
        var (op, words) = Assert.Single(Commands());
        var (texts, after) = Texts(words);
        Assert.Equal((Op.NetJoin, "https://example.com", "ABC234", 0), (op, texts[0], texts[4], after.Length));
        Assert.Equal((NetStatus.Connecting, ""), (net.Status, net.Why));
        Assert.Throws<ArgumentNullException>(() => net.Join(null!, null));
    });

    [Fact]
    public void The_lobby_is_what_the_engine_says() => Run(Modes, (engine, net) =>
    {
        var statuses = new List<NetStatus>();
        NetLobby? heard = null;
        net.StatusChanged += status =>
        {
            statuses.Add(status);
            heard ??= net.Lobby;
        };
        net.Host("play", 4, "https://example.com");
        // Not yet in one: nothing to say there.
        Forget(engine);
        net.Ready(true);
        net.StartLobby();
        Assert.Empty(Commands());

        // Ann (7) hosts and Ben (8), who is ready, is in it; numbers come as their lower and upper half.
        lobby = Words(1, "ABC234", 1, 4, 7, 0, 2, 7, 0, 0, 1, "Ann", 8, 0, 1, 0, "Ben");
        Says(NetStatus.Lobby, number: 3);
        net.Poll();
        Assert.Equal(NetStatus.Lobby, net.Status);
        var here = Assert.IsType<NetLobby>(net.Lobby);
        Assert.Same(here, heard);
        Assert.Equal(("ABC234", true, 4), (here.Code, here.Hosting, here.MaxPlayers));
        Assert.Equal(
            [new NetLobbyPlayer(new(7, "Ann"), false, true), new NetLobbyPlayer(new(8, "Ben"), true, false)],
            here.Players);
        Assert.Equal(new NetPlayer(7, "Ann"), net.Me);

        net.Ready(false);
        net.StartLobby();
        var commands = Commands();
        Assert.Equal([Op.NetReady, Op.NetStartLobby], commands.Select(command => command.Op));
        Assert.Equal(0u, Number(commands[0].Words));

        // Asked who is in it only when something changed.
        net.Poll();
        Assert.Same(here, net.Lobby);
        Assert.Equal(1, asked);
        lobby = Words(1, "ABC234", 1, 4, 7, 0, 1, 7, 0, 0, 1, "Ann");
        Says(NetStatus.Lobby, "no room", 4);
        net.Poll();
        Assert.Equal(2, asked);
        Assert.Single(net.Lobby!.Players);
        Assert.Equal("no room", net.Why);

        // It started: into the room.
        Says(NetStatus.Connecting);
        net.Poll();
        Assert.Null(net.Lobby);
        Assert.Equal([NetStatus.Connecting, NetStatus.Lobby, NetStatus.Connecting], statuses);
    });

    [Fact]
    public void Only_the_host_starts_a_lobby_and_leaving_forgets_it() => Run(Modes, (engine, net) =>
    {
        net.Join("ABC234", "https://example.com");
        lobby = Words(1, "ABC234", 0, 4, 8, 0, 2, 7, 0, 0, 1, "Ann", 8, 0, 0, 0, "Ben");
        Says(NetStatus.Lobby, number: 1);
        net.Poll();
        Assert.False(net.Lobby!.Hosting);
        Assert.Equal(new NetPlayer(8, "Ann"), net.Me);
        Forget(engine);
        net.StartLobby();
        Assert.Empty(Commands());

        net.Leave();
        Assert.Null(net.Lobby);
        Assert.Equal([Op.NetSignOut, Op.NetLeave], Commands().Select(command => command.Op));
    });
}
