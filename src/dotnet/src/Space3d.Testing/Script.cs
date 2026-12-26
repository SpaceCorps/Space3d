namespace Space3d.Testing;

/// <summary>Keys at ticks, from lines like <c>60 ArrowRight down</c>.</summary>
public sealed class Script(IReadOnlyList<(int Tick, Key Key, bool Down)> steps)
{
    public static Script Read(string text) => new([.. text.Split('\n')
        .Select(line => line.Split('#')[0].Split(' ', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        .Where(words => words.Length == 3)
        .Select(words => (int.Parse(words[0]), Enum.Parse<Key>(words[1]), words[2] == "down"))]);

    /// <summary>Play it, and give the fingerprint after every tick.</summary>
    public ulong[] Play(TestGame game, int ticks)
    {
        var prints = new ulong[ticks];
        var next = 0;
        for (var tick = 0; tick < ticks; tick++)
        {
            for (; next < steps.Count && steps[next].Tick <= tick; next++)
                if (steps[next].Down) game.Down(steps[next].Key);
                else game.Up(steps[next].Key);
            if (!game.Step()) throw new InvalidOperationException($"The game stopped at tick {tick}: {game.Error}");
            prints[tick] = game.Fingerprint();
        }
        return prints;
    }
}
