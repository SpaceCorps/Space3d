using System.Reflection;
using System.Runtime.InteropServices;

namespace Space3d.Server;

/// <summary>What a new room is made from (<c>RoomInfo</c> in src/crates/space3d-dotnet-server).</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct RoomInfo
{
    public ulong Room;
    public ulong Seed;
    public double TickHz;
    public uint MaxPlayers;
    public byte* Mode;
    public uint ModeLength;
    public uint Lobby;
}

/// <summary>A mode of the game (<c>ModeEntry</c> in src/crates/space3d-dotnet-server/src/abi.rs).</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct ModeEntry
{
    public byte* Name;
    public uint NameLength;
    public uint Teams;
    public uint TeamSize;
}

/// <summary>What the program gives the engine (<c>Callbacks</c> in src/crates/space3d-dotnet-server/src/abi.rs).</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct Callbacks
{
    public uint Size;
    public uint ProtocolLength;
    public byte* Protocol;
    public nint Context;
    public delegate* unmanaged[Cdecl]<nint, RoomInfo*, nint*, byte*, uint, uint> RoomNew;
    public delegate* unmanaged[Cdecl]<nint, void> RoomFree;
    public delegate* unmanaged[Cdecl]<nint, nint, uint, byte*, uint, uint> Start;
    public delegate* unmanaged[Cdecl]<nint, nint, ulong, byte*, uint, int, double, byte*, uint, uint> Joined;
    public delegate* unmanaged[Cdecl]<nint, nint, ulong, byte*, uint, uint> Left;
    public delegate* unmanaged[Cdecl]<nint, nint, ulong, uint, byte*, uint, byte*, uint, uint> Message;
    public delegate* unmanaged[Cdecl]<nint, nint, uint, byte*, uint, uint> Tick;
    public delegate* unmanaged[Cdecl]<nint, nint, ulong, uint, uint, byte*, uint, byte*, uint, uint> Loaded;
    public delegate* unmanaged[Cdecl]<nint, uint, byte*, uint, Pose*, byte*, uint, float, byte*, uint, uint> Movement;
    public ModeEntry* Modes;
    public uint ModeCount;
}

/// <summary>The engine's game server (src/crates/space3d-dotnet-server).</summary>
internal static unsafe partial class Native
{
    const string Library = "space3d_dotnet_server";

    /// <summary>The version of the interface this program was written for.</summary>
    public const uint Abi = 5;

    static Native() => NativeLibrary.SetDllImportResolver(typeof(Native).Assembly, Find);

    /// <summary>SPACE3D_SERVER_NATIVE, or beside this program, or artifacts/server above it (from a checkout).</summary>
    static nint Find(string name, Assembly assembly, DllImportSearchPath? _)
    {
        if (name != Library) return 0;
        if (Environment.GetEnvironmentVariable("SPACE3D_SERVER_NATIVE") is { Length: > 0 } given) return NativeLibrary.Load(given);
        var file = OperatingSystem.IsWindows() ? $"{Library}.dll" : OperatingSystem.IsMacOS() ? $"lib{Library}.dylib" : $"lib{Library}.so";
        if (File.Exists(Path.Combine(AppContext.BaseDirectory, file))) return NativeLibrary.Load(Path.Combine(AppContext.BaseDirectory, file));
        for (var folder = new DirectoryInfo(AppContext.BaseDirectory); folder != null; folder = folder.Parent)
        {
            var path = Path.Combine(folder.FullName, "artifacts", "server", file);
            if (File.Exists(path)) return NativeLibrary.Load(path);
        }
        throw new DllNotFoundException($"{file} is not beside the server.");
    }

    [LibraryImport(Library)] public static partial uint s3ds_abi();
    [LibraryImport(Library)] public static partial int s3ds_run(Callbacks* game, byte* args, uint length);
    [LibraryImport(Library)] public static partial ulong s3ds_spawn(nint ctx, byte* look, uint lookLength, Pose* pose, ulong owner, byte* name, uint nameLength);
    [LibraryImport(Library)] public static partial uint s3ds_despawn(nint ctx, ulong thing);
    [LibraryImport(Library)] public static partial uint s3ds_pose(nint ctx, ulong thing, Pose* pose);
    [LibraryImport(Library)] public static partial uint s3ds_set_pose(nint ctx, ulong thing, Pose* pose);
    [LibraryImport(Library)] public static partial uint s3ds_state(nint ctx, ulong thing, uint state, byte* to, uint length);
    [LibraryImport(Library)] public static partial uint s3ds_set_state(nint ctx, ulong thing, uint state, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial uint s3ds_remove_state(nint ctx, ulong thing, uint state);
    [LibraryImport(Library)] public static partial uint s3ds_input(nint ctx, ulong thing, byte* to, uint length);
    [LibraryImport(Library)] public static partial uint s3ds_send(nint ctx, uint message, ulong to, ulong except, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial uint s3ds_kick(nint ctx, ulong player, byte* reason, uint length);
    [LibraryImport(Library)] public static partial uint s3ds_load(nint ctx, ulong player, byte* key, uint keyLength, uint request);
    [LibraryImport(Library)] public static partial uint s3ds_save(nint ctx, ulong player, byte* key, uint keyLength, byte* value, uint valueLength);
    [LibraryImport(Library)] public static partial uint s3ds_submit_score(nint ctx, ulong player, byte* board, uint length, long score);
    [LibraryImport(Library)] public static partial uint s3ds_end_match(nint ctx, MatchPlayer* players, uint count, int winningTeam);
    [LibraryImport(Library)] public static partial uint s3ds_close(nint ctx, byte* why, uint length);
    [LibraryImport(Library)] public static partial uint s3ds_is_open(nint ctx);
    [LibraryImport(Library)] public static partial void s3ds_set_open(nint ctx, uint open);
}
