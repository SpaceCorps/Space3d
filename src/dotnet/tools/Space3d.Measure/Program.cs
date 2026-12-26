using System.Diagnostics;
using System.Reflection;
using System.Runtime;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using Space3d.Testing;

// Space3d.Measure <mode> <count> <game.dll> <game folder> [--ticks n] [--warmup n] [--rule file] [--scene file]
//   [--high] [--cpus hex mask]
// Steps one thing as fast as it goes and prints one line of JSON with what its ticks took, in milliseconds. One process
// for one measurement, so that no run warms the JIT of another. tools/measure/native.mjs runs them in turns.
// Modes of the C# game (samples/bench, its game.dll): behaviours, behaviours-once, entities, rows, rows-each, still,
// touch. Of Rust: rust-scene and rust-scene-each are the same scene in the engine (space3d-dotnet-scene-bench, --scene),
// rust-rule and rust-rule-each the rule without the engine (space3d-dotnet-steer-bench, --rule). "-each": the circle
// that the things steer towards is computed for every thing.
var mode = args[0];
var count = int.Parse(args[1]);
var (dll, folder) = (Path.GetFullPath(args[2]), Path.GetFullPath(args[3]));
string? Option(string name) => Array.IndexOf(args, name) is >= 0 and var at ? args[at + 1] : null;
var ticks = int.Parse(Option("--ticks") ?? "2000");
var warmup = int.Parse(Option("--warmup") ?? "1000");
var process = Process.GetCurrentProcess();
if (args.Contains("--high")) process.PriorityClass = ProcessPriorityClass.High;
if (Option("--cpus") is { } mask && (OperatingSystem.IsWindows() || OperatingSystem.IsLinux())) process.ProcessorAffinity = (nint)Convert.ToInt64(mask, 16);

using Subject subject = mode switch
{
    "rust-scene" or "rust-scene-each" => new RustScene(Option("--scene")!, folder, count, mode.EndsWith("-each")),
    "rust-rule" or "rust-rule-each" => new RustRule(Option("--rule")!, count, mode.EndsWith("-each")),
    _ => new CSharpGame(dll, folder, mode, count),
};

// The same number of ticks in every mode, so that the worlds can be compared at the end. The pauses give the JIT of a
// loaded computer time to finish: what it still compiles while the ticks are measured is counted and shown.
var scratch = new Times(Math.Max(Math.Max(warmup, ticks), 200));
subject.Step();
// Wall time depends on how busy the computer is; the processor time the program needed depends on it much less.
var (first, firstProcessor) = (Math.Round((DateTime.Now - process.StartTime).TotalMilliseconds), Math.Round(process.TotalProcessorTime.TotalMilliseconds));
Run(warmup - 1, scratch);
var busy = new Load();
for (var round = 0; round < 5; round++)
{
    Thread.Sleep(200);
    Run(200, scratch);
}
var times = new Times(ticks);
var (jitted, collections) = (JitInfo.GetCompiledMethodCount(), GC.CollectionCount(0));
Run(ticks, times);
(jitted, collections) = (JitInfo.GetCompiledMethodCount() - jitted, GC.CollectionCount(0) - collections);
var load = busy.Percent();

[MethodImpl(MethodImplOptions.AggressiveOptimization)]
void Run(int count, Times into)
{
    for (var i = 0; i < count; i++)
    {
        var from = Stopwatch.GetTimestamp();
        subject.Step();
        into.Tick[i] = Stopwatch.GetElapsedTime(from).TotalMilliseconds;
        var (pack, rules, commands, rows) = subject.Parts();
        (into.Pack[i], into.Rules[i], into.Commands[i], into.Rows[i], into.Bridge[i]) = (pack, rules, commands, rows, pack + commands + rows);
    }
}

// Equal worlds after equal ticks give equal numbers, in C# and in Rust.
var fingerprint = 0xcbf29ce484222325UL;
var places = subject.Places();
foreach (var number in places) fingerprint = (fingerprint ^ BitConverter.SingleToUInt32Bits(number)) * 0x100000001b3;

static object Spread(double[] values)
{
    var sorted = values.Order().ToArray();
    double At(double part) => Math.Round(sorted[Math.Min(sorted.Length - 1, (int)(sorted.Length * part))], 5);
    return new { median = At(0.5), p99 = At(0.99), worst = At(1) };
}

Console.WriteLine(JsonSerializer.Serialize(new
{
    mode, count, ticks,
    tick = Spread(times.Tick), pack = Spread(times.Pack), rules = Spread(times.Rules), commands = Spread(times.Commands), rows = Spread(times.Rows), bridge = Spread(times.Bridge),
    places = places.Length / 3,
    fingerprint = places.Length > 0 ? $"{fingerprint:x16}" : "",
    jitted, collections, load, first, firstProcessor,
}));

/// <summary>What the ticks took, in ms.</summary>
sealed class Times(int count)
{
    public readonly double[] Tick = new double[count], Pack = new double[count], Rules = new double[count], Commands = new double[count], Rows = new double[count], Bridge = new double[count];
}

/// <summary>What is measured.</summary>
abstract class Subject : IDisposable
{
    public abstract void Step();
    /// <summary>Of the last step, in ms: pack, rules, commands, rows. Zero where there is no such part.</summary>
    public virtual (double Pack, double Rules, double Commands, double Rows) Parts() => default;
    /// <summary>x, y and z of each thing that moves, in the order they were made.</summary>
    public virtual float[] Places() => [];
    public virtual void Dispose() { }
}

/// <summary>The bench in C#, as the compile service made it, on the engine of the native library.</summary>
sealed class CSharpGame : Subject
{
    readonly TestGame game;

    public CSharpGame(string dll, string folder, string way, int count)
    {
        var files = Directory.GetFiles(Path.Combine(folder, "assets"), "*", SearchOption.AllDirectories)
            .Select(file => (Path: Path.GetRelativePath(folder, file).Replace('\\', '/'), Bytes: File.ReadAllBytes(file))).ToList();
        var at = files.FindIndex(file => file.Path == "assets/scene.ron");
        var wanted = $"\"Count\": {count}, \"Way\": \"{way}\"";
        var scene = Encoding.UTF8.GetString(files[at].Bytes).Replace("\"Count\": 100, \"Way\": \"behaviours\"", wanted);
        if (!scene.Contains(wanted)) throw new InvalidOperationException("The scene did not change.");
        files[at] = ("assets/scene.ron", Encoding.UTF8.GetBytes(scene));
        game = new TestGame(Assembly.LoadFrom(dll), files);
    }

    public override void Step()
    {
        if (!game.Step()) throw new InvalidOperationException(game.Error);
    }

    public override (double, double, double, double) Parts()
    {
        var counts = game.Counts;
        return (counts.Pack, counts.Rules, counts.Commands, counts.Rows);
    }

    public override float[] Places()
    {
        string[] moving = ["mover", "once-mover", "entity-mover", "dot"];
        return [.. game.AllThings.Where(thing => moving.Contains(thing.Name)).SelectMany(thing => new[] { thing.Position.X, thing.Position.Y, thing.Position.Z })];
    }

    public override void Dispose() => game.Dispose();
}

/// <summary>The same scene in the engine, with the rule in Rust.</summary>
sealed unsafe class RustScene : Subject
{
    readonly nint app;
    readonly int count;
    readonly delegate* unmanaged[Cdecl]<nint, uint, void> step;
    readonly delegate* unmanaged[Cdecl]<nint, double> rule;
    readonly delegate* unmanaged[Cdecl]<nint, float*, uint, uint> places;
    readonly delegate* unmanaged[Cdecl]<nint, void> free;
    double took;

    public RustScene(string library, string folder, int count, bool each)
    {
        var lib = NativeLibrary.Load(Path.GetFullPath(library));
        var make = (delegate* unmanaged[Cdecl]<byte*, uint, byte*, uint, uint, uint, nint>)NativeLibrary.GetExport(lib, "scene_new");
        step = (delegate* unmanaged[Cdecl]<nint, uint, void>)NativeLibrary.GetExport(lib, "scene_step");
        rule = (delegate* unmanaged[Cdecl]<nint, double>)NativeLibrary.GetExport(lib, "scene_rule_ms");
        places = (delegate* unmanaged[Cdecl]<nint, float*, uint, uint>)NativeLibrary.GetExport(lib, "scene_places");
        free = (delegate* unmanaged[Cdecl]<nint, void>)NativeLibrary.GetExport(lib, "scene_free");
        this.count = count;
        byte[] level = File.ReadAllBytes(Path.Combine(folder, "assets", "scene.ron")), thing = File.ReadAllBytes(Path.Combine(folder, "assets", "mover.ron"));
        fixed (byte* a = level, b = thing) app = make(a, (uint)level.Length, b, (uint)thing.Length, (uint)count, each ? 1u : 0u);
        if (app == 0) throw new InvalidOperationException("The Rust scene did not start.");
    }

    public override void Step()
    {
        step(app, 1);
        took = rule(app);
    }

    public override (double, double, double, double) Parts() => (0, took, 0, 0);

    public override float[] Places()
    {
        var to = new float[count * 3];
        fixed (float* start = to)
            if (places(app, start, (uint)to.Length) != to.Length) throw new InvalidOperationException("Things are missing.");
        return to;
    }

    public override void Dispose() => free(app);
}

/// <summary>The rule alone, without an engine.</summary>
sealed unsafe class RustRule : Subject
{
    readonly delegate* unmanaged[Cdecl]<float, float, float> tick;
    const float StepSeconds = 1f / 60f;
    int ticks;
    double took;
    float sum;

    public RustRule(string library, int count, bool each)
    {
        var lib = NativeLibrary.Load(Path.GetFullPath(library));
        ((delegate* unmanaged[Cdecl]<uint, void>)NativeLibrary.GetExport(lib, "begin"))((uint)count);
        tick = (delegate* unmanaged[Cdecl]<float, float, float>)NativeLibrary.GetExport(lib, each ? "tick_each" : "tick");
    }

    public override void Step()
    {
        var from = Stopwatch.GetTimestamp();
        sum += tick(ticks++ * StepSeconds, StepSeconds);
        took = Stopwatch.GetElapsedTime(from).TotalMilliseconds;
    }

    public override (double, double, double, double) Parts() => (0, took, 0, 0);

    public override void Dispose()
    {
        if (!float.IsFinite(sum)) throw new InvalidOperationException("The rule broke.");
    }
}

/// <summary>How busy all processors were since this was made, in percent. Windows only; -1 elsewhere.</summary>
sealed class Load
{
    readonly (long Idle, long All) before = Times();

    public double Percent()
    {
        var after = Times();
        return after.All > before.All ? Math.Round(100.0 * (1 - (double)(after.Idle - before.Idle) / (after.All - before.All))) : -1;
    }

    static (long Idle, long All) Times() => OperatingSystem.IsWindows() && GetSystemTimes(out var idle, out var kernel, out var user) ? (idle, kernel + user) : (0, 0);

    [DllImport("kernel32")]
    static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
}
