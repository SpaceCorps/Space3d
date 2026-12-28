using System.Numerics;
using Space3d.Testing;

namespace Space3d.Tests;

public class MouseTests
{
    const string Code = """
        public class G : Game
        {
            public Vector2 At, Screen;
            public int Presses, Held;
            public override void Setup() => Input.Button("fire", Key.MouseLeft, Key.Space);
            public override void Tick()
            {
                (At, Screen) = (Input.Mouse, Input.ScreenSize);
                if (Input.Pressed("fire")) Presses++;
                if (Input.Held("fire")) Held++;
            }
        }
        """;

    static T Field<T>(TestGame game, string name) => (T)game.AnyGame.GetType().GetField(name)!.GetValue(game.AnyGame)!;

    [Fact]
    public void A_game_sees_where_the_mouse_is_and_its_buttons()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(2);
        Assert.Equal(new(1280, 720), Field<Vector2>(game, "Screen"));
        Assert.Equal(Vector2.Zero, Field<Vector2>(game, "At"));

        game.Mouse(new(300, 200));
        game.Down(Key.MouseLeft);
        game.Step(3);
        Assert.Equal(new(300, 200), Field<Vector2>(game, "At"));
        Assert.Equal((1, 3), (Field<int>(game, "Presses"), Field<int>(game, "Held")));

        game.Up(Key.MouseLeft);
        game.Step(2);
        Assert.Equal((1, 3), (Field<int>(game, "Presses"), Field<int>(game, "Held")));
    }
}
