using System.Reflection;
using System.Runtime.Loader;
using System.Text.Json;

namespace Space3d.Player;

/// <summary>
/// A game as `dotnet build` makes it (tools/bundle/game.props): game.json, the dll and the assets. The dll is
/// loaded into a context of its own, so that a newer one can take its place.
/// </summary>
internal sealed class GameFolder
{
    public required string Title { get; init; }
    public required uint Seed { get; init; }
    public required Assembly Code { get; init; }
    public required AssemblyLoadContext Context { get; init; }
    public required List<(string Path, byte[] Bytes)> Files { get; init; }
    /// <summary>The address of a multiplayer game's server, if game.json names one.</summary>
    public string? Server { get; init; }

    /// <summary>Read the game in <paramref name="folder"/>. <paramref name="bundle"/> is the player's, if it has one.</summary>
    public static GameFolder Load(string folder, string? bundle)
    {
        var manifest = Path.Combine(folder, "game.json");
        if (!File.Exists(manifest)) throw new FileNotFoundException($"There is no game.json in {folder}: build the game first.");
        using var about = JsonDocument.Parse(File.ReadAllBytes(manifest));
        var root = about.RootElement;
        if (bundle != null && Text(root, "bundle") is { } theirs && theirs != bundle)
            throw new InvalidOperationException(
                $"This game was compiled for another bundle of the engine ({theirs}) than this player has ({bundle}). Compile it again.");
        var dll = Text(root, "dll") ?? throw new InvalidOperationException($"{manifest} names no dll.");
        var lines = Text(root, "lines");
        List<(string, byte[])> files = [];
        foreach (var file in root.GetProperty("files").EnumerateObject())
            if (file.Name != dll && file.Name != lines)
                files.Add((file.Name, File.ReadAllBytes(Inside(folder, file.Name))));
        var context = new AssemblyLoadContext("game", isCollectible: true);
        // From memory: the file stays free for the next build.
        using var code = new MemoryStream(File.ReadAllBytes(Inside(folder, dll)));
        return new GameFolder
        {
            Title = Text(root, "title") ?? "Space3d",
            Seed = root.TryGetProperty("seed", out var seed) ? seed.GetUInt32() : 1,
            Code = context.LoadFromStream(code),
            Context = context,
            Files = files,
            Server = Text(root, "server"),
        };
    }

    /// <summary>What the game is made of now: another text after each change of a file that game.json names.</summary>
    public static string Stamp(string folder)
    {
        var manifest = Path.Combine(folder, "game.json");
        if (!File.Exists(manifest)) return "";
        try
        {
            using var about = JsonDocument.Parse(File.ReadAllBytes(manifest));
            var names = about.RootElement.GetProperty("files").EnumerateObject().Select(file => file.Name).Prepend("game.json");
            return string.Join('\n', names.Select(name => new FileInfo(Inside(folder, name)))
                .Select(file => file.Exists ? $"{file.Name} {file.Length} {file.LastWriteTimeUtc.Ticks}" : $"{file.Name} gone"));
        }
        // Half written, or broken: a text of its own. If it stays, Load says what is wrong with it, once.
        catch (Exception error)
        {
            return $"unreadable: {error.Message}";
        }
    }

    static string? Text(JsonElement root, string name) => root.TryGetProperty(name, out var value) ? value.GetString() : null;

    /// <summary>The path of a file of the game, which stays in its folder.</summary>
    static string Inside(string folder, string name)
    {
        var path = Path.GetFullPath(Path.Combine(folder, name));
        return path.StartsWith(Path.GetFullPath(folder + Path.DirectorySeparatorChar), StringComparison.Ordinal)
            ? path
            : throw new InvalidOperationException($"{name} is not in the folder of the game.");
    }
}
