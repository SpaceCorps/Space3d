// A game in C# as an Android app: android.props compiles this into the app, beside the game's code. Names are written
// so that a class of the game with the same name, such as Activity, Log or Android, cannot take their place: .NET's
// and Space3d's with global::, Android's and Java's with space3d_android::, an alias that android.props gives
// Mono.Android (global::Android would find a game's class named Android first).
extern alias space3d_android;

namespace Space3dApp;

/// <summary>
/// The app's one activity. Android owns it; the engine's library, which NativeActivity loads and starts a thread in,
/// owns the window, the input and the loop; C# owns the rules and is called on that thread.
/// The game's AndroidManifest.xml says how Android starts it, and names that library for NativeActivity.
/// </summary>
[space3d_android::Android.App.Activity(Name = "org.spacecorps.space3d.MainActivity")]
public sealed unsafe partial class MainActivity : space3d_android::Android.App.NativeActivity
{
    const string Tag = "space3d";

    protected override void OnCreate(space3d_android::Android.OS.Bundle? saved)
    {
        // Java loads it through the app's class loader, as NativeActivity does, so both get one copy of it: what C#
        // tells it here is there when the engine's thread starts, which base.OnCreate does.
        space3d_android::Java.Lang.JavaSystem.LoadLibrary(global::Space3d.Hosting.GameHost.Library);
        s3d_android_open(&Open);
        base.OnCreate(saved);
    }

    [global::System.Runtime.InteropServices.LibraryImport(global::Space3d.Hosting.GameHost.Library)]
    private static partial void s3d_android_open(delegate* unmanaged[Cdecl]<void> open);

    /// <summary>On the engine's thread. It returns when the game is over, and then the process ends.</summary>
    [global::System.Runtime.InteropServices.UnmanagedCallersOnly(
        CallConvs = [typeof(global::System.Runtime.CompilerServices.CallConvCdecl)])]
    static void Open()
    {
        try
        {
            Play();
        }
        catch (global::System.Exception failed)
        {
            space3d_android::Android.Util.Log.Error(Tag, failed.ToString());
        }
    }

    static void Play()
    {
        var app = space3d_android::Android.App.Application.Context;
        // C# says in `adb logcat -s space3d` that it ticks, and where it has the mouse: once; about once a second
        // after `adb shell setprop log.tag.space3d VERBOSE`.
        var often = space3d_android::Android.Util.Log.IsLoggable(Tag, space3d_android::Android.Util.LogPriority.Verbose);
        global::Space3d.Hosting.GameHost? host = null;
        var said = 0u;
        host = new global::Space3d.Hosting.GameHost
        {
            DataFolder = app.FilesDir!.AbsolutePath,
            Tell = line => space3d_android::Android.Util.Log.Info(Tag, line),
            EachFrame = () =>
            {
                var ticks = host!.Ticks;
                if (ticks == 0 || (said > 0 && (!often || ticks < said + 60))) return;
                var mouse = global::Space3d.Input.Mouse;
                space3d_android::Android.Util.Log.Info(Tag, $"C# tick {said = ticks}, mouse {mouse.X:0} {mouse.Y:0}");
            },
        };
        try
        {
            host.Use(new global::Space3d.Hosting.LoadedGame
            {
                Title = app.ApplicationInfo?.LoadLabel(app.PackageManager!)?.ToString() ?? "Space3d",
                Code = typeof(MainActivity).Assembly, // the game's classes are in the app, beside this one
                Files = Files(app.Assets!),
            });
        }
        catch (global::System.Exception failed)
        {
            // Said over the picture, as the desktop player does: a window that just closes tells nothing.
            space3d_android::Android.Util.Log.Error(Tag, failed.ToString());
            host.Refuse($"The game cannot be loaded: {failed.Message}");
        }
        space3d_android::Android.Util.Log.Info(Tag, $"the game is over: {host.Run()}");
    }

    /// <summary>The game's files, which the build packed into one zip of its assets folder.</summary>
    static global::System.Collections.Generic.List<(string Path, byte[] Bytes)> Files(space3d_android::Android.Content.Res.AssetManager assets)
    {
        using var packed = new global::System.IO.MemoryStream();
        using (var from = assets.Open("space3d-game.zip")) from.CopyTo(packed);
        using var zip = new global::System.IO.Compression.ZipArchive(packed);
        global::System.Collections.Generic.List<(string, byte[])> files = [];
        foreach (var entry in zip.Entries)
        {
            if (entry.FullName.EndsWith('/')) continue; // an empty folder
            var bytes = new byte[entry.Length];
            using (var one = entry.Open()) one.ReadExactly(bytes);
            files.Add(($"assets/{entry.FullName}", bytes));
        }
        return files;
    }
}
