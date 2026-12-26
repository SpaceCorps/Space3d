using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using Android.App;
using Android.Content.PM;
using Android.Content.Res;
using Android.OS;
using Space3d.Hosting;
// The game's API has a Log too.
using AndroidLog = Android.Util.Log;

[assembly: Application(AppCategory = ApplicationCategories.Game)] // or a large screen ignores landscape
[assembly: UsesPermission(Android.Manifest.Permission.Internet)] // only a debug build gets it by itself

namespace Space3dApp;

/// <summary>
/// The app's one activity. Android owns it; the engine's library, which NativeActivity loads and starts a thread in,
/// owns the window, the input and the loop; C# owns the rules and is called on that thread.
/// </summary>
[Activity(
    Name = "org.spacecorps.space3d.MainActivity",
    MainLauncher = true,
    ScreenOrientation = ScreenOrientation.Landscape,
    // A change that is not named here makes a new activity, which ends the process.
    ConfigurationChanges = ConfigChanges.Orientation | ConfigChanges.ScreenSize | ConfigChanges.SmallestScreenSize
        | ConfigChanges.ScreenLayout | ConfigChanges.KeyboardHidden | ConfigChanges.Keyboard | ConfigChanges.Navigation
        | ConfigChanges.Touchscreen | ConfigChanges.Density | ConfigChanges.UiMode | ConfigChanges.Locale
        | ConfigChanges.LayoutDirection | ConfigChanges.FontScale)]
[MetaData("android.app.lib_name", Value = GameHost.Library)]
public sealed unsafe partial class MainActivity : NativeActivity
{
    const string Tag = "space3d";

    protected override void OnCreate(Bundle? saved)
    {
        // Java loads it through the app's class loader, as NativeActivity does, so both get one copy of it: what C#
        // tells it here is there when the engine's thread starts, which base.OnCreate does.
        Java.Lang.JavaSystem.LoadLibrary(GameHost.Library);
        s3d_android_open(&Open);
        base.OnCreate(saved);
    }

    [LibraryImport(GameHost.Library)]
    private static partial void s3d_android_open(delegate* unmanaged[Cdecl]<void> open);

    /// <summary>On the engine's thread. It returns when the game is over, and then the process ends.</summary>
    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static void Open()
    {
        try
        {
            Play();
        }
        catch (Exception failed)
        {
            AndroidLog.Error(Tag, failed.ToString());
        }
    }

    static void Play()
    {
        var app = Application.Context;
        GameHost? host = null;
        var logged = 0u;
        host = new GameHost
        {
            DataFolder = app.FilesDir!.AbsolutePath,
            Tell = line => AndroidLog.Info(Tag, line),
            EachFrame = () =>
            {
                // The ticks that C# ran: the first, and then about once a second.
                var ticks = host!.Ticks;
                if (ticks > 0 && (logged == 0 || ticks >= logged + 60)) AndroidLog.Info(Tag, $"C# tick {logged = ticks}");
            },
        };
        host.Use(new LoadedGame { Title = "Gem Hunt", Code = typeof(GemHunt).Assembly, Files = Files(app.Assets!) });
        AndroidLog.Info(Tag, $"the game is over: {host.Run()}");
    }

    /// <summary>The game's files, as the build listed them.</summary>
    static List<(string Path, byte[] Bytes)> Files(AssetManager assets)
    {
        using var list = new StreamReader(assets.Open("space3d-files.txt"));
        List<(string, byte[])> files = [];
        while (list.ReadLine() is { } line)
        {
            var path = line.Replace('\\', '/');
            using var from = assets.Open($"game/{path}");
            using var bytes = new MemoryStream();
            from.CopyTo(bytes);
            files.Add((path, bytes.ToArray()));
        }
        return files;
    }
}
