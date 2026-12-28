using System.Numerics;
using Space3d.Testing;

namespace Space3d.Tests;

/// <summary>Games that do something wrong or unusual.</summary>
public class BreakTests
{
    static object? Field(TestGame game, string name) => game.AnyGame.GetType().GetField(name)!.GetValue(game.AnyGame);

    [Fact]
    public void An_error_names_class_method_and_thing_and_stops_the_game()
    {
        using var game = Play.Game("""
            public class G : Game;
            public class Bad : Behaviour
            {
                public override void Tick() { if (Time.Tick == 5) { int[] none = []; none[3] = 1; } }
            }
            """, ("culprit", "\"Bad\": {}"));
        Assert.True(game.Step(5));
        Assert.False(game.Step(5));
        Assert.Contains("IndexOutOfRangeException", game.Error);
        Assert.Contains("in Bad.Tick on \"culprit\"", game.Error);
        Assert.Contains("src/Game.cs:line 4", game.Error.Replace('\\', '/'));
        game.Restart();
        Assert.True(game.Step(3));
        Assert.Equal("", game.Error);
    }

    [Fact]
    public void A_disposed_game_leaves_no_engine_to_write_into()
    {
        var game = Play.Game("public class G : Game;", ("thing", Play.Box));
        Assert.True(game.Step());
        game.Dispose();
        // Its memory is free now: a room's Log.Warn, or whatever logs next, is not to reach it.
        Assert.Null(Engine.Current);
    }

    [Theory]
    [InlineData("\"Nobody\": {}", "there is no `class Nobody : Behaviour`")]
    [InlineData("\"Known\": {\"Speed\": \"fast\"}", "Known.Speed of \"thing\" is not a Single")]
    [InlineData("\"Known\": {\"Sped\": 1.0}", "sets Known.Sped, and Known has no such public field")]
    public void A_wrong_scene_says_what_is_wrong(string components, string message)
    {
        using var game = Play.Game("public class G : Game; public class Known : Behaviour { public float Speed; }", ("thing", components));
        Assert.False(game.Step());
        Assert.Contains(message, game.Error);
    }

    [Fact]
    public void A_missing_scene_says_so()
    {
        using var game = Play.Game("public class G : Game { public override void Setup() => Scene = \"assets/no.ron\"; }", ("thing", Play.Box));
        Assert.False(game.Step());
        Assert.Contains("assets/no.ron", game.Error);
    }

    [Fact]
    public void Using_a_thing_that_is_gone_is_an_error()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                Entity box;
                public bool AliveAfter;
                public override void Start() => box = Spawn("assets/box.ron", new Vector3(5, 5, 5));
                public override void Tick()
                {
                    if (Time.Tick == 2) { box.Despawn(); box.Despawn(); AliveAfter = box.Alive; }
                    if (Time.Tick == 4) box.Position = Vector3.One;
                }
            }
            """, ("thing", Play.Box));
        Assert.True(game.Step(4));
        Assert.Equal(false, Field(game, "AliveAfter"));
        Assert.False(game.Step());
        Assert.Contains("This thing is gone", game.Error);
    }

    [Fact]
    public void A_new_thing_in_the_same_slot_is_not_the_old_one()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                Entity old, made;
                public bool OldAlive = true, NewAlive;
                public override void Tick()
                {
                    if (Time.Tick == 0) old = Spawn("assets/box.ron", new Vector3(0, 50, 0));
                    if (Time.Tick == 1) old.Despawn();
                    if (Time.Tick == 2) made = Spawn("assets/box.ron", new Vector3(0, 60, 0));
                    if (Time.Tick == 3) { OldAlive = old.Alive; NewAlive = made.Alive && made.Position.Y > 59; }
                }
            }
            """, ("thing", Play.Box));
        Assert.True(game.Step(5), game.Error);
        Assert.Equal((false, true), ((bool)Field(game, "OldAlive")!, (bool)Field(game, "NewAlive")!));
        Assert.Equal(0, game.Counts.Stale);
    }

    [Fact]
    public void Two_things_that_remove_each_other_are_both_gone()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                public int Hits;
                public override void Start()
                {
                    Spawn("assets/box.ron", new Vector3(20, 10, 0)).Add(new Mine());
                    Spawn("assets/box.ron", new Vector3(20, 11.5f, 0)).Add(new Mine());
                }
            }
            public class Mine : Behaviour<G>
            {
                public override void Start() { if (Position.Y > 11) Velocity = new Vector3(0, -5, 0); }
                public override void Hit(Entity other) { Game.Hits++; Entity.Despawn(); other.Despawn(); }
            }
            """, ("thing", Play.Box));
        Assert.True(game.Step(60), game.Error);
        Assert.Equal(1, Field(game, "Hits"));
        Assert.Equal(1, game.Counts.Things);
    }

    [Fact]
    public void A_position_that_is_no_number_is_refused_and_the_game_plays_on()
    {
        using var game = Play.Game("""
            public class G : Game { public override void Tick() => Find("thing").Position = new Vector3(float.NaN, 0, 0); }
            """, ("thing", Play.Box));
        Assert.True(game.Step(30), game.Error);
        Assert.True(game.Counts.NotFinite >= 29);
        Assert.False(float.IsNaN(game.Find("thing").Position.Y));
    }

    [Fact]
    public void More_things_than_there_is_room_for_is_an_error_and_not_a_crash()
    {
        using var game = Play.Game("""
            public class G : Game { public override void Start() { for (var i = 0; i < 20000; i++) Spawn("assets/dot.ron", Vector3.Zero); } }
            """, ("thing", Play.Box));
        Assert.False(game.Step());
        Assert.Contains("dot.ron", game.Error); // no such file here; the limit itself is in the bench game below
        using var full = Play.Sample("bench", scene => scene.Replace("\"Count\": 100", "\"Count\": 20000"));
        Assert.False(full.Step(2));
        Assert.Contains("There can be 16384 things at once", full.Error);
    }

    /// <summary>All the ways in which people write it. With `Entity` as a struct four of them did not compile.</summary>
    [Fact]
    public void A_thing_can_be_moved_however_it_was_found()
    {
        const string code = """
            public class G : Game
            {
                Entity kept; Entity[] many; readonly List<Entity> list = []; readonly Dictionary<string, Entity> named = [];
                public override void Start()
                {
                    Find("under").Position = new Vector3(70, 0, 0);
                    kept = Spawn("assets/box.ron", new Vector3(10, 0, 0));
                    many = [Spawn("assets/box.ron", new Vector3(20, 0, 0))];
                    list.Add(Spawn("assets/box.ron", new Vector3(30, 0, 0)));
                    named["it"] = Spawn("assets/box.ron", new Vector3(40, 0, 0));
                }
                public override void Tick()
                {
                    if (Time.Tick != 3) return;
                    kept.Position = new Vector3(10, 7, 0);
                    many[0].Position = new Vector3(20, 7, 0);
                    list[0].Position = new Vector3(30, 7, 0);
                    foreach (var one in list) one.Rotation = new Quaternion(0, 1, 0, 0);
                    named["it"].Position += new Vector3(0, 7, 0);
                    Find("found").Position = new Vector3(50, 7, 0);
                    foreach (var other in All<Mover>()) other.Entity.Scale = new Vector3(2, 2, 2);
                    if (Physics.Ray(new Vector3(70, 5, 0), Dir.Down, 20) is { Entity: { } hit }) hit.Position = new Vector3(70, 7, 0);
                }
            }
            public class Mover : Behaviour
            {
                public override void Tick() { if (Time.Tick == 3) { Entity.Position = new Vector3(60, 7, 0); Entity.Velocity += new Vector3(0, 1, 0); } }
            }
            """;
        var compiled = Play.Compile(code);
        Assert.Equal([], compiled.Messages);
        const string still = "\"Body\": {\"kind\": \"moved\"}, \"MeshSource\": {\"Cube\": {\"size\": 1.0}}";
        using var game = Play.Game(code, ("found", still), ("mover", $"\"Mover\": {{}}, {Play.Box}"), ("under", still));
        Assert.True(game.Step(5), game.Error);
        // Nothing but a write puts a thing up there, and it begins to fall in the step after it.
        var up = game.AllThings.Where(thing => thing.Position.Y > 6.9f).Select(thing => (int)MathF.Round(thing.Position.X)).Order();
        Assert.Equal([10, 20, 30, 40, 50, 60, 70], up);
        Assert.Equal(new Vector3(2, 2, 2), game.Find("mover").Scale);
    }

    [Fact]
    public void After_a_restart_the_things_of_the_game_before_are_gone()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                static Entity before;
                public static bool Known, StillThere = true;
                public override void Start() { Known = before != null; if (before != null) StillThere = before.Alive; before = Find("thing"); }
            }
            """, ("thing", Play.Box));
        Assert.True(game.Step(3), game.Error);
        game.Restart();
        Assert.True(game.Step(3), game.Error);
        Assert.Equal((true, false), ((bool)Field(game, "Known")!, (bool)Field(game, "StillThere")!));
    }

    [Fact]
    public void Rays_ask_the_engine()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                public float Down, Many; public string Name = ""; public bool Miss = true;
                public override void Tick()
                {
                    var hit = Physics.Ray(new Vector3(0, 5, 0), Dir.Down, 20);
                    (Down, Name) = (hit.Distance, hit.Entity.Name);
                    Miss = Physics.Ray(new Vector3(50, 5, 0), Dir.Down, 20).Hit;
                    Span<Ray> rays = stackalloc Ray[3]; Span<RayHit> hits = stackalloc RayHit[3];
                    for (var i = 0; i < 3; i++) rays[i] = new Ray(new Vector3(0, 5 + i, 0), Dir.Down, 20);
                    Physics.Rays(rays, hits);
                    Many = hits[2].Distance - hits[0].Distance;
                }
            }
            """, ("ground", "\"Body\": {\"kind\": \"fixed\"}, \"MeshSource\": {\"Cube\": {\"size\": 1.0}}"));
        Assert.True(game.Step(3), game.Error);
        Assert.Equal(4.5f, (float)Field(game, "Down")!, 3);
        Assert.Equal(2f, (float)Field(game, "Many")!, 3);
        Assert.Equal(("ground", false), ((string)Field(game, "Name")!, (bool)Field(game, "Miss")!));
    }

    [Fact]
    public void Timers_run_at_their_ticks()
    {
        using var game = Play.Game("""
            public class G : Game
            {
                public string Ticks = "";
                public override void Start() { After(0.05f, () => Ticks += $"a{Time.Tick} "); Every(0.1f, () => Ticks += $"e{Time.Tick} "); }
            }
            """, ("thing", Play.Box));
        game.Step(20);
        Assert.Equal("a3 e6 e12 e18 ", Field(game, "Ticks"));
    }

    [Theory]
    [InlineData("class G : Game { public override void Tick() => System.IO.File.Delete(\"x\"); }")]
    [InlineData("class G : Game { public override void Tick() => System.Environment.Exit(1); }")]
    [InlineData("class G : Game { public override void Tick() => System.Diagnostics.Process.Start(\"x\"); }")]
    public void What_the_browser_does_not_have_is_an_error_with_a_line(string code)
    {
        var compiled = Play.Compile(code);
        Assert.Null(compiled.Dll);
        Assert.StartsWith("src/Game.cs(1,", compiled.Messages[0]);
    }

    [Fact]
    public void A_mistake_is_a_message_with_file_and_line()
    {
        var compiled = Play.Compile("public class G : Game\n{\n    public override void Tick() => Speed = 1;\n}\n");
        Assert.Null(compiled.Dll);
        Assert.Equal("src/Game.cs(3,36): error CS0103: The name 'Speed' does not exist in the current context", compiled.Messages[0]);
    }

    [Theory]
    [InlineData("")]
    [InlineData("public abstract class Base : Game; public class Known : Behaviour;")]
    public void Without_a_game_there_is_a_message_and_no_dll(string code)
    {
        var compiled = Play.Compile(code);
        Assert.Null(compiled.Dll);
        Assert.Contains("no class that is a Game", Assert.Single(compiled.Messages));
    }

    [Fact]
    public void A_game_can_stand_on_a_class_of_its_own() =>
        Assert.NotNull(Play.Compile("public abstract class Base : Game; public class G : Base;").Dll);
}
