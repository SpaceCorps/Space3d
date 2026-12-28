using System.Globalization;
using System.Numerics;

namespace Space3d.Player;

/// <summary>
/// Keys and the mouse at ticks, for a check without a person: lines like <c>60 ArrowRight down</c>,
/// <c>90 MouseLeft up</c> and <c>120 mouse 640 200</c>, as in the tests (<c>Space3d.Testing.Script</c>).
/// </summary>
internal sealed record Step(int Tick, Key? Key, bool Down, Vector2? Mouse)
{
    public static List<Step> Read(string path)
    {
        List<Step> steps = [];
        foreach (var line in File.ReadAllLines(path))
        {
            var words = line.Split('#')[0].Split(' ', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            if (words.Length == 0) continue;
            steps.Add(words switch
            {
                [var tick, "mouse", var x, var y] => new(Number(tick), null, false, new(Number(x), Number(y))),
                [var tick, var key, "down" or "up"] when Enum.TryParse<Key>(key, out var one) => new(Number(tick), one, words[2] == "down", null),
                _ => throw new FormatException($"{path}: this is no step: {line.Trim()}"),
            });
        }
        return [.. steps.OrderBy(step => step.Tick)];
    }

    static int Number(string word) => int.Parse(word, CultureInfo.InvariantCulture);
}
