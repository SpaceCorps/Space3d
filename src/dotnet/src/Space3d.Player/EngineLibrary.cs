using System.Reflection;
using System.Runtime.InteropServices;
using Space3d.Hosting;

namespace Space3d.Player;

/// <summary>Where the desktop player finds the engine library (src/crates/space3d-dotnet-native).</summary>
internal static class EngineLibrary
{
    /// <summary>Say it for the calls of Space3d.Hosting; once, before the first of them.</summary>
    public static void Use() => NativeLibrary.SetDllImportResolver(typeof(GameHost).Assembly, Find);

    static nint Find(string name, Assembly assembly, DllImportSearchPath? _) =>
        name == GameHost.Library ? DesktopRuntime.Load(assembly) : 0;
}
