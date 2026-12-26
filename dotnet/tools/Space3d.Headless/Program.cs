using System.Diagnostics;
using System.Reflection;
using Space3d.Testing;

// Space3d.Headless <game.dll> <game folder> [ticks]: plays <game folder>/play.txt without a window and
// prints the state every 600 ticks. Two runs print the same lines.
var (folder, ticks) = (Path.GetFullPath(args[1]), args.Length > 2 ? int.Parse(args[2]) : 3600);
using var game = new TestGame(Assembly.LoadFrom(Path.GetFullPath(args[0])), folder);
var clock = Stopwatch.StartNew();
var prints = Script.Read(File.ReadAllText(Path.Combine(folder, "play.txt"))).Play(game, ticks);
var all = prints.Aggregate(0xcbf29ce484222325, (hash, print) => (hash ^ print) * 0x100000001b3);
for (var tick = 600; tick <= ticks; tick += 600) Console.WriteLine($"tick {tick}: {prints[tick - 1]:x16}");
foreach (var field in game.AnyGame.GetType().GetFields(BindingFlags.Public | BindingFlags.Instance))
    Console.WriteLine($"{field.Name}: {field.GetValue(game.AnyGame)}");
if (game.Has("ball")) Console.WriteLine($"ball: {game.Find("ball").Position}");
Console.WriteLine($"all {ticks} fingerprints together: {all:x16}");
Console.Error.WriteLine($"{clock.Elapsed.TotalSeconds:0.00} s");
