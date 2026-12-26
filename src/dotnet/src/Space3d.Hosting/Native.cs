using System.Runtime.InteropServices;

namespace Space3d.Hosting;

/// <summary>
/// The engine with its window (src/crates/space3d-dotnet-native). Where the library is, is the program's business: a
/// desktop one says it with <see cref="NativeLibrary.SetDllImportResolver"/>, Android finds it in the app, and on
/// iOS it is part of the app's program.
/// </summary>
internal static unsafe partial class Native
{
#if IOS
    public const string Library = "__Internal";
#else
    public const string Library = "space3d_dotnet_native";
#endif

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

/// <summary>The network of a multiplayer game, for <c>s3d_window</c> (src/crates/space3d-dotnet-native).</summary>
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
