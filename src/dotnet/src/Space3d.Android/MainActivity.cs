using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using Android.App;
using Android.Content.Res;
using Android.OS;
using Space3d.Hosting;
// The game's API has a Log too.
using AndroidLog = Android.Util.Log;

namespace Space3dApp;

/// <summary>
/// The app's one activity. Android owns it; the engine's library, which NativeActivity loads and starts a thread in,
/// owns the window, the input and the loop; C# owns the rules and is called on that thread.
/// AndroidManifest.xml says how Android starts it, and names that library for NativeActivity.
/// </summary>
[Activity(Name = "org.spacecorps.space3d.MainActivity")]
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
        try
        {
            host.Use(new LoadedGame { Title = "Gem Hunt", Code = typeof(GemHunt).Assembly, Files = Files(app.Assets!) });
        }
        catch (Exception failed)
        {
            // Said over the picture, as the desktop player does: a window that just closes tells nothing.
            AndroidLog.Error(Tag, failed.ToString());
            host.Refuse($"The game cannot be loaded: {failed.Message}");
        }
        AndroidLog.Info(Tag, $"the game is over: {host.Run()}");
    }

    /// <summary>The game's files, which the build packed into one zip of its assets folder.</summary>
    static List<(string Path, byte[] Bytes)> Files(AssetManager assets)
    {
        using var packed = new MemoryStream();
        using (var from = assets.Open("space3d-game.zip")) from.CopyTo(packed);
        using var zip = new ZipArchive(packed);
        List<(string, byte[])> files = [];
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
