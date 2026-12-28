// A game in C# as an iOS app: ios.props compiles this into the app, beside the game's code. Names are written so that a
// class of the game with the same name, such as Foundation or Path, cannot take their place: .NET's and Space3d's with
// global::, Apple's with space3d_ios::, an alias that ios.props gives Microsoft.iOS.
extern alias space3d_ios;

namespace Space3dApp;

/// <summary>
/// The app. .NET calls <see cref="Main"/> on the main thread, where it does what the desktop player does, and without
/// UIApplication.Main: the engine's loop, winit's, starts UIKit itself (UIApplicationMain) and never gives the thread
/// back. From then on the engine calls the game, on this thread. The game's Info.plist names the engine's scene
/// delegate, which iOS asks for.
/// </summary>
static class Program
{
    static int Main()
    {
        var app = space3d_ios::Foundation.NSBundle.MainBundle;
        // C# says in the app's output that it ticks: once; about once a second when the app is started with
        // SPACE3D_TICKS=1 (for a Simulator, from Terminal: SIMCTL_CHILD_SPACE3D_TICKS=1).
        var often = global::System.Environment.GetEnvironmentVariable("SPACE3D_TICKS") == "1";
        global::Space3d.Hosting.GameHost? host = null;
        var said = 0u;
        host = new global::Space3d.Hosting.GameHost
        {
            // Of this app and kept between its starts: the accounts of multiplayer games.
            DataFolder = global::System.Environment.GetFolderPath(
                global::System.Environment.SpecialFolder.LocalApplicationData,
                global::System.Environment.SpecialFolderOption.Create),
            EachFrame = () =>
            {
                var ticks = host!.Ticks;
                if (ticks == 0 || (said > 0 && (!often || ticks < said + 60))) return;
                host.Say($"C# tick {said = ticks}");
            },
        };
        try
        {
            host.Use(new global::Space3d.Hosting.LoadedGame
            {
                Title = app.ObjectForInfoDictionary("CFBundleDisplayName")?.ToString() ?? "Space3d",
                Code = typeof(Program).Assembly, // the game's classes are in the app, beside this one
                Files = Files(app.BundlePath),
            });
        }
        catch (global::System.Exception failed)
        {
            // Said over the picture, as the desktop player does: a window that just closes tells nothing.
            host.Say(failed.ToString());
            host.Refuse($"The game cannot be loaded: {failed.Message}");
        }
        // It returns only when there is no window to be had: UIKit's loop never does.
        return host.Run();
    }

    /// <summary>The game's files, which the build put into the app's folder, under assets.</summary>
    static global::System.Collections.Generic.List<(string Path, byte[] Bytes)> Files(string app)
    {
        global::System.Collections.Generic.List<(string, byte[])> files = [];
        var assets = global::System.IO.Path.Combine(app, "assets");
        foreach (var file in global::System.IO.Directory.EnumerateFiles(assets, "*", global::System.IO.SearchOption.AllDirectories))
            files.Add((global::System.IO.Path.GetRelativePath(app, file), global::System.IO.File.ReadAllBytes(file)));
        return files;
    }
}
