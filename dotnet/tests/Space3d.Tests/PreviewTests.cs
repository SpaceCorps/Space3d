using System.Numerics;
using System.Reflection;
using System.Text;
using Space3d.Testing;

namespace Space3d.Tests;

/// <summary>What people and agents run into first: things that are gone, large scenes, errors that say nothing, loops.</summary>
public class PreviewTests
{
    static object? Field(TestGame game, string name) => game.AnyGame.GetType().GetField(name)!.GetValue(game.AnyGame);

    const string Hunt = """
        public class G : Game;
        public class Coin : Behaviour { }
        public class Hunter : Behaviour
        {
            public string Way = "";
            Coin target;
            public override void Start() { target = Find("coin").Get<Coin>(); target.Position = new Vector3(50, 0, 0); }
            public override void Tick()
            {
                if (Time.Tick == 3) { target.Entity.Despawn(); target.Position += Vector3.UnitX; }
                if (Time.Tick < 5) return;
                if (Way == "read") Position = target.Position;
                if (Way == "write") target.Velocity = Vector3.One;
                if (Way == "ask" && target.Entity.Alive) Position = target.Position;
            }
        }
        """;

    [Theory]
    [InlineData("read")]
    [InlineData("write")]
    public void A_behaviour_whose_thing_is_gone_is_an_error_and_not_zeros(string way)
    {
        using var game = Play.Game(Hunt, ("coin", "\"Coin\": {}"), ("hunter", $"\"Hunter\": {{\"Way\": \"{way}\"}}"));
        Assert.True(game.Step(5), game.Error);
        Assert.False(game.Step());
        Assert.Contains("This Coin is gone with its thing \"coin\"", game.Error);
        Assert.Contains("in Hunter.Tick on \"hunter\"", game.Error);
    }

    [Fact]
    public void Who_asks_first_whether_the_thing_is_there_plays_on()
    {
        using var game = Play.Game(Hunt, ("coin", "\"Coin\": {}"), ("hunter", "\"Hunter\": {\"Way\": \"ask\"}"));
        Assert.True(game.Step(20), game.Error);
    }

    [Fact]
    public void A_behaviour_kept_over_a_restart_does_not_move_the_new_thing()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                static Kept kept;
                public string Said = "";
                public override void Start()
                {
                    if (kept != null) try { kept.Position = new Vector3(-7, 0, 0); } catch (InvalidOperationException error) { Said = error.Message; }
                    kept = Find("thing").Get<Kept>();
                }
            }
            public class Kept : Behaviour { }
            """, ("thing", "\"Kept\": {}"));
        Assert.True(game.Step(2), game.Error);
        game.Restart();
        Assert.True(game.Step(2), game.Error);
        Assert.Contains("This Kept is gone", (string)Field(game, "Said")!);
        Assert.Equal(Vector3.Zero, game.Find("thing").Position);
    }

    [Theory]
    [InlineData("Vector3 at; public B() { at = Position; }", "This B is on no thing yet")]
    [InlineData("int[] list = Make(); static int[] Make() => throw new InvalidOperationException(\"MY OWN MESSAGE\");", "InvalidOperationException: MY OWN MESSAGE")]
    [InlineData("static int all = int.Parse(\"seven\"); public override void Tick() => Position = new Vector3(all, 0, 0);", "FormatException")]
    [InlineData("public override void Tick() => throw new Odd(); class Odd : Exception { public override string Message => throw new Exception(\"no\"); }", "Odd: (its text cannot be shown: that throws a Exception)")]
    public void An_error_says_what_the_game_said(string body, string message)
    {
        using var game = Play.Game($"public class G : Game; public class B : Behaviour {{ {body} }}", ("thing", "\"B\": {}"));
        Assert.False(game.Step(2));
        Assert.Contains(message, game.Error);
        Assert.DoesNotContain("TargetInvocation", game.Error);
        Assert.DoesNotContain("TypeInitialization", game.Error);
        Assert.Contains("B", game.Error.Split('\n')[1]);
    }

    [Fact]
    public void A_scene_with_five_thousand_things_plays()
    {
        var things = Enumerable.Range(0, 5000).Select(i => ($"thing {i}", $"\"Dot\": {{\"Number\": {i}.0, \"Label\": \"number {i}\"}}")).ToArray();
        using var game = Play.Game("""
            public class G : Game { public int Sum; public override void Start() { foreach (var dot in All<Dot>()) if (dot.Label == $"number {dot.Number}") Sum += dot.Number; } }
            public class Dot : Behaviour { public int Number; public string Label = ""; }
            """, things);
        Assert.True(game.Step(3), game.Error);
        Assert.Equal((5000, 4999 * 5000 / 2), (game.Counts.Things, (int)Field(game, "Sum")!));
    }

    [Fact]
    public void A_scene_that_does_not_fit_takes_no_place()
    {
        var two = Encoding.UTF8.GetString(Play.Scene([("one", ""), ("two", "")]));
        using var game = Play.Game("""
            public class G : Game
            {
                public int Made = 1; public string Said = "";
                public override void Start()
                {
                    try { while (Made < 99999) { Spawn("assets/two.ron", default); Made += 2; } } catch (InvalidOperationException error) { Said = error.Message; }
                }
            }
            """, [("thing", "")], ("assets/two.ron", two));
        Assert.True(game.Step(2), game.Error);
        Assert.Contains("There can be 16384 things at once", (string)Field(game, "Said")!);
        Assert.Equal((16383, 16383), ((int)Field(game, "Made")!, game.Counts.Things));
        Assert.Equal(16383, game.AllThings.Count());
    }

    [Fact]
    public void No_touch_is_lost()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                public int Hits;
                public override void Start()
                {
                    for (var i = 0; i < 1600; i++) { Spawn("assets/box.ron", new Vector3(i * 3, 0, 0)).Add(new Told()); Spawn("assets/box.ron", new Vector3(i * 3, 0.9f, 0)); }
                }
            }
            public class Told : Behaviour<G> { public bool Hot; public override void Hit(Entity other) { if (!Hot) Game.Hits++; Hot = true; } }
            """, ("thing", ""));
        Assert.True(game.Step(6), game.Error);
        Assert.Equal(1600, Field(game, "Hits"));
    }

    [Theory]
    [InlineData("while (true) { }")]
    [InlineData("while (true) try { throw new Exception(); } catch { }")]
    [InlineData("for (var i = 0; i < 10; i += 0) ;")]
    [InlineData("do Speed++; while (Speed != 0.5f);")]
    public void A_loop_that_never_ends_is_an_error_with_its_line(string loop)
    {
        using var game = Play.Game($$"""
            public class G : Game;
            public class Bad : Behaviour
            {
                float Speed;
                public override void Tick()
                {
                    {{loop}}
                }
            }
            """, ("culprit", "\"Bad\": {}"));
        Assert.False(game.Step());
        Assert.Contains("This loop does not end: src/Game.cs:7 went round for 5 seconds.", game.Error);
        Assert.Contains("in Bad.Tick on \"culprit\"", game.Error);
    }

    [Fact]
    public void The_guards_in_loops_change_no_place_and_no_result()
    {
        // The mistake stands behind a loop, in its line.
        var compiled = Play.Compile("public class G : Game\n{\n    public override void Tick() { for (;;) { break; } Speed = 1; }\n}\n");
        Assert.Equal("src/Game.cs(3,55): error CS0103: The name 'Speed' does not exist in the current context", compiled.Messages[0]);
        using var game = Play.Game("""
            public class G : Game
            {
                public int Sum;
                public override void Start()
                {
                    for (var i = 0; i < 100000; i++)
                        if (i % 2 == 0) continue; else Sum++;
                    while (Sum > 7) Sum -= 7;
                    foreach (var one in Endless().Take(5)) Sum += one;
                }
                public override void Tick()
                {
                    for (var i = 0; i < 3; i++)
                        if (Time.Tick == 2 && i == 2)
                            throw new Exception("here");
                }
                static IEnumerable<int> Endless() { while (true) yield return 1; }
            }
            """, ("thing", ""));
        Assert.True(game.Step(2), game.Error);
        Assert.Equal((50000 - 1) % 7 + 1 + 5, Field(game, "Sum"));
        Assert.False(game.Step());
        Assert.Contains("src/Game.cs:line 15", game.Error.Replace('\\', '/'));
    }

    [Theory]
    [InlineData("foreach (var type in typeof(string).Assembly.GetTypes()) if (type.Name == \"File\") type.GetMethods()[0].Invoke(null, null);", "System.Reflection.Assembly", 41)]
    [InlineData("var made = Delegate.CreateDelegate(typeof(Func<string, string>), Type.GetType(\"System.IO.File\"), \"ReadAllText\");", "System.Type.GetType", 95)]
    [InlineData("var list = new int[1]; System.Runtime.CompilerServices.Unsafe.Add(ref list[0], 9999999) = 1;", "System.Runtime.CompilerServices.Unsafe", 90)]
    [InlineData("Log.Info(typeof(string).Module.ToString());", "System.Reflection.Module", 59)]
    [InlineData("System.Threading.Thread.Sleep(1);", "System.Threading.Thread", 52)]
    public void What_leads_out_of_the_game_is_refused(string code, string what, int column)
    {
        var compiled = Play.Compile($"public class G : Game\n{{\n    public override void Tick() {{ {code} }}\n}}\n");
        Assert.Null(compiled.Dll);
        // Trimmed away already is as good.
        Assert.StartsWith("src/Game.cs(3,", compiled.Messages[0]);
        if (compiled.Messages[0].Contains("SPACE3D1")) Assert.Contains(compiled.Messages, one => one.StartsWith($"src/Game.cs(3,{column}): error SPACE3D1: A game cannot use {what}."));
    }

    /// <summary>Much of the language needs something of .NET that the compiler writes itself: it must be left in the trimmed files, and not be refused.</summary>
    [Fact]
    public void Ordinary_CSharp_compiles_against_the_trimmed_files() => Assert.Equal([], Play.Compile("""
        public enum Mood { Calm, Angry }
        public record Item(string Name, int Price);
        public record struct Cell(int X, int Y);
        class G : Game {
          int this[int at] => at; public override void Setup() => Input.Stick("move", Keys.Wasd, Keys.Arrows);
          static IEnumerable<int> Some() { yield return 1; }
          event System.Action Done; System.Action<int> later; readonly object key = new();
          Dictionary<Cell, Item> map = new(); SortedDictionary<string,int> sorted = new(); Stack<int> stack = new(); PriorityQueue<string, float> queue = new(); LinkedList<int> chain = new();
          public override void Tick() {
            Done += Tick; Done -= Tick; later += x => { }; Done?.Invoke(); lock (key) { }
            map[new(1,2)] = new Item("a", 3) with { Price = 4 }; var (n, p) = map[new(1,2)];
            var q = from i in map.Values where i.Price > 2 orderby i.Name descending select i.Name; var joined = string.Join(", ", q);
            var g = map.GroupBy(x => x.Value.Price).ToDictionary(x => x.Key, x => x.Sum(y => y.Value.Price));
            switch (joined) { case "a": case "b": case "c": case "d": case "e": case "f": case "g": case "h": Log.Info("x"); break; }
            var mood = Enum.Parse<Mood>("Calm"); foreach (var m in Enum.GetValues<Mood>()) Log.Info($"{m} {m:D} {1.5f:0.0,8} {Math.PI:F2}");
            int[] a = [3,1,2]; Array.Sort(a, (x, y) => y - x); var last = a[^1]; var part = a[1..]; Span<int> s = stackalloc int[4]; s[..2].Fill(1); s.Clear();
            var grid = new int[4,4]; grid[1,1] = 2; var jag = new float[3][]; string t = "a b c".Split(' ')[1].ToUpper().PadLeft(4) + 'x' + 5; t = t.Replace("x", "y").Trim(); bool has = t.Contains("B") && t.StartsWith('B');
            int? maybe = null; int num = maybe ?? 5; checked { num += 2; } num = Math.Clamp(num, 0, 3); num <<= 2; if (int.TryParse("5", out var five)) num = five;
            object o = num; if (o is int and > 3) { } var desc = o switch { int i when i > 2 => "big", string str => str, null => "none", _ => "?" };
            try { throw new ArgumentException("x"); } catch (Exception e) when (e.Message.Length > 0) { } finally { }
            var sb = new System.Text.StringBuilder(); sb.Append(1).Append("a").AppendLine($"{num}"); var hs = new HashSet<int>(a); var list = a.ToList(); list.Sort(); list.RemoveAll(x => x > 1); var copy = list.OrderBy(x => x).ThenBy(x => -x).First();
            ReadOnlySpan<int> numbers = [1, 2, 3, this[4]]; List<int> both = [.. Some(), .. numbers]; var name = GetType().Name;
            decimal money = 1.5m; money += 2;  var c = (char)('a' + num); DateTime.Now.ToString();
          }
          System.Collections.IEnumerator Co() { yield return null; }
          static T Make<T>() where T : new() => new T();
        }
        """).Messages);

    /// <summary>.NET for the browser knows only a method and a place in it; the page looks its line up in this list.</summary>
    [Fact]
    public void The_list_of_lines_leads_from_a_place_to_its_line()
    {
        var compiled = Play.Compile("public class G : Game\n{\n    public override void Tick()\n    {\n        var one = Time.Tick;\n        if (one > 0)\n            throw new Exception();\n    }\n}\n");
        var token = Assembly.Load(compiled.Dll!).GetType("G")!.GetMethod("Tick")!.MetadataToken.ToString("x");
        var method = System.Text.Json.JsonDocument.Parse(compiled.Lines).RootElement.GetProperty(token);
        Assert.Equal("src/Game.cs", method[0].GetString());
        var lines = method[1].EnumerateArray().Select(point => point[1].GetInt32()).ToArray();
        Assert.True(lines.Contains(5) && lines.Contains(6) && lines.Contains(7) && lines.All(line => line is >= 4 and <= 8), string.Join(",", lines));
        var places = method[1].EnumerateArray().Select(point => point[0].GetInt32()).ToArray();
        Assert.Equal(places.Order(), places);
    }

    [Fact]
    public void A_sound_that_is_not_there_is_told_once_and_the_game_plays_on()
    {
        using var game = Play.Game("""public class G : Game { public override void Tick() => Sound.Play("assets/no.wav"); }""", ("thing", ""));
        Assert.True(game.Step(10), game.Error);
        Assert.Equal(["assets/no.wav cannot be played: there is no file assets/no.wav"], game.Problems());
        Assert.Empty(game.Problems());
    }

    [Fact]
    public void A_model_that_is_not_there_stops_the_start()
    {
        using var game = Play.Game("public class G : Game;", ("ship", "\"MeshSource\": {\"File\": {\"path\": \"assets/models/ship.glb\"}}"));
        Assert.False(game.Step());
        Assert.Contains("assets/scene.ron: `ship` shows assets/models/ship.glb, and there is no such file", game.Error);
    }

    [Theory]
    [InlineData("float.PositiveInfinity")]
    [InlineData("float.NaN")]
    [InlineData("-1")]
    public void A_timer_wants_a_number(string seconds)
    {
        using var game = Play.Game($"public class G : Game {{ public override void Start() => After({seconds}, () => {{ }}); }}", ("thing", ""));
        Assert.False(game.Step());
        Assert.Contains("A timer cannot wait", game.Error);
    }

    [Fact]
    public void A_very_long_path_is_an_error()
    {
        using var game = Play.Game("""public class G : Game { public override void Start() => Spawn(new string('ä', 33000), default); }""", ("thing", ""));
        Assert.False(game.Step());
        Assert.Contains("too long", game.Error);
    }

    [Fact]
    public void After_dispose_everything_is_gone_and_nothing_breaks()
    {
        var game = Play.Game("public class G : Game;", ("thing", Play.Box));
        Assert.True(game.Step(2), game.Error);
        var thing = game.Find("thing");
        game.Dispose();
        game.Dispose();
        Assert.False(thing.Alive);
        Assert.Throws<InvalidOperationException>(() => thing.Position);
        Assert.Throws<ObjectDisposedException>(() => game.Step());
        Assert.Throws<ObjectDisposedException>(() => game.Restart());
    }

    [Fact]
    public void Games_on_several_threads_take_turns()
    {
        var prints = new ulong[4];
        Parallel.For(0, 4, i =>
        {
            using var game = Play.Sample("roll-and-collect");
            for (var tick = 0; tick < 200; tick++) Assert.True(game.Step(), game.Error);
            prints[i] = game.Fingerprint();
        });
        Assert.Single(prints.Distinct());
    }
}
