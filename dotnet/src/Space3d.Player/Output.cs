using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Space3d.Player;

/// <summary>
/// Where the program's lines go. On Windows it opens no console of its own: into the terminal that started it,
/// or (opened by a double click) into a log file beside it. The engine's lines go the same way.
/// </summary>
internal static partial class Output
{
    const int Out = -11, Err = -12, Parent = -1;

    static FileStream? log;

    public static void Set()
    {
        if (!OperatingSystem.IsWindows() || Usable(GetStdHandle(Err))) return;
        if (AttachConsole(Parent)) return;
        var name = Path.ChangeExtension(Path.GetFileName(Environment.ProcessPath ?? "player"), ".log");
        foreach (var folder in new[] { AppContext.BaseDirectory, Path.GetTempPath() })
        {
            try
            {
                log = new FileStream(Path.Combine(folder, name), FileMode.Create, FileAccess.Write, FileShare.Read, 1);
                break;
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        }
        if (log == null) return;
        if (!Usable(GetStdHandle(Out))) SetStdHandle(Out, log.SafeFileHandle);
        SetStdHandle(Err, log.SafeFileHandle);
    }

    /// <summary>
    /// A file, a pipe or a device that can be written to. A terminal that starts a windowed program leaves it a
    /// handle that leads nowhere: not null, but of no type, until the program attaches to the terminal.
    /// </summary>
    static bool Usable(nint handle) => handle != 0 && handle != -1 && GetFileType(handle) != 0;

    [LibraryImport("kernel32")] private static partial uint GetFileType(nint handle);
    [LibraryImport("kernel32")] private static partial nint GetStdHandle(int which);
    [LibraryImport("kernel32")][return: MarshalAs(UnmanagedType.Bool)] private static partial bool SetStdHandle(int which, SafeFileHandle handle);
    [LibraryImport("kernel32")][return: MarshalAs(UnmanagedType.Bool)] private static partial bool AttachConsole(int process);
}
