using System.Diagnostics;
using System.Globalization;
using System.Text;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
using var sim = new TestGame(typeof(Drop).Assembly, ".");
var measurements = new (double ms, double pack, double rules, double commands, double rows)[300];
for (int i = 0; i < measurements.Length; ++i)
{
    long start = Stopwatch.GetTimestamp();
    if (!sim.Step(1)) throw new Exception(sim.Error);
    double elapsed = (Stopwatch.GetTimestamp() - start) * 1000.0 / Stopwatch.Frequency;
    var c = sim.Counts;
    measurements[i] = (elapsed, c.Pack, c.Rules, c.Commands, c.Rows);
}
var boxes = sim.AllThings.Where(e => e.Name == "box").Select(e => e.Position).ToArray();
if (boxes.Length != int.Parse(args[0]) || sim.Counts.Bodies != boxes.Length + 1 ||
    boxes.Any(p => !float.IsFinite(p.Length()) || p.Y < 0.4f) ||
    !boxes.Any(p => p.Y < 0.6f) || sim.Problems().Length != 0)
    throw new Exception("Invalid pile");
var csv = new StringBuilder("step,ms,pack_ms,rules_ms,commands_ms,rows_ms\n");
for (int i = 0; i < measurements.Length; ++i)
{
    var t = measurements[i];
    csv.Append($"{i + 1},{t.ms:F6},{t.pack:F6},{t.rules:F6},{t.commands:F6},{t.rows:F6}\n");
}
File.WriteAllText("ticks.csv", csv.ToString());
