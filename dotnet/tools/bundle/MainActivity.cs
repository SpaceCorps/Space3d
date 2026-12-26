// A game in C# as an Android app: android.props compiles this into the app, beside the game's code. Android, .NET and
// Space3d names are written with global::, so that a class of the game with such a name, such as Activity or Log,
// cannot take their place.
namespace Space3dApp;

/// <summary>
/// The app's one activity. Android owns it; the engine's library, which NativeActivity loads and starts a thread in,
/// owns the window, the input and the loop; C# owns the rules and is called on that thread.
/// The game's AndroidManifest.xml says how Android starts it, and names that library for NativeActivity.
/// </summary>
[global::Android.App.Activity(Name = "org.spacecorps.space3d.MainActivity")]
public sealed unsafe partial class MainActivity : global::Android.App.NativeActivity
{
    const string Tag = "space3d";

    protected override void OnCreate(global::Android.OS.Bundle? saved)
    {
        // Java loads it through the app's class loader, as NativeActivity does, so both get one copy of it: what C#
        // tells it here is there when the engine's thread starts, which base.OnCreate does.
        global::Java.Lang.JavaSystem.LoadLibrary(global::Space3d.Hosting.GameHost.Library);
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
            global::Android.Util.Log.Error(Tag, failed.ToString());
        }
    }

    static void Play()
    {
        var app = global::Android.App.Application.Context;
        // C# says in `adb logcat -s space3d` that it ticks: once; about once a second after
        // `adb shell setprop log.tag.space3d VERBOSE`.
        var often = global::Android.Util.Log.IsLoggable(Tag, global::Android.Util.LogPriority.Verbose);
        global::Space3d.Hosting.GameHost? host = null;
        var said = 0u;
        host = new global::Space3d.Hosting.GameHost
        {
            DataFolder = app.FilesDir!.AbsolutePath,
            Tell = line => global::Android.Util.Log.Info(Tag, line),
            EachFrame = () =>
            {
                var ticks = host!.Ticks;
                if (ticks == 0 || (said > 0 && (!often || ticks < said + 60))) return;
                global::Android.Util.Log.Info(Tag, $"C# tick {said = ticks}");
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
            global::Android.Util.Log.Error(Tag, failed.ToString());
            host.Refuse($"The game cannot be loaded: {failed.Message}");
        }
        global::Android.Util.Log.Info(Tag, $"the game is over: {host.Run()}");
    }

    /// <summary>The game's files, which the build packed into one zip of its assets folder.</summary>
    static global::System.Collections.Generic.List<(string Path, byte[] Bytes)> Files(global::Android.Content.Res.AssetManager assets)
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
