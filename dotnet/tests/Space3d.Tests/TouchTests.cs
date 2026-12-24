using System.Numerics;
using Space3d.Testing;

namespace Space3d.Tests;

public class TouchTests
{
    const string Code = """
        public class G : Game
        {
            public Vector2 Stick;
            public override void Setup() { Input.Stick("move", Keys.Arrows); Input.Drag("move"); }
            public override void Tick() => Stick = Input.Stick("move");
        }
        """;

    static Vector2 Stick(TestGame game) => (Vector2)game.AnyGame.GetType().GetField("Stick")!.GetValue(game.AnyGame)!;

    [Fact]
    public void A_dragged_finger_is_a_stick_and_a_lifted_one_is_none()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(2);
        game.Finger(new(400, 400));
        game.Step(2);
        Assert.Equal(Vector2.Zero, Stick(game));

        game.Finger(new(400, 100)); // up on the screen is up on the stick
        game.Step(2);
        Assert.InRange(Stick(game).Y, 0.99f, 1.01f);
        Assert.InRange(Stick(game).X, -0.01f, 0.01f);

        game.LiftFinger();
        game.Step(2);
        Assert.Equal(Vector2.Zero, Stick(game));
    }

    [Fact]
    public void A_finger_and_a_key_together_are_not_faster()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Finger(new(100, 100));
        game.Step();
        game.Finger(new(900, 100));
        game.Down(Key.ArrowRight);
        game.Step(2);
        Assert.InRange(Stick(game).Length(), 0.99f, 1.01f);
    }

    /// <summary>The template compiles as the compile service does it; its own tests play it to the end.</summary>
    [Fact]
    public void The_template_plays()
    {
        using var game = Play.From("templates/basic");
        Assert.True(game.Step(120), game.Error);
        Assert.Equal(6, game.AllThings.Count(thing => thing.Name == "gem"));
    }
}
