using System.Reflection;
using System.Runtime.InteropServices;

namespace Space3d.Player;

/// <summary>The engine with its window (crates/space3d-dotnet-native).</summary>
internal static unsafe partial class Native
{
    const string Library = "space3d_dotnet_native";

    static Native() => NativeLibrary.SetDllImportResolver(typeof(Native).Assembly, Find);

    /// <summary>SPACE3D_NATIVE, or beside this program, or artifacts/native above it (from a checkout).</summary>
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
        throw new DllNotFoundException($"{file} is not beside the player.");
    }

    [LibraryImport(Library)] public static partial nint s3d_window(delegate* unmanaged[Cdecl]<nint, int> start, delegate* unmanaged[Cdecl]<nint, int> tick, nint who, byte* title, uint length, NetSetup* network, byte* to, uint room, uint* why);
    [LibraryImport(Library)] public static partial uint s3d_run(nint app, delegate* unmanaged[Cdecl]<nint, nint, uint> frame, nint who, byte* to, uint room);
    [LibraryImport(Library)] public static partial byte* s3d_region(nint app);
    [LibraryImport(Library)] public static partial void s3d_file(nint app, byte* path, uint pathLength, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial void s3d_begin(nint app);
    [LibraryImport(Library)] public static partial int s3d_call(uint op, uint length);
    [LibraryImport(Library)] public static partial double* s3d_numbers(nint app);
    [LibraryImport(Library)] public static partial uint s3d_mail_ticks(nint mail);
    [LibraryImport(Library)] public static partial uint s3d_mail_problem(nint mail, byte* to, uint room);
    [LibraryImport(Library)] public static partial void s3d_mail_file(nint mail, byte* path, uint pathLength, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial void s3d_mail_begin(nint mail);
    [LibraryImport(Library)] public static partial uint s3d_mail_key(nint mail, byte* name, uint length, uint down);
    [LibraryImport(Library)] public static partial void s3d_mail_mouse(nint mail, float x, float y);
    [LibraryImport(Library)] public static partial void s3d_mail_message(nint mail, byte* words, uint length);
}

/// <summary>The network of a multiplayer game, for <c>s3d_window</c> (crates/space3d-dotnet-native).</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NetSetup
{
    /// <summary>The protocol as <see cref="NetProtocol"/> describes it.</summary>
    public byte* Protocol;
    public uint ProtocolLength;
    public delegate* unmanaged[Cdecl]<nint, byte*, uint, uint> Input;
    public delegate* unmanaged[Cdecl]<nint, uint, byte*, uint, Pose*, byte*, uint, float, byte*, uint, uint> Movement;
    /// <summary>What both functions are given.</summary>
    public nint Context;
}
