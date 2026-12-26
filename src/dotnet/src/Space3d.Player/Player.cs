using System.Diagnostics;
using System.Text.Json;
using Space3d.Hosting;

namespace Space3d.Player;

/// <summary>What the command line asks for.</summary>
internal sealed record Options(string Folder, bool Watch, List<Step> Steps, uint? Seed)
{
    /// <summary>Of a multiplayer game: the server's address, and the player's name.</summary>
    public string? Server { get; init; }
    public string? Name { get; init; }
}

/// <summary>
/// The game of a folder in the engine's window (<see cref="GameHost"/>), with what only a desktop has: scripted keys,
/// and --watch.
/// </summary>
internal sealed class Player
{
    readonly Options options;
    readonly string? bundle;
    readonly GameHost host;
    GameFolder? game;
    int step;
    // --watch: what was loaded, what the folder held at the last look, and when to look again.
    string loaded = "", seen = "";
    readonly Stopwatch looked = Stopwatch.StartNew();

    public Player(Options options, string? bundle)
    {
        this.options = options;
        this.bundle = bundle;
        host = new GameHost
        {
            Server = options.Server,
            PlayerName = options.Name,
            DataFolder = DataFolder(),
            Seed = options.Seed,
            Tell = line => Console.Error.WriteLine($"space3d player: {line}"),
            EachFrame = Each,
        };
    }

    /// <summary>Open the window and play until it is closed. The exit code of the program.</summary>
    public int Run()
    {
        TryLoad();
        if (game == null && Unattended && !options.Watch) return 2;
        return host.Run();
    }

    /// <summary>
    /// Where this device keeps the accounts of multiplayer games: SPACE3D_DATA_DIR, or else Space3d in the user's
    /// local data. Empty when there is no such place: then an account lasts one run.
    /// </summary>
    static string DataFolder()
    {
        if (Environment.GetEnvironmentVariable("SPACE3D_DATA_DIR") is { Length: > 0 } given) return Path.GetFullPath(given);
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        return local.Length > 0 ? Path.Combine(local, "Space3d") : "";
    }

    /// <summary>Nobody watches: a run for a check, which ends by itself.</summary>
    static bool Unattended =>
        Environment.GetEnvironmentVariable("SPACE3D_HEADLESS") is { Length: > 0 } headless && headless != "0"
        || Environment.GetEnvironmentVariable("SPACE3D_EXIT_AFTER_FRAMES") is { Length: > 0 };

    void TryLoad()
    {
        try
        {
            loaded = seen = GameFolder.Stamp(options.Folder);
            var next = GameFolder.Load(options.Folder, bundle);
            host.Use(new LoadedGame { Title = next.Title, Seed = next.Seed, Code = next.Code, Files = next.Files, Server = next.Server });
            game?.Context.Unload();
            (game, step) = (next, 0);
        }
        catch (Exception failed)
        {
            host.Refuse(failed switch
            {
                BadImageFormatException or FileLoadException => $"The game's dll cannot be loaded: {failed.Message}",
                JsonException => $"The game's game.json cannot be read: {failed.Message}",
                _ => failed.Message,
            });
        }
    }

    /// <summary>Once a frame, before its tick.</summary>
    void Each()
    {
        var again = options.Watch && looked.ElapsedMilliseconds >= 250 && Watch();
        // A game that starts again counts its ticks from 0, but only from the next frame on.
        if (!again && game != null) Play();
    }

    /// <summary>The keys and the mouse that are due, before this tick.</summary>
    void Play()
    {
        var ticks = host.Ticks;
        for (; step < options.Steps.Count && options.Steps[step].Tick <= ticks; step++)
        {
            var next = options.Steps[step];
            if (next.Mouse is { } at) host.MoveMouse(at);
            if (next.Key is { } key) host.Press(key, next.Down);
        }
    }

    /// <summary>
    /// --watch: load the game again once its files stand still after a change. True when it was loaded.
    /// </summary>
    bool Watch()
    {
        looked.Restart();
        var now = GameFolder.Stamp(options.Folder);
        // Two equal looks: a build may still be writing.
        var ready = now != loaded && now == seen && now.Length > 0;
        seen = now;
        if (!ready) return false;
        var before = game;
        TryLoad();
        if (game == before) return false;
        host.Say("the game was built again, and starts again");
        return true;
    }
}
