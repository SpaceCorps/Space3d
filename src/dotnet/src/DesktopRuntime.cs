using System.Reflection;
using System.Runtime.InteropServices;

namespace Space3d;

/// <summary>The native engine and its dependencies live together, away from managed Space3d.dll.</summary>
internal static class DesktopRuntime
{
    internal static nint Load(Assembly assembly)
    {
        if (Environment.GetEnvironmentVariable("SPACE3D_NATIVE") is { Length: > 0 } given)
            return Open(Path.GetFullPath(given));

        var name = OperatingSystem.IsWindows() ? "space3d.dll" : OperatingSystem.IsMacOS() ? "libspace3d.dylib" : "libspace3d.so";
        var file = Path.Combine("runtime", name);
        var local = Path.Combine(AppContext.BaseDirectory, file);
        if (File.Exists(local)) return Open(local);
        // From a source checkout, use the same staged files as the bundle.
        for (var folder = new DirectoryInfo(AppContext.BaseDirectory); folder != null; folder = folder.Parent)
        {
            var path = Path.Combine(folder.FullName, "artifacts", "native", file);
            if (File.Exists(path)) return Open(path);
        }
        throw new DllNotFoundException($"{file} is missing. Unpack the runtime folder or run tools/build-engine.sh native.");

        // Resolve Rust's std DLL beside the engine without changing the process-wide DLL search path.
        nint Open(string path) => OperatingSystem.IsWindows()
            ? NativeLibrary.Load(path, assembly, DllImportSearchPath.UseDllDirectoryForDependencies | DllImportSearchPath.System32)
            : NativeLibrary.Load(path);
    }
}
