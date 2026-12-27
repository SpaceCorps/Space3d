/// <summary>
/// One room of the arena, on the server: a thing for each player, which walks by <see cref="Rules.Move"/>, the
/// greetings, which the server counts and puts on a leaderboard, and how often each player has joined, which it saves
/// for them.
/// </summary>
public sealed class ArenaRoom : NetRoom
{
    readonly Dictionary<ulong, NetEntity> things = [];
    // The tick of each player's last greeting that counted.
    readonly Dictionary<ulong, uint> lastGreeting = [];
    int joined;

    public ArenaRoom()
    {
        On<Greet>((player, greet) =>
        {
            if (!things.TryGetValue(player.Id, out var thing)) return;
            // One greeting a second counts: a changed program can send them as fast as it likes.
            if (lastGreeting.TryGetValue(player.Id, out var at) && (Ticks - at) * Step < 1) return;
            lastGreeting[player.Id] = Ticks;
            var score = Get<Score>(thing);
            score.Greetings++;
            Set(thing, score);
            SendAll(new Greeted { Who = thing, Name = player.Name, Words = greet.Words });
        });
    }

    public override void Joined(NetPlayer player)
    {
        // Side by side, so that nobody hides another.
        var at = new Vector3((joined++ % 8 - 3.5f) * 1.5f, 0.5f, 0);
        var thing = Spawn("assets/player.ron", at, owner: player);
        Set(thing, new Score());
        things[player.Id] = thing;
        // Only the server writes this key; it lasts beyond the room.
        Load(player, "arena.joins", saved =>
        {
            var joins = int.TryParse(saved, out var before) ? before + 1 : 1;
            Save(player, "arena.joins", $"{joins}");
            Log.Info($"arena: {player.Name} has joined {joins} times");
        });
    }

    public override void Left(NetPlayer player)
    {
        // The board keeps the most that a player greeted in one visit. Only the server can write it.
        if (things.Remove(player.Id, out var thing) && Get<Score>(thing).Greetings is > 0 and var greeted)
            SubmitScore(player, "arena.greetings", greeted);
        Log.Info($"arena: {player.Name} has left");
    }
}
