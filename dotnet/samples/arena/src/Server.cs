/// <summary>
/// One room of the arena, on the server: a thing for each player, which walks by <see cref="Rules.Move"/>, and the
/// greetings, which the server counts.
/// </summary>
public sealed class ArenaRoom : NetRoom
{
    readonly Dictionary<ulong, NetEntity> things = [];
    int joined;

    public ArenaRoom()
    {
        On<Greet>((player, greet) =>
        {
            if (!things.TryGetValue(player.Id, out var thing)) return;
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
    }

    public override void Left(NetPlayer player) => things.Remove(player.Id);
}
