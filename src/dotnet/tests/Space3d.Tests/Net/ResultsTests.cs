using System.Reflection;
using System.Runtime.InteropServices;
using Space3d.Server;

namespace Space3d.Tests;

/// <summary>What a room tells of its match: scores, its end, and who may come, as the engine is asked.</summary>
public class ResultsTests
{
    /// <summary>A player says what the room is to do, and hears what came of it.</summary>
    const string Code = """
        [NetMessage(SentBy.Client)] public struct Say { [MaxLength(60)] public string Text; }
        [NetMessage(SentBy.Server)] public struct Said { [MaxLength(60)] public string Text; }

        public sealed class ArenaRoom : NetRoom
        {
            public ArenaRoom() => On<Say>((player, say) =>
            {
                var words = say.Text.Split(' ', 2);
                var rest = words.Length > 1 ? words[1] : "";
                switch (words[0])
                {
                    case "me": Answer(player, $"{player.Id}"); break;
                    case "who": Answer(player, $"{TeamOf(player)} {RatingOf(player)}"); break;
                    case "score": SubmitScore(player, "arena.points", long.Parse(rest)); break;
                    case "open": Open = rest == "yes"; break;
                    case "open?": Answer(player, Open ? "yes" : "no"); break;
                    case "close": Close(rest); break;
                    case "end":
                        EndMatch(Results(player), int.Parse(rest));
                        Answer(player, "ended");
                        break;
                    case "twice":
                        try { EndMatch([new NetResult(player, 1), new NetResult(player, 2)]); }
                        catch (ArgumentException) { Answer(player, "refused"); }
                        break;
                }
            });

            // Whoever says it won.
            NetResult[] Results(NetPlayer winner) =>
            [
                .. Players.OrderByDescending(p => p == winner)
                    .Select(p => new NetResult(p, p == winner ? 10 : 3, p == winner ? 1 : 2)),
            ];

            void Answer(NetPlayer player, string text) => Send(player, new Said { Text = text });
        }

        public sealed class Screen : Game;
        """;

    static Assembly Compile(string code = Code)
    {
        var compiled = Play.Compile(code);
        return Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
    }

    static string Ask(NetSession server, Client client, string words)
    {
        var before = client.Heard.Count;
        client.Send("Say", ("Text", words));
        server.Until(() => client.Heard.Count > before, $"answered: {words}");
        var message = client.Heard[^1].Message;
        return (string)message.GetType().GetField("Text")!.GetValue(message)!;
    }

    static void Tell(NetSession server, Client client, string words)
    {
        client.Send("Say", ("Text", words));
        server.Step(30);
    }

    static void Refused(NetSession server, Client client)
    {
        server.Until(() => client.Status.StartsWith("failed"), "refused");
        Assert.Contains("RoomClosed", client.Status);
    }

    [Fact]
    public void A_room_submits_scores_and_ends_one_match()
    {
        using var server = NetSession.Server(Compile());
        var alice = server.Join("alice");
        var bob = server.Join("bob");
        server.Until(() => alice.Connected && bob.Connected, "both in");
        var a = Ask(server, alice, "me");
        var b = Ask(server, bob, "me");
        Assert.Equal("-1 1500", Ask(server, alice, "who"));

        Tell(server, alice, "score 12");
        Assert.Equal([$"score {a} arena.points 12"], server.Asked());
        // One player twice is no result.
        Assert.Equal("refused", Ask(server, alice, "twice"));
        Assert.Empty(server.Asked());

        // No player is on team 5: their places say who won. The match has a number of its own, the room is 1.
        Assert.Equal("ended", Ask(server, alice, "end 5"));
        Assert.Matches($@"^end \d+ 1 -1 \[{a} -1 10 1, {b} -1 3 2\]$", Assert.Single(server.Asked()));
        Assert.Equal("no", Ask(server, alice, "open?"));
        // A second end does nothing.
        Assert.Equal("ended", Ask(server, bob, "end -1"));
        Assert.Empty(server.Asked());
        Refused(server, server.Join("carol"));
    }

    [Fact]
    public void A_room_lets_players_in_or_not_and_stays_shut_once_closed()
    {
        using var server = NetSession.Server(Compile());
        var alice = server.Join("alice");
        server.Until(() => alice.Connected, "in");
        Assert.Equal("yes", Ask(server, alice, "open?"));
        Tell(server, alice, "open no");
        Refused(server, server.Join("bob"));
        Tell(server, alice, "open yes");
        var carol = server.Join("carol");
        server.Until(() => carol.Connected, "in");

        Tell(server, alice, "open no");
        Tell(server, alice, "close see you");
        Assert.Equal(["close see you"], server.Asked());
        Tell(server, alice, "open yes");
        Assert.Equal("no", Ask(server, alice, "open?"));
    }

    /// <summary>A room that says what it knows of the player who came, and of itself.</summary>
    const string Who = """
        public sealed class WhoRoom : NetRoom
        {
            public static string Came = "";
            public override void Joined(NetPlayer player) =>
                Came += $"{player.Name} {TeamOf(player)} {RatingOf(player)} {FromLobby};";
        }

        public sealed class Screen : Game;
        """;

    [Fact]
    public unsafe void The_team_and_rating_that_the_engine_tells_reach_the_room()
    {
        var game = Compile(Who);
        var protocol = NetProtocol.Of(game);
        var hosting = GCHandle.Alloc(new Hosting(protocol));
        var name = "ann"u8;
        var error = stackalloc byte[4096];
        nint room = 0;
        fixed (byte* description = protocol.Description, n = name)
        {
            var server = Hosting.CallbacksOf(GCHandle.ToIntPtr(hosting), description, protocol.Description.Length);
            // A match's room, and then a lobby's.
            for (var lobby = 0u; lobby <= 1; lobby++)
            {
                var info = new RoomInfo { Room = 1 + lobby, TickHz = 60, MaxPlayers = 8, Lobby = lobby };
                Assert.Equal(0u, server.RoomNew(server.Context, &info, &room, error, 4096));
                Assert.Equal(0u, server.Joined(room, 0, 7, n, (uint)name.Length, 2, 1612, error, 4096));
                server.RoomFree(room);
            }
        }
        hosting.Free();
        Assert.Equal("ann 2 1612 False;ann 2 1612 True;", game.GetType("WhoRoom")!.GetField("Came")!.GetValue(null));
    }

    [Fact]
    public void A_room_knows_the_team_and_rating_that_each_player_came_with()
    {
        // Not a room of its own: a game has one, and the codec tests read this assembly as a game.
        var room = new CodecRoom();
        var (ann, ben, cy) = (new NetPlayer(7, "ann"), new NetPlayer(8, "ben"), new NetPlayer(9, "cy"));
        room.RunJoined(ann, 2, 1612.5);
        room.RunJoined(ben);
        room.RunLeft(ann.Id);
        // Also after they left: a match's results may name them.
        Assert.Equal((2, 1612.5), (room.TeamOf(ann), room.RatingOf(ann)));
        Assert.Equal((-1, 1500.0), (room.TeamOf(ben), room.RatingOf(ben)));
        Assert.Equal((-1, 1500.0), (room.TeamOf(cy), room.RatingOf(cy)));
    }
}
