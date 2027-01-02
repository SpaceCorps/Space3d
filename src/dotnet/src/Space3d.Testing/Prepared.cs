using System.Security.Cryptography;
using System.Text;

namespace Space3d.Testing;

/// <summary>
/// A fixture that is built once per process, on first use, for a <c>static</c> field. Tests read
/// <see cref="Value"/> or take a copy of their own with <see cref="Fresh"/>. <c>space3d test guide</c> explains the
/// pattern and the usual mistakes.
/// </summary>
/// <param name="build">The slow step. Tests that arrive while it runs wait for it.</param>
/// <param name="copy">Makes a copy that a test may change. Only <see cref="Fresh"/> needs it.</param>
public sealed class Prepared<T>(Func<T> build, Func<T, T>? copy = null)
{
    readonly Lazy<T> value = new(build);

    /// <summary>The shared fixture. Do not change it.</summary>
    public T Value => value.Value;

    /// <summary>A copy for one test to change as it likes.</summary>
    public T Fresh() => copy is null
        ? throw new InvalidOperationException($"Prepared<{typeof(T).Name}> was made without a copy function.")
        : copy(Value);
}

/// <summary>
/// The bytes of a fixture, kept on disk, for runners that start one process per test and across runs. One process
/// builds under a file lock, the others load. Writing and reading the bytes is the caller's job.
/// </summary>
/// <remarks>
/// The key holds the name, size and time of every dll and native library beside the program, so changed code builds
/// again. Other files and environment variables that the builder reads count only when they are named.
/// </remarks>
public static class Snapshot
{
    /// <summary>The environment variable that names the folder of the snapshots.</summary>
    public const string DirectoryVariable = "SPACE3D_PREPARED_DIR";

    /// <summary>The kept bytes, or else what <paramref name="build"/> returns, which is then kept.</summary>
    /// <param name="name">A file name for the fixture, without dots.</param>
    /// <param name="build">The slow step.</param>
    /// <param name="inputs">Things the result depends on, such as a seed.</param>
    /// <param name="paths">Files and folders the builder reads.</param>
    /// <param name="directory">
    /// Where to keep it. By default <see cref="DirectoryVariable"/>, else <c>space3d-prepared</c> beside the program.
    /// </param>
    /// <exception cref="FileNotFoundException">A path of <paramref name="paths"/> is not there.</exception>
    public static byte[] GetOrBuild(string name, Func<byte[]> build, IEnumerable<string>? inputs = null,
        IEnumerable<string>? paths = null, string? directory = null)
    {
        if (name.IndexOfAny([.. Path.GetInvalidFileNameChars(), '.', '*', '?']) >= 0)
            throw new ArgumentException($"{name} is no file name without dots.", nameof(name));
        var key = Key(build, inputs ?? [], paths ?? []);
        directory ??= Environment.GetEnvironmentVariable(DirectoryVariable)
            ?? Path.Combine(AppContext.BaseDirectory, "space3d-prepared");
        var file = Path.Combine(directory, $"{name}.{key}.bin");
        if (File.Exists(file)) return File.ReadAllBytes(file);

        Directory.CreateDirectory(directory);
        using var held = Lock(Path.Combine(directory, $"{name}.lock"));
        if (File.Exists(file)) return File.ReadAllBytes(file);
        var bytes = build();
        // Moved into place, so nobody reads half a file.
        var part = Path.Combine(directory, $"{name}.part");
        File.WriteAllBytes(part, bytes);
        File.Move(part, file, overwrite: true);
        foreach (var old in Directory.GetFiles(directory, $"{name}.*.bin"))
            if (Path.GetFileName(old) != Path.GetFileName(file))
                File.Delete(old);
        return bytes;
    }

    /// <summary>The lock file, open for this process alone. The system frees it if the process dies.</summary>
    static FileStream Lock(string path)
    {
        while (true)
        {
            try
            {
                return new FileStream(path, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
            }
            catch (IOException) when (File.Exists(path))
            {
                Thread.Sleep(5);
            }
        }
    }

    static string Key(Delegate build, IEnumerable<string> inputs, IEnumerable<string> paths)
    {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        void Add(ReadOnlySpan<byte> bytes)
        {
            hash.AppendData(BitConverter.GetBytes(bytes.Length));
            hash.AppendData(bytes);
        }
        void Text(string text) => Add(Encoding.UTF8.GetBytes(text));
        // By size and time: reading every library would cost more than many fixtures.
        void Program(string path)
        {
            var file = new FileInfo(path);
            if (!file.Exists) return;
            Text(file.FullName);
            Text($"{file.Length} {file.LastWriteTimeUtc.Ticks}");
        }

        string[] libraries = [".dll", ".so", ".dylib", ".exe"];
        foreach (var path in Directory.EnumerateFiles(AppContext.BaseDirectory, "*", SearchOption.AllDirectories)
                     .Where(path => libraries.Contains(Path.GetExtension(path))).Order(StringComparer.Ordinal))
            Program(path);
        // Code that is not beside the program.
        Program(build.Method.Module.FullyQualifiedName);
        if (Environment.GetEnvironmentVariable("SPACE3D_NATIVE") is { Length: > 0 } native) Program(native);

        foreach (var input in inputs) Text(input);
        foreach (var path in paths)
        {
            var folder = Directory.Exists(path);
            var files = folder ? Directory.GetFiles(path, "*", SearchOption.AllDirectories) : [path];
            Array.Sort(files, StringComparer.Ordinal);
            Text($"{files.Length}");
            foreach (var file in files)
            {
                Text(folder ? Path.GetRelativePath(path, file).Replace('\\', '/') : "");
                Add(File.ReadAllBytes(file));
            }
        }
        return Convert.ToHexStringLower(hash.GetHashAndReset())[..16];
    }
}
