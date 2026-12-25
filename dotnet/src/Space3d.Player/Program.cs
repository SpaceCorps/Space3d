using System.Text.Json;

namespace Space3d.Player;

/// <summary>
/// <c>Space3d.Player [game folder] [--watch] [--keys steps.txt] [--seed n] [--server url] [--name name]</c>
/// <para>
/// The folder holds game.json, game.dll and assets; without one it is <c>game</c> beside the player. A multiplayer
/// game joins the server of <c>--server</c>, or else the one its code or game.json names, as <c>--name</c>. The exit
/// code is 0, 1 when the game stopped with an error, and 2 when it could not be played.
/// </para>
/// </summary>
internal static class Program
{
    // The window has to live on the first thread, on Windows in a single-threaded apartment.
    [STAThread]
    static int Main(string[] args)
    {
        Output.Set();
        try
        {
            if (Read(args) is not { } options) return 2;
            EngineLibrary.Use();
            return new Player(options, Bundle()).Run();
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"space3d player: {error}");
            return 2;
        }
    }

    static Options? Read(string[] args)
    {
        string? folder = null, keys = null, server = null, name = null;
        uint? seed = null;
        var watch = false;
        for (var at = 0; at < args.Length; at++)
        {
            var arg = args[at];
            if (arg == "--watch") watch = true;
            else if (arg == "--keys" && at + 1 < args.Length) keys = args[++at];
            else if (arg == "--server" && at + 1 < args.Length) server = args[++at];
            else if (arg == "--name" && at + 1 < args.Length) name = args[++at];
            else if (arg == "--seed" && at + 1 < args.Length && uint.TryParse(args[at + 1], out var given)) (seed, at) = (given, at + 1);
            else if (!arg.StartsWith('-') && folder == null) folder = arg;
            else
            {
                Console.Error.WriteLine("usage: Space3d.Player [game folder] [--watch] [--keys steps.txt] [--seed n] [--server url] [--name name]");
                return null;
            }
        }
        var beside = Path.Combine(AppContext.BaseDirectory, "game");
        folder ??= File.Exists(Path.Combine(AppContext.BaseDirectory, "game.json")) ? AppContext.BaseDirectory : beside;
        return new Options(Path.GetFullPath(folder), watch, keys == null ? [] : Step.Read(keys), seed)
        {
            Server = server,
            Name = name,
        };
    }

    /// <summary>The bundle this player belongs to (bundle.json beside it): it plays games compiled for it.</summary>
    static string? Bundle()
    {
        var file = Path.Combine(AppContext.BaseDirectory, "bundle.json");
        if (!File.Exists(file)) return null;
        using var about = JsonDocument.Parse(File.ReadAllBytes(file));
        return about.RootElement.GetProperty("id").GetString();
    }
}
