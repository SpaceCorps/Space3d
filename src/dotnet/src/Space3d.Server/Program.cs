using System.Text.Json;
using Space3d.Player;

namespace Space3d.Server;

/// <summary>
/// <c>Space3d.Server [game folder] [--config file] [--role role] [--check-config] [--print-default-config]</c>, or
/// <c>Space3d.Server healthcheck [--ready] [--url url]</c>.
/// <para>
/// The folder holds game.json and the game's dll; without one it is <c>page/game</c> beside the server (the web page
/// that <c>dotnet build</c> makes, which the Docker image serves), or else <c>game</c> there. The other
/// arguments, the config file and the SPACE3D__SECTION__KEY environment are the engine's (see
/// src/crates/space3d-server/deploy/server.example.toml). The server runs until SIGTERM, Ctrl+C or an admin drain.
/// </para>
/// </summary>
internal static class Program
{
    static int Main(string[] args)
    {
        try
        {
            return Run(args);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"Space3d.Server: {error.Message}");
            return 2;
        }
    }

    static int Run(string[] args)
    {
        if (Native.s3ds_abi() != Native.Abi)
            throw new InvalidOperationException("This program and space3d_dotnet_server are not from the same build.");
        var rest = args.ToList();
        // These ask something and start nothing.
        if (rest is ["healthcheck", ..] || rest.Any(arg => arg is "--help" or "-h" or "--print-default-config"))
            return Hosting.Run(null, rest);
        var folder = TakeFolder(rest) ?? DefaultFolder();
        var game = GameFolder.Load(Path.GetFullPath(folder), Bundle());
        // The engine's server handles these and drains; .NET must not end the process under it.
        using var term = System.Runtime.InteropServices.PosixSignalRegistration.Create(
            System.Runtime.InteropServices.PosixSignal.SIGTERM, signal => signal.Cancel = true);
        using var interrupt = System.Runtime.InteropServices.PosixSignalRegistration.Create(
            System.Runtime.InteropServices.PosixSignal.SIGINT, signal => signal.Cancel = true);
        return Hosting.Run(new Hosting(NetProtocol.Of(game.Code)), rest);
    }

    /// <summary>
    /// <c>page/game</c> beside the server if it is there, or else <c>game</c>: the game of the page that the server
    /// serves, and not a copy that an earlier run left in the server's folder.
    /// </summary>
    static string DefaultFolder()
    {
        var page = Path.Combine(AppContext.BaseDirectory, "page", "game");
        return Directory.Exists(page) ? page : Path.Combine(AppContext.BaseDirectory, "game");
    }

    /// <summary>The first argument that is no flag nor a flag's value, taken out.</summary>
    static string? TakeFolder(List<string> args)
    {
        for (var at = 0; at < args.Count; at++)
        {
            if (args[at] is "--config" or "--role") at++;
            else if (!args[at].StartsWith('-'))
            {
                var folder = args[at];
                args.RemoveAt(at);
                return folder;
            }
        }
        return null;
    }

    /// <summary>The bundle this server belongs to (bundle.json beside it): it runs games compiled for it.</summary>
    static string? Bundle()
    {
        var file = Path.Combine(AppContext.BaseDirectory, "bundle.json");
        if (!File.Exists(file)) return null;
        using var about = JsonDocument.Parse(File.ReadAllBytes(file));
        return about.RootElement.GetProperty("id").GetString();
    }
}
