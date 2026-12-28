/// <summary>
/// The arena as a player sees it: walk with the arrow keys or WASD, greet the others with Space, look for a duel with
/// one other player with M. It needs the game's server (`Space3d.Server` with this game); see src/dotnet/README.md.
/// With an account it counts the visits, shows how it stands on the leaderboard of greetings, and finds duels.
/// </summary>
public sealed class Arena : Game
{
    /// <summary>Where each thing was first seen, until it walked away from there.</summary>
    readonly Dictionary<Entity, Vector3> still = [];
    readonly Dictionary<Entity, int> greetings = [];
    readonly List<string> lines = [];
    /// <summary>Whether the player asked for a duel, and is not back in the arena since it ended.</summary>
    bool duel;
    /// <summary>Why the player is back in the arena, shown until <see cref="until"/>.</summary>
    string back = "";
    float until;

    int Greetings(Entity thing) => greetings.TryGetValue(thing, out var count) ? count : 0;

    public override void Setup()
    {
        Input.Stick("walk", Keys.Wasd, Keys.Arrows);
        Input.Button("greet", Key.Space);
        Input.Button("duel", Key.KeyM);
    }

    public override void Start()
    {
        Light.Ambient(new Colour(0.65f, 0.75f, 1f), 0.35f);
        Net.Input(() => new Walk { Stick = Input.Stick("walk") });
        Net.OnStatus(status =>
        {
            Log.Info($"arena: {status} {Net.Why}".TrimEnd());
            // A search that found nobody and a duel that is over leave the player nowhere: back to the arena.
            if (status == NetStatus.Offline && duel)
            {
                duel = false;
                // Kept to be shown: Connect goes on at once, and Net.Why is of the way back then.
                (back, until) = (Net.Why, Time.Now + 5);
                Net.Connect();
            }
        });
        Net.OnCame(thing =>
        {
            var mine = Net.IsMine(thing);
            thing.Paint(mine ? new Colour(1f, 0.35f, 0.02f) : new Colour(0.1f, 0.45f, 1f));
            still[thing] = thing.Position;
            Log.Info($"arena: {thing.Name} is here{(mine ? ", that is me" : "")}");
        });
        Net.OnWent(thing =>
        {
            still.Remove(thing);
            greetings.Remove(thing);
            Log.Info($"arena: {thing.Name} left");
        });
        Net.On<Greeted>(greeted =>
        {
            Log.Info($"arena: {greeted.Name} says \"{greeted.Words}\"");
            lines.Add($"{greeted.Name}: {greeted.Words}");
            if (lines.Count > 4) lines.RemoveAt(0);
            Ui.Text("greetings", string.Join('\n', lines), Corner.BottomLeft, 20);
        });
        // The address is --server, or the "server" of game.json, or else the one of a server on this computer.
        Net.Connect();
        // Kept in the player's account: a player may write "settings". The developer's ws:// way keeps nothing.
        Net.Load("settings", saved =>
        {
            var visit = int.TryParse(saved, out var before) ? before + 1 : 1;
            Log.Info($"arena: visit {visit}");
            Net.Save("settings", $"{visit}", () => Log.Info($"arena: saved visit {visit}"));
        }, why => Log.Info($"arena: visits are not counted: {why}"));
        // The room writes this board when a player leaves; every player may read it.
        Net.MyScore("arena.greetings", mine =>
        {
            if (mine is not { } row) return;
            Log.Info($"arena: my best visit: {row.Score} greetings, rank {row.Rank}");
            Net.Leaderboard("arena.greetings", top =>
                Log.Info($"arena: most greetings: {string.Join(", ", top.Select(one => $"{one.Name} {one.Score}"))}"), 5);
        }, why => Log.Info($"arena: no leaderboard: {why}"));
    }

    public override void Tick()
    {
        if (Input.Pressed("greet") && Net.Me is { } me) Net.Send(new Greet { Words = $"hello from {me.Name}" });
        // A duel is a room of its own, of the players that the server matched: this one is left for it.
        if (Input.Pressed("duel"))
        {
            duel = true;
            Net.Match("duel");
        }
        foreach (var thing in Net.Things)
        {
            if (still.TryGetValue(thing, out var from) && Vector3.Distance(from, thing.Position) > 1)
            {
                still.Remove(thing);
                Log.Info($"arena: {thing.Name} walks");
            }
            var count = Net.Get<Score>(thing)?.Greetings ?? 0;
            if (count != Greetings(thing))
            {
                greetings[thing] = count;
                Log.Info($"arena: {thing.Name} greeted {count} times");
            }
        }
        var score = string.Join("    ", Net.Things.Select(thing => $"{thing.Name} {Greetings(thing)}"));
        var waiting = Net.Status == NetStatus.Searching ? $"looking for a duel, {Net.Waited:0} s" : $"{Net.Status}  {Net.Why}";
        var now = Net.Online ? score : waiting;
        Ui.Text("score", Time.Now < until ? $"{back}\n{now}" : now, Corner.TopLeft, 24);
    }
}
