using System.Reflection;
using System.Runtime.InteropServices;

namespace Space3d.Testing;

internal static unsafe partial class Native
{
    const string Library = "space3d_dotnet_native";

    static Native() => NativeLibrary.SetDllImportResolver(typeof(Native).Assembly, Find);

    /// <summary>SPACE3D_NATIVE, or next to this program, or artifacts/native above it.</summary>
    static nint Find(string name, Assembly assembly, DllImportSearchPath? _)
    {
        if (name != Library) return 0;
        if (Environment.GetEnvironmentVariable("SPACE3D_NATIVE") is { Length: > 0 } given) return NativeLibrary.Load(given);
        var file = OperatingSystem.IsWindows() ? $"{Library}.dll" : OperatingSystem.IsMacOS() ? $"lib{Library}.dylib" : $"lib{Library}.so";
        if (File.Exists(Path.Combine(AppContext.BaseDirectory, file))) return NativeLibrary.Load(Path.Combine(AppContext.BaseDirectory, file));
        for (var folder = new DirectoryInfo(AppContext.BaseDirectory); folder != null; folder = folder.Parent)
        {
            var path = Path.Combine(folder.FullName, "artifacts", "native", file);
            if (File.Exists(path)) return NativeLibrary.Load(path);
        }
        throw new DllNotFoundException($"{file} is not there. It comes with the bundle, or from tools/build-engine.sh native.");
    }

    [LibraryImport(Library)] public static partial nint s3d_new(delegate* unmanaged[Cdecl]<nint, int> start, delegate* unmanaged[Cdecl]<nint, int> tick, nint who);
    [LibraryImport(Library)] public static partial void s3d_free(nint app);
    [LibraryImport(Library)] public static partial byte* s3d_region(nint app);
    [LibraryImport(Library)] public static partial void s3d_file(nint app, byte* path, uint pathLength, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial void s3d_begin(nint app);
    [LibraryImport(Library)] public static partial uint s3d_step(nint app, uint ticks);
    [LibraryImport(Library)] public static partial uint s3d_key(nint app, byte* name, uint length, uint down);
    [LibraryImport(Library)] public static partial void s3d_finger(nint app, uint finger, uint what, float x, float y);
    [LibraryImport(Library)] public static partial void s3d_touch_mouse(nint app, uint on);
    [LibraryImport(Library)] public static partial void s3d_mouse(nint app, float x, float y);
    [LibraryImport(Library)] public static partial void s3d_background(nint app, uint away);
    [LibraryImport(Library)] public static partial uint s3d_button(nint app, uint action, float* to);
    [LibraryImport(Library)] public static partial int s3d_call(uint op, uint length);
    [LibraryImport(Library)] public static partial double* s3d_numbers(nint app);
    [LibraryImport(Library)] public static partial uint s3d_problem(nint app, byte* to, uint room);
    [LibraryImport(Library)] public static partial ulong s3d_fingerprint(nint app);
}
