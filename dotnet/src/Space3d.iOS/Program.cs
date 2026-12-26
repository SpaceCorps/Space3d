using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Space3d.Hosting;

namespace Space3dApp;

/// <summary>
/// The app. .NET calls <see cref="Main"/> on the main thread, where it does what the desktop player does, and without
/// UIApplication.Main: the engine's loop, winit's, starts UIKit itself (UIApplicationMain) and never gives the thread
/// back. From then on the engine calls the game, on this thread.
/// </summary>
static class Program
{
    static int Main()
    {
        var logged = 0u;
        GameHost? host = null;
        host = new GameHost
        {
            // Of this app and kept between its starts: the accounts of multiplayer games.
            DataFolder = Environment.GetFolderPath(
                Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolderOption.Create),
            EachFrame = () =>
            {
                // The ticks that C# ran: the first, and then about once a second.
                var ticks = host!.Ticks;
                if (ticks > 0 && (logged == 0 || ticks >= logged + 60)) host.Say($"C# tick {logged = ticks}");
            },
        };
        try
        {
            host.Use(new LoadedGame { Title = "Gem Hunt", Code = typeof(GemHunt).Assembly, Files = Files() });
        }
        catch (Exception failed)
        {
            // Said over the picture, as the desktop player does: a window that just closes tells nothing.
            host.Say(failed.ToString());
            host.Refuse($"The game cannot be loaded: {failed.Message}");
        }
        // It returns only when there is no window to be had: UIKit's loop never does.
        return host.Run();
    }

    /// <summary>The game's files, which the build put into the app's folder, under assets.</summary>
    static List<(string Path, byte[] Bytes)> Files()
    {
        var app = Foundation.NSBundle.MainBundle.BundlePath;
        return Directory.EnumerateFiles(Path.Combine(app, "assets"), "*", SearchOption.AllDirectories)
            .Select(file => (Path.GetRelativePath(app, file), File.ReadAllBytes(file)))
            .ToList();
    }
}
