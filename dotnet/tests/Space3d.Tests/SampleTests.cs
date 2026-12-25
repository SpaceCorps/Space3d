using System.Numerics;
using System.Reflection;
using Space3d.Testing;

namespace Space3d.Tests;

public class SampleTests
{
    static int Score(TestGame game) => (int)game.AnyGame.GetType().GetField("Score")!.GetValue(game.AnyGame)!;
    static Script Player => Script.Read(File.ReadAllText(Path.Combine(Play.Root, "samples/roll-and-collect/play.txt")));

    [Fact]
    public void The_same_keys_give_the_same_world_at_every_tick()
    {
        using var one = Play.Sample("roll-and-collect");
        var first = Player.Play(one, 3600);
        using var two = Play.Sample("roll-and-collect");
        var second = Player.Play(two, 3600);
        Assert.Equal(first, second);
        Assert.True(Score(one) > 0, "the player collected nothing");
        Assert.Equal(3600, first.Distinct().Count());
    }

    /// <summary>
    /// In the same engine the physics keeps no promise about the last bits: only a new engine does.
    /// </summary>
    [Fact]
    public void A_restart_in_a_jump_begins_the_game_anew()
    {
        using var game = Play.Sample("roll-and-collect");
        game.Step(120);
        game.Down(Key.Space);
        game.Step(20);
        game.Up(Key.Space);
        Assert.True(game.Find("ball").Position.Y > 1f);
        game.Restart();
        game.Step(60);
        Assert.Equal(0, Score(game));
        Assert.InRange(Vector3.Distance(game.Find("ball").Position, new Vector3(0, 0.5f, 0)), 0f, 0.01f);
        Assert.Equal((4, 4, 2), (game.Counts.Things, game.Counts.Entities, game.Counts.Bodies));
    }

    [Fact]
    public void The_ball_rolls_with_the_arrow()
    {
        using var game = Play.Sample("roll-and-collect");
        game.Step(60);
        var before = game.Find("ball").Position;
        game.Down(Key.ArrowRight);
        game.Step(60);
        var moved = game.Find("ball").Position - before;
        Assert.InRange(moved.X, 3f, 6f);
        Assert.InRange(MathF.Abs(moved.Z), 0f, 0.05f);
    }

    [Fact]
    public void One_press_is_one_jump()
    {
        using var game = Play.Sample("roll-and-collect");
        game.Step(60);
        game.Down(Key.Space);
        var jumps = 0;
        var before = game.Find("ball").Velocity.Y;
        for (var i = 0; i < 180; i++)
        {
            game.Step();
            var now = game.Find("ball").Velocity.Y;
            if (now > 4f && now > before + 3f) jumps++; // the landing is a change of speed too
            before = now;
        }
        Assert.Equal(1, jumps);
        Assert.InRange(game.Find("ball").Position.Y, 0.45f, 0.55f);
    }

    [Fact]
    public void The_ball_falls_and_comes_back()
    {
        using var game = Play.Sample("roll-and-collect");
        game.Step(30);
        game.Down(Key.ArrowRight);
        var lowest = 0f;
        var farthest = 0f;
        for (var i = 0; i < 400; i++)
        {
            game.Step();
            lowest = MathF.Min(lowest, game.Find("ball").Position.Y);
            farthest = MathF.Max(farthest, game.Find("ball").Position.X);
            if (lowest < -9f && game.Find("ball").Position.Y > 0) break;
        }
        Assert.InRange(lowest, -11f, -9f);
        Assert.True(farthest > 8f);
        Assert.InRange(Vector3.Distance(game.Find("ball").Position, new Vector3(0, 1, 0)), 0f, 0.6f);
    }

    /// <summary>A model with a body is as large as its file says: 0.67 m high, so its middle rests at half of that.</summary>
    [Fact]
    public void A_model_with_a_body_falls_and_lands_on_the_floor()
    {
        using var game = Play.Sample("models");
        Assert.True(game.Step(), game.Error);
        Assert.InRange(game.Find("falling").Position.Y, 3.10f, 3.12f); // its middle is 0.11 above the place in the scene file
        Assert.True(game.Step(240), game.Error);
        Assert.InRange(game.Find("falling").Position.Y, 0.32f, 0.34f);
        Assert.Single(game.Find("falling").Behaviours);
        Assert.Equal((6, 7), (game.Counts.Things, game.Counts.Entities)); // the seventh shows the model
        game.Find("falling").Despawn();
        Assert.True(game.Step(2), game.Error);
        Assert.Equal((5, 5, 1), (game.Counts.Things, game.Counts.Entities, game.Counts.Bodies));
    }

    /// <summary>On .NET for the desktop, whose counter is exact. The library is the same in the browser.</summary>
    [Theory]
    [InlineData("behaviours")]
    [InlineData("behaviours-once")]
    [InlineData("entities")]
    [InlineData("rows")]
    [InlineData("rows-each")]
    [InlineData("bodies")]
    public void A_tick_with_a_thousand_things_makes_no_garbage(string way)
    {
        using var game = Play.Sample("bench", scene => scene.Replace("\"Count\": 100, \"Way\": \"behaviours\"", $"\"Count\": 1000, \"Way\": \"{way}\""));
        game.Step(300);
        var before = GC.GetAllocatedBytesForCurrentThread();
        game.Step(600);
        Assert.Equal(0, GC.GetAllocatedBytesForCurrentThread() - before);
        Assert.Equal("", game.Error);
    }

    [Fact]
    public void Things_that_come_and_go_leave_nothing()
    {
        using var game = Play.Sample("bench", scene => scene.Replace("\"Count\": 100, \"Way\": \"behaviours\"", "\"Count\": 200, \"Way\": \"churn\""));
        game.Step(60);
        Assert.Equal("", game.Error);
        var before = game.Counts;
        game.Step(600);
        var after = game.Counts;
        Assert.Equal((before.Things, before.Entities, before.Bodies, before.Meshes), (after.Things, after.Entities, after.Bodies, after.Meshes));
        Assert.Equal(200 + 4, after.Things);
    }
}
