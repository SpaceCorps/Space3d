using System.Numerics;
using Space3d.Testing;

namespace Space3d.Tests;

/// <summary>What a game uses on a phone: a button on the screen, the app leaving the screen, and closing.</summary>
public class PhoneTests
{
    const string Code = """
        public class G : Game
        {
            public Vector2 Stick, Mouse;
            public int Presses, Releases, Held, Pauses, Resumes, Ticked, Clicks, Unclicks;
            public bool Door;
            public override void Setup()
            {
                Input.Stick("move", Keys.Arrows);
                Input.Drag("move");
                Input.ScreenButton("jump", "Jump");
                Input.Button("click", Key.MouseLeft);
            }
            public override void Tick()
            {
                Stick = Input.Stick("move");
                Mouse = Input.Mouse;
                if (Input.Pressed("click")) Clicks++;
                if (Input.Released("click")) Unclicks++;
                if (Door) Input.ScreenButton("use", "Open", Corner.BottomLeft);
                else Input.RemoveScreenButton("use");
                if (Input.Pressed("jump")) Presses++;
                if (Input.Released("jump")) Releases++;
                if (Input.Held("jump")) Held++;
                if (++Ticked == 100) App.Quit();
            }
            public override void Paused() => Pauses++;
            public override void Resumed() => Resumes++;
        }
        """;

    static T Field<T>(TestGame game, string name) => (T)game.AnyGame.GetType().GetField(name)!.GetValue(game.AnyGame)!;

    static (int Presses, int Releases, int Held) Jump(TestGame game) =>
        (Field<int>(game, "Presses"), Field<int>(game, "Releases"), Field<int>(game, "Held"));

    static (int Down, int Up) Clicked(TestGame game) => (Field<int>(game, "Clicks"), Field<int>(game, "Unclicks"));

    static void Door(TestGame game, bool there)
    {
        game.AnyGame.GetType().GetField("Door")!.SetValue(game.AnyGame, there);
        game.Step(3);
        Assert.Equal(there, game.ButtonCentre("use") != null);
    }

    static void DragsUp(TestGame game)
    {
        var stick = Field<Vector2>(game, "Stick");
        Assert.InRange(stick.X, -0.01f, 0.01f);
        Assert.InRange(stick.Y, 0.99f, 1.01f);
    }

    [Fact]
    public void On_a_phone_a_finger_is_the_mouse_unless_it_is_on_a_button()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.TouchAsMouse = true;
        game.Step(2);
        var button = game.ButtonCentre("jump")!.Value;

        game.Finger(button);
        game.Step(3);
        Assert.Equal((1, 0, 3), Jump(game));
        Assert.Equal((0, 0), Clicked(game));

        // Another finger, beside the held button: it is the mouse and the stick.
        game.Finger(new(400, 400), 1);
        game.Step(3);
        Assert.Equal((1, 0), Clicked(game));
        Assert.Equal(new Vector2(400, 400), Field<Vector2>(game, "Mouse"));
        game.Finger(new(400, 100), 1);
        game.Step(3);
        DragsUp(game);
        Assert.Equal(new Vector2(400, 100), Field<Vector2>(game, "Mouse"));
        Assert.Equal((1, 0, 9), Jump(game));

        game.LiftFinger(1);
        game.Step(3);
        Assert.Equal((1, 1), Clicked(game));
        game.LiftFinger();
        game.Step(2);
        Assert.Equal((1, 1), Clicked(game));
        Assert.Equal((1, 1, 12), Jump(game));
        Assert.Equal("", game.Error);
    }

    [Fact]
    public void A_drag_stays_the_stick_while_a_button_comes_and_goes()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(2);
        // A thumb comes down at the bottom left and drags up. Then a button appears where it came down.
        game.Finger(new(60, 668));
        game.Step(2);
        game.Finger(new(60, 400));
        game.Step(2);
        DragsUp(game);
        Door(game, true);
        Assert.Equal(new Vector2(60, 668), game.ButtonCentre("use"));
        DragsUp(game);
        game.LiftFinger();
        game.Step(2);

        // A finger rests on that button while another drags. The button goes: its finger does not take the stick.
        game.Finger(new(60, 668));
        game.Step(2);
        game.Finger(new(400, 600), 1);
        game.Step(2);
        game.Finger(new(400, 300), 1);
        game.Step(2);
        DragsUp(game);
        Door(game, false);
        DragsUp(game);
        Assert.Equal("", game.Error);
    }

    [Fact]
    public void A_finger_on_a_button_on_the_screen_presses_it_and_is_no_stick()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(2);
        var button = game.ButtonCentre("jump")!.Value;
        // In the bottom right corner of the picture of 1280 by 720.
        Assert.InRange(button.X, 1150, 1264);
        Assert.InRange(button.Y, 630, 704);

        game.Finger(button);
        game.Step(3);
        Assert.Equal((1, 0, 3), Jump(game));
        game.Finger(button - new Vector2(300, 0)); // dragged away, it holds on
        game.Step(2);
        Assert.Equal((1, 0, 5), Jump(game));
        Assert.Equal(Vector2.Zero, Field<Vector2>(game, "Stick"));

        game.LiftFinger();
        game.Step(2);
        Assert.Equal((1, 1, 5), Jump(game));

        game.Finger(button); // down and up within one tick
        game.LiftFinger();
        game.Step(2);
        Assert.Equal((2, 2, 5), Jump(game));
        Assert.Equal("", game.Error);
    }

    [Fact]
    public void The_mouse_clicks_a_button_on_the_screen()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(2);
        game.Mouse(game.ButtonCentre("jump")!.Value);
        game.Down(Key.MouseLeft);
        game.Step(2);
        game.Up(Key.MouseLeft);
        game.Step(2);
        Assert.Equal((1, 1, 2), Jump(game));
    }

    [Fact]
    public void The_game_is_told_when_the_app_leaves_the_screen_and_when_it_is_back()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(3);
        var ticked = Field<int>(game, "Ticked");
        game.Resume(); // nothing left the screen
        game.Pause();
        game.Pause(); // once is enough
        Assert.Equal((1, 0, ticked), (Field<int>(game, "Pauses"), Field<int>(game, "Resumes"), Field<int>(game, "Ticked")));
        game.Resume();
        Assert.Equal((1, 1, ticked), (Field<int>(game, "Pauses"), Field<int>(game, "Resumes"), Field<int>(game, "Ticked")));
        Assert.True(game.Step(), game.Error);
        Assert.Equal(ticked + 1, Field<int>(game, "Ticked"));
    }

    [Fact]
    public void A_game_can_ask_to_be_closed()
    {
        using var game = Play.Game(Code, ("thing", Play.Box));
        game.Step(50);
        Assert.False(game.QuitAsked);
        game.Step(60);
        Assert.True(game.QuitAsked);
        // Here there is no window to close, and it plays on.
        Assert.True(game.Step(), game.Error);
    }

    [Fact]
    public void The_template_pauses_by_its_button_and_when_the_app_leaves_the_screen()
    {
        using var game = Play.From("templates/basic");
        game.Step(30);
        bool Paused() => (bool)game.AnyGame.GetType().GetProperty("IsPaused")!.GetValue(game.AnyGame)!;
        void Tap()
        {
            game.Finger(game.ButtonCentre("pause")!.Value);
            game.LiftFinger();
            game.Step(2);
        }

        Tap();
        Assert.True(Paused());
        var at = game.Find("player").Position;
        game.Down(Key.ArrowLeft);
        game.Step(60);
        game.Up(Key.ArrowLeft);
        Assert.InRange(Vector3.Distance(game.Find("player").Position, at), 0, 0.1f);

        Tap();
        Assert.False(Paused());
        game.Pause();
        game.Resume();
        Assert.True(Paused());
        Assert.Equal("", game.Error);
    }
}
