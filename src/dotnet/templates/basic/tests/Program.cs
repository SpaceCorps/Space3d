// dotnet run --project tests: plays the game without a window. The same keys at the same ticks give
// the same world every time.

/// Press the arrow keys towards a place, as a player does.
static void Steer(TestGame game, Vector3 to)
{
    var player = game.Find("player");
    var way = to - player.Position - player.Velocity * 0.15f; // the ball rolls on for a moment
    foreach (var (key, down) in new[]
        { (Key.ArrowRight, way.X > 0.2f), (Key.ArrowLeft, way.X < -0.2f), (Key.ArrowDown, way.Z > 0.2f), (Key.ArrowUp, way.Z < -0.2f) })
        if (down) game.Down(key);
        else game.Up(key);
}

var failed = 0;
void Test(string name, Func<TestGame, bool> passes)
{
    using var game = new TestGame(typeof(GemHunt).Assembly, ".");
    var good = game.Step(30) && passes(game) && game.Error == "";
    Console.WriteLine($"{(good ? "ok    " : "FAILED")} {name} {game.Error}");
    if (!good) failed++;
}

Test("An arrow key moves the player", game =>
{
    var before = game.Find("player").Position;
    game.Down(Key.ArrowLeft);
    game.Step(60);
    return game.Find("player").Position.X < before.X - 3;
});

Test("A finger moves the player", game =>
{
    var before = game.Find("player").Position;
    game.Finger(new(500, 500));
    game.Step();
    game.Finger(new(700, 500)); // to the right
    game.Step(60);
    return game.Find("player").Position.X > before.X + 3;
});

Test("A finger on the pause button stops the ball", game =>
{
    game.Finger(game.ButtonCentre("pause")!.Value);
    game.LiftFinger();
    game.Step(2);
    var before = game.Find("player").Position;
    game.Down(Key.ArrowLeft);
    game.Step(60);
    return game.Game<GemHunt>().IsPaused && Vector3.Distance(game.Find("player").Position, before) < 0.1f;
});

Test("The gate stays shut while gems are missing", game =>
{
    for (var tick = 0; tick < 600; tick++)
    {
        Steer(game, new(tick < 200 ? 8 : 0, 0, -8)); // around the crates, and no gem on the way
        game.Step();
    }
    return !game.Game<GemHunt>().GateIsOpen && game.Game<GemHunt>().Wins == 0 && game.Find("player").Position.Z < -7;
});

Test("Who takes every gem and goes to the gate wins, and can play again", game =>
{
    var hunt = game.Game<GemHunt>();
    for (var tick = 0; tick < 60 * 60 && hunt.Wins == 0; tick++)
    {
        var player = game.Find("player").Position;
        var gem = game.AllThings.Where(thing => thing.Name == "gem").MinBy(thing => Vector3.Distance(thing.Position, player));
        var gate = new Vector3(0, 0, MathF.Abs(player.X) < 0.5f ? -8.4f : -6.5f); // first in front of it, not against a pillar
        Steer(game, gem?.Position ?? gate);
        if (!game.Step()) return false;
    }
    if (hunt.Wins != 1) return false;
    game.Step(200);
    return hunt.Found == 0 && game.AllThings.Count(thing => thing.Name == "gem") == 6;
});

return failed;
