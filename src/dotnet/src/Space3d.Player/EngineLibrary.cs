using System.Reflection;
using System.Runtime.InteropServices;
using Space3d.Hosting;

namespace Space3d.Player;

/// <summary>Where the desktop player finds the engine library (src/crates/space3d-dotnet-native).</summary>
internal static class EngineLibrary
{
    /// <summary>Say it for the calls of Space3d.Hosting; once, before the first of them.</summary>
    public static void Use() => NativeLibrary.SetDllImportResolver(typeof(GameHost).Assembly, Find);

    /// <summary>SPACE3D_NATIVE, or beside this program, or artifacts/native above it (from a checkout).</summary>
    static nint Find(string name, Assembly assembly, DllImportSearchPath? _)
    {
        if (name != GameHost.Library) return 0;
        if (Environment.GetEnvironmentVariable("SPACE3D_NATIVE") is { Length: > 0 } given) return NativeLibrary.Load(given);
        var file = OperatingSystem.IsWindows() ? $"{name}.dll" : OperatingSystem.IsMacOS() ? $"lib{name}.dylib" : $"lib{name}.so";
        if (File.Exists(Path.Combine(AppContext.BaseDirectory, file))) return NativeLibrary.Load(Path.Combine(AppContext.BaseDirectory, file));
        for (var folder = new DirectoryInfo(AppContext.BaseDirectory); folder != null; folder = folder.Parent)
        {
            var path = Path.Combine(folder.FullName, "artifacts", "native", file);
            if (File.Exists(path)) return NativeLibrary.Load(path);
        }
        throw new DllNotFoundException($"{file} is not beside the player.");
    }
}
