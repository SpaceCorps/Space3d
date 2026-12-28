using System.Diagnostics;
using System.Net.Sockets;
using System.Reflection;
using System.Text;

namespace Space3d.Tests;

/// <summary>The server of multiplayer games, with a small game compiled as the compile service does it.</summary>
public class ServerTests
{
    /// <summary>Each player walks a runner; what one says, everyone hears, with whose runner it was.</summary>
    const string Code = """
        [NetInput] public struct Walk { public float X; public float Z; public NetEntity Aim; }
        [Replicated] public struct Runner { public float Speed; public int Steps; }
        [Replicated(OwnerOnly = true)] public struct Purse { public int Coins; }
        [NetMessage(SentBy.Client)] public struct Say { [MaxLength(40)] public string Text; }
        [NetMessage(SentBy.Server)] public struct Said { public ulong Player; [MaxLength(40)] public string Text; public NetEntity Who; }
        [NetMessage(SentBy.Client)] public struct Poke { public NetEntity Who; }

        public sealed class ArenaRoom : NetRoom
        {
            readonly Dictionary<ulong, NetEntity> runners = new();

            public ArenaRoom()
            {
                On<Say>((player, say) =>
                {
                    if (say.Text == "boom") throw new InvalidOperationException("the room broke");
                    if (say.Text == "worse") throw new Unspeakable();
                    if (say.Text == "quiet") throw new Silent();
                    if (say.Text == "spin") while (true) { }
                    if (say.Text.StartsWith("save "))
                    {
                        Save(player, "progress", say.Text[5..]);
                        return;
                    }
                    if (say.Text.StartsWith("load "))
                    {
                        void Answer(string text) => Send(player, new Said { Player = player.Id, Text = text });
                        Load(player, say.Text[5..], value => Answer(value ?? "nothing"), () => Answer("not read"));
                        return;
                    }
                    var who = runners[player.Id];
                    // At whom they aim instead.
                    if (say.Text == "aim") who = TryGetInput<Walk>(who, out var walk) ? walk.Aim : NetEntity.None;
                    SendAll(new Said { Player = player.Id, Text = say.Text, Who = who });
                });
                // Whose runner is that?
                On<Poke>((player, poke) =>
                {
                    var owner = Players.Single(other => runners[other.Id] == poke.Who);
                    Send(player, new Said { Player = owner.Id, Text = owner.Name, Who = poke.Who });
                });
            }

            public override void Joined(NetPlayer player)
            {
                var thing = Spawn("models/runner.glb", Vector3.Zero, player);
                runners[player.Id] = thing;
                Set(thing, new Runner { Speed = 5 });
                Set(thing, new Purse { Coins = 7 });
            }

            public override void Left(NetPlayer player)
            {
                Log.Info($"gone: {player.Name}");
                runners.Remove(player.Id);
            }
        }

        // Exceptions that do not say what happened: asking them for it throws, or gives nothing.
        public sealed class Unspeakable : Exception { public override string Message => throw new NotSupportedException(); }
        public sealed class Silent : Exception { public override string ToString() => ""; }

        public static class Rules
        {
            [Movement]
            public static void Walking(in Walk input, ref Pose pose, ref Runner runner, float dt)
            {
                if (!input.Aim.IsNone) throw new InvalidOperationException("a movement was told of a thing");
                pose.Position += new Vector3(input.X, 0, input.Z) * runner.Speed * dt;
                if (input.X != 0 || input.Z != 0) runner.Steps++;
            }
        }

        public sealed class Screen : Game;
        """;

    static Assembly Compile(string code)
    {
        var compiled = Play.Compile(code);
        return Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
    }

    static Seen Mine(Client client) => client.Things.Single(thing => thing.Mine);

    static Seen Named(Client client, string name) => client.Things.Single(thing => thing.Name == name);

    [Fact]
    public void A_room_moves_its_players_by_the_games_rule_and_carries_messages()
    {
        using var server = NetSession.Server(Compile(Code));
        var alice = server.Join("alice");
        var bob = server.Join("bob");
        server.Until(() => alice.Connected && bob.Connected && alice.Things.Count == 2 && bob.Things.Count == 2,
            "both in, each seeing both runners");
        Assert.Equal("models/runner.glb", Mine(alice).Look);
        Assert.Equal("alice", Mine(alice).Name);

        alice.Hold(("X", 1f));
        server.Step(6);
        // Her own screen is ahead of what the server has told bob: her client predicts.
        Assert.True(Mine(alice).Pose.Position.X > Named(bob, "alice").Pose.Position.X);
        server.Step(54);
        alice.Hold(("X", 0f));
        server.Step(90);

        var (own, seen) = (Mine(alice), Named(bob, "alice"));
        Assert.InRange(own.Pose.Position.X, 4f, 6f);
        Assert.Equal(own.Pose.Position, seen.Pose.Position);
        var steps = (int)bob.Field(seen, "Runner", "Steps");
        Assert.InRange(steps, 50, 70);
        Assert.Equal(steps, (int)alice.Field(own, "Runner", "Steps"));
        Assert.Equal(0f, Mine(bob).Pose.Position.X);

        alice.Send("Say", ("Text", "hello"));
        server.Until(() => bob.Heard.Count > 0, "a message for bob");
        var (name, message) = bob.Heard[0];
        Assert.Equal("Said", name);
        var text = (string)message.GetType().GetField("Text")!.GetValue(message)!;
        var who = (NetEntity)message.GetType().GetField("Who")!.GetValue(message)!;
        Assert.Equal("hello", text);
        Assert.Equal(seen.Id, who.Id);
    }

    [Fact]
    public void A_struct_for_the_owner_stays_with_them_and_a_player_can_point_at_a_thing()
    {
        using var server = NetSession.Server(Compile(Code));
        var alice = server.Join("alice");
        var bob = server.Join("bob");
        server.Until(() => alice.Connected && bob.Connected && alice.Things.Count == 2 && bob.Things.Count == 2, "both in");
        server.Step(30);
        Assert.Equal(7, (int)alice.Field(Mine(alice), "Purse", "Coins"));
        var purse = server.Protocol.States.Single(state => state.Type.Name == "Purse").Index;
        Assert.False(Named(bob, "alice").States.ContainsKey(purse), "bob sees what is in alice's purse");
        // Bob names alice's runner by the number he knows it by; the room knows which of its things that is.
        var runner = Named(bob, "alice").Id;
        bob.Send("Poke", ("Who", new NetEntity(runner)));
        server.Until(() => bob.Heard.Count > 0, "an answer");
        var answer = bob.Heard[0].Message;
        Assert.Equal("alice", (string)answer.GetType().GetField("Text")!.GetValue(answer)!);
        Assert.Equal(runner, ((NetEntity)answer.GetType().GetField("Who")!.GetValue(answer)!).Id);
        Assert.Empty(alice.Heard);

        // The same by the input: what bob aims at while he walks is the room's own thing too.
        bob.Hold(("X", 1f), ("Aim", new NetEntity(runner)));
        server.Step(30);
        bob.Send("Say", ("Text", "aim"));
        server.Until(() => bob.Heard.Count > 1, "told at whom he aims");
        var aimed = bob.Heard[1].Message;
        Assert.Equal(runner, ((NetEntity)aimed.GetType().GetField("Who")!.GetValue(aimed)!).Id);
        Assert.True(Mine(bob).Pose.Position.X > 1, "he did not walk");
    }

    [Fact]
    public async Task Rooms_of_a_game_run_at_the_same_time_on_several_threads()
    {
        // The engine's server runs its rooms so. A login by name only reaches one of them: four servers here.
        const int Rooms = 4;
        Driver.Needed();
        var game = Compile(Code);
        using var together = new Barrier(Rooms);
        await Task.WhenAll(Enumerable.Range(0, Rooms).Select(room => Task.Factory.StartNew(() =>
        {
            using var server = NetSession.Server(game);
            var player = server.Join($"player{room}");
            server.Until(() => player.Connected && player.Things.Count == 1, "in");
            Assert.True(together.SignalAndWait(TimeSpan.FromSeconds(60)), "the other rooms did not come");
            player.Hold(("X", 1f));
            var said = Enumerable.Range(0, 10).Select(round => $"room {room}, round {round}").ToArray();
            foreach (var text in said)
            {
                player.Send("Say", ("Text", text));
                server.Step(30);
            }
            server.Until(() => player.Heard.Count == said.Length, "all heard");
            Assert.Equal(said, player.Heard.Select(heard =>
                (string)heard.Message.GetType().GetField("Text")!.GetValue(heard.Message)!));
            var mine = Assert.Single(player.Things);
            Assert.Equal($"player{room}", mine.Name);
            Assert.True(mine.Pose.Position.X > 20, $"{mine.Pose.Position}");
        }, TaskCreationOptions.LongRunning)));
    }

    [Fact]
    public void What_a_room_saves_for_a_player_it_loads_again()
    {
        using var server = NetSession.Server(Compile(Code));
        var alice = server.Join("alice");
        server.Until(() => alice.Connected && alice.Things.Count == 1, "in");
        string Ask(string words)
        {
            var before = alice.Heard.Count;
            alice.Send("Say", ("Text", words));
            server.Until(() => alice.Heard.Count > before, $"answered: {words}");
            var message = alice.Heard[^1].Message;
            return (string)message.GetType().GetField("Text")!.GetValue(message)!;
        }

        Assert.Equal("nothing", Ask("load progress"));
        alice.Send("Say", ("Text", "save level 3"));
        server.Step(30);
        Assert.Equal("level 3", Ask("load progress"));
        // The test server cannot read this key: that is not the same as nothing saved.
        Assert.Equal("not read", Ask("load broken"));
    }

    [Fact]
    public void A_client_of_another_build_is_refused_and_told_why()
    {
        using var server = NetSession.Server(Compile(Code));
        var other = Compile(Code.Replace("public int Steps;", "public int Steps; public bool Tired;"));
        var eve = server.Join("eve", other);
        server.Until(() => eve.Status.StartsWith("failed"), "refused");
        Assert.Contains("SchemaMismatch", eve.Status);
        Assert.Contains("client and server are built from different code", eve.Status);
    }

    [Fact]
    public void An_exception_in_the_room_reaches_the_engine_with_its_text()
    {
        using var server = NetSession.Server(Compile(Code));
        var alice = server.Join("alice");
        server.Until(() => alice.Connected && alice.Things.Count == 1, "in");
        alice.Send("Say", ("Text", "boom"));
        // The engine's server catches this and rebuilds the room; the harness hands it on.
        var failed = Assert.Throws<InvalidOperationException>(() => server.Step(30));
        Assert.Contains("a message handler", failed.Message);
        Assert.Contains("the room broke", failed.Message);
    }

    [Theory]
    [InlineData("worse", "Unspeakable")]
    [InlineData("quiet", "Silent")]
    public void An_exception_without_a_text_fails_the_room_and_not_the_program(string say, string named)
    {
        using var server = NetSession.Server(Compile(Code));
        var alice = server.Join("alice");
        server.Until(() => alice.Connected && alice.Things.Count == 1, "in");
        alice.Send("Say", ("Text", say));
        var failed = Assert.Throws<InvalidOperationException>(() => server.Step(30));
        Assert.Contains(named, failed.Message);
    }

    [Fact]
    public void A_loop_that_does_not_end_fails_the_room_and_not_the_server()
    {
        using var server = NetSession.Server(Compile(Code));
        var alice = server.Join("alice");
        server.Until(() => alice.Connected && alice.Things.Count == 1, "in");
        alice.Send("Say", ("Text", "spin"));
        var failed = Assert.Throws<InvalidOperationException>(() => server.Step(30));
        Assert.Contains("This loop does not end", failed.Message);
    }

    [Fact]
    public async Task The_server_program_runs_a_game_for_clients_over_a_websocket()
    {
        Driver.Needed();
        var library = Environment.GetEnvironmentVariable("SPACE3D_SERVER_TEST_LIBRARY") is { Length: > 0 } given
            ? given
            : Path.Combine(Play.Root, "artifacts", "server", Driver.Native("space3d_dotnet_server"));
        Assert.SkipUnless(File.Exists(library), "The server library was not built (tools/build-engine.sh server).");
        var program = Path.Combine(AppContext.BaseDirectory, "Space3d.Server.dll");

        var compiled = Play.Compile(Code);
        var folder = Directory.CreateTempSubdirectory("space3d-server-test-").FullName;
        Process? server = null;
        var said = new StringBuilder();
        try
        {
            File.WriteAllBytes(Path.Combine(folder, "game.dll"), compiled.Dll!);
            File.WriteAllText(Path.Combine(folder, "game.json"),
                """{ "title": "Arena", "dll": "game.dll", "files": { "game.dll": {} } }""");
            var (port, admin) = (FreePort(), FreePort());
            var start = new ProcessStartInfo(Dotnet())
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                WorkingDirectory = folder,
            };
            start.ArgumentList.Add(program);
            start.ArgumentList.Add(folder);
            start.Environment["SPACE3D_SERVER_NATIVE"] = library;
            start.Environment["SPACE3D__GAME__BIND"] = $"127.0.0.1:{port}";
            start.Environment["SPACE3D__GAME__PUBLIC_URL"] = $"ws://127.0.0.1:{port}/play";
            start.Environment["SPACE3D__PLAYER_SERVICE__BIND"] = $"127.0.0.1:{port}";
            start.Environment["SPACE3D__ADMIN__BIND"] = $"127.0.0.1:{admin}";
            server = Process.Start(start)!;
            server.OutputDataReceived += (_, line) => { lock (said) said.AppendLine(line.Data); };
            server.ErrorDataReceived += (_, line) => { lock (said) said.AppendLine(line.Data); };
            server.BeginOutputReadLine();
            server.BeginErrorReadLine();

            using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(5) };
            var waited = Stopwatch.StartNew();
            while (true)
            {
                Assert.False(server.HasExited, $"The server ended:\n{said}");
                Assert.True(waited.Elapsed < TimeSpan.FromSeconds(60), $"The server is not ready:\n{said}");
                try
                {
                    if ((await http.GetAsync($"http://127.0.0.1:{admin}/readyz")).IsSuccessStatusCode) break;
                }
                catch (HttpRequestException) { }
                catch (TaskCanceledException) { }
                await Task.Delay(100);
            }

            var game = Assembly.Load(compiled.Dll!);
            var url = $"ws://127.0.0.1:{port}/play";
            using var first = NetSession.Connect(game, url, "carol");
            using var second = NetSession.Connect(game, url, "dan");
            var (carol, dan) = (first.Me, second.Me);
            void Both(Func<bool> done, string what) =>
                Assert.True(StepBoth(first, second, done), $"Not {what}: {carol.Status}, {dan.Status}\n{said}");

            Both(() => carol.Connected && dan.Connected && carol.Things.Count == 2 && dan.Things.Count == 2, "both in");
            carol.Hold(("Z", 1f));
            // Both views: the clients here run at under half of real time (they take turns), so hers can be behind his.
            Both(() => Named(dan, "carol").Pose.Position.Z > 1 && Mine(carol).Pose.Position.Z > 1, "carol walked");
            carol.Hold(("Z", 0f));
            carol.Send("Say", ("Text", "over the wire"));
            Both(() => dan.Heard.Count > 0, "a message");
            Assert.Equal("Said", dan.Heard[0].Name);

            var drained = await http.PostAsync($"http://127.0.0.1:{admin}/admin/v1/drain", null);
            Assert.True(drained.IsSuccessStatusCode, $"{drained.StatusCode}");
            Assert.True(server.WaitForExit(TimeSpan.FromSeconds(30)), $"The server did not end:\n{said}");
            server.WaitForExit();   // and for the last lines it said
            Assert.True(server.ExitCode == 0, $"Exit code {server.ExitCode}:\n{said}");
            // The room heard of each player who was still there as the server stopped.
            Assert.Contains("gone: carol", said.ToString());
            Assert.Contains("gone: dan", said.ToString());
        }
        finally
        {
            if (server is { HasExited: false }) server.Kill(entireProcessTree: true);
            server?.WaitForExit();
            server?.Dispose();
            Directory.Delete(folder, recursive: true);
        }
    }

    static bool StepBoth(NetSession first, NetSession second, Func<bool> done)
    {
        for (var tick = 0; tick < 600; tick++)
        {
            if (done()) return true;
            first.Step();
            second.Step();
        }
        return done();
    }

    static readonly HashSet<int> picked = [];

    /// <summary>
    /// A port that nobody listens on, below those that systems give to connections (from 32768 up on Linux, 49152 on
    /// macOS and Windows): no connection takes it before the server listens, which it does only once .NET and the
    /// engine are loaded.
    /// </summary>
    static int FreePort()
    {
        while (true)
        {
            var port = Random.Shared.Next(20_000, 32_000);
            if (!picked.Add(port)) continue;
            try
            {
                using var listener = new TcpListener(System.Net.IPAddress.Loopback, port);
                listener.Start();
                return port;
            }
            catch (SocketException) { }
        }
    }

    /// <summary>The dotnet that runs these tests.</summary>
    static string Dotnet() =>
        Environment.GetEnvironmentVariable("SPACE3D_DOTNET") is { Length: > 0 } given
            ? given
            : Environment.GetEnvironmentVariable("DOTNET_HOST_PATH") is { Length: > 0 } host ? host : "dotnet";
}
