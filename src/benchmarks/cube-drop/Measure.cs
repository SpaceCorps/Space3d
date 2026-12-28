using var sim = new TestGame(typeof(Drop).Assembly, ".");
if (!sim.Step(300)) throw new Exception(sim.Error);
var boxes = sim.AllThings.Where(e => e.Name == "box").Select(e => e.Position).ToArray();
if (boxes.Length != int.Parse(args[0]) || sim.Counts.Bodies != boxes.Length + 1 ||
    boxes.Any(p => !float.IsFinite(p.Length()) || p.Y < -0.5f) ||
    !boxes.Any(p => p.Y < 1f)) throw new Exception("Invalid pile");
Console.WriteLine($"{boxes.Length},{boxes.Min(p => p.Y)},{boxes.Max(p => p.Y)},{sim.Counts.Bodies}");
foreach (var problem in sim.Problems()) Console.Error.WriteLine(problem);
