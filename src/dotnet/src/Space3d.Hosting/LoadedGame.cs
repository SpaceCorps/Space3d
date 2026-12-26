using System.Reflection;

namespace Space3d.Hosting;

/// <summary>A game that is ready to play: its classes and its files, wherever the program has them from.</summary>
public sealed class LoadedGame
{
    /// <summary>The title of the window, which the first game gives it.</summary>
    public string Title { get; init; } = "Space3d";
    /// <summary>What the game's random numbers start from.</summary>
    public uint Seed { get; init; } = 1;
    /// <summary>The assembly with the classes of the game.</summary>
    public required Assembly Code { get; init; }
    /// <summary>The files for the engine, each with its path in the game, such as <c>assets/scene.ron</c>.</summary>
    public required IReadOnlyList<(string Path, byte[] Bytes)> Files { get; init; }
    /// <summary>The address of a multiplayer game's server, if its game.json names one.</summary>
    public string? Server { get; init; }
}
