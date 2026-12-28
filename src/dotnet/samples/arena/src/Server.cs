/// <summary>
/// One room of the arena, on the server: a thing for each player, which walks by <see cref="Rules.Move"/>, the
/// greetings, which the server counts and puts on a leaderboard, and how often each player has joined, which it saves
/// for them. A room of quick play ("play") takes 8; a duel is two teams of one, who start on either side.
/// </summary>
[NetMode("play", Players = 8)]
[NetMode("duel", Teams = 2, TeamSize = 1)]
public sealed class ArenaRoom : NetRoom
{
    readonly Dictionary<ulong, NetEntity> things = [];
    // The tick of each player's last greeting that counted.
    readonly Dictionary<ulong, uint> lastGreeting = [];
    int joined;
    // When a player was last alone here, and whether two were here at once.
    uint aloneSince;
    bool both;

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
        // Side by side, so that nobody hides another; the two of a duel on their teams' sides.
        var at = new Vector3((joined++ % 8 - 3.5f) * 1.5f, 0.5f, 0);
        if (TeamOf(player) >= 0)
        {
            at = new Vector3(TeamOf(player) == 0 ? -4 : 4, 0.5f, 0);
            Log.Info($"arena: {player.Name} is on team {TeamOf(player)} of a {Mode}");
        }
        if (FromLobby) Log.Info($"arena: {player.Name} came by a lobby");
        var thing = Spawn("assets/player.ron", at, owner: player);
        Set(thing, new Score());
        things[player.Id] = thing;
        if (things.Count == 1) aloneSince = Ticks;
        both |= things.Count == 2;
        // Only the server writes this key; it lasts beyond the room.
        Load(player, "arena.joins", saved =>
        {
            var joins = int.TryParse(saved, out var before) ? before + 1 : 1;
            Save(player, "arena.joins", $"{joins}");
            Log.Info($"arena: {player.Name} has joined {joins} times");
        });
    }

    public override void Tick()
    {
        // A duel needs both: the other may leave it, or have left the search at the last moment and never come.
        if (Mode != "duel" || things.Count != 1) return;
        if (both) Close("your opponent left");
        else if ((Ticks - aloneSince) * Step > 15) Close("your opponent did not come");
    }

    public override void Left(NetPlayer player)
    {
        // The board keeps the most that a player greeted in one visit. Only the server can write it.
        if (things.Remove(player.Id, out var thing) && Get<Score>(thing).Greetings is > 0 and var greeted)
            SubmitScore(player, "arena.greetings", greeted);
        Log.Info($"arena: {player.Name} has left");
    }
}
