using System.Diagnostics;
using System.Text.Json;
using Space3d.Compile;

// Space3d.Compile <folder with the bundle's dlls> <game folder> <game.dll>    once; game.lines.json comes beside it
// Space3d.Compile <folder with the bundle's dlls>                             stay, and compile for each
//     line `{"game": "...", "out": "..."}`; the answer is a line {"ok", "ms", "messages"}.
var clock = Stopwatch.StartNew();
var compiler = new Compiler(args[0]);
if (args.Length == 3)
{
    Console.WriteLine(Run(args[1], args[2], clock));
    return;
}
while (Console.ReadLine() is { } line)
{
    clock.Restart();
    var request = JsonDocument.Parse(line).RootElement;
    Console.WriteLine(Run(request.GetProperty("game").GetString()!, request.GetProperty("out").GetString()!, clock));
}

string Run(string game, string output, Stopwatch clock)
{
    var files = Directory.GetFiles(Path.Combine(game, "src"), "*.cs", SearchOption.AllDirectories)
        .Order(StringComparer.Ordinal)
        .Select(file => (Path.GetRelativePath(game, file).Replace('\\', '/'), File.ReadAllText(file)));
    var compiled = compiler.Compile(files);
    if (compiled.Dll != null)
    {
        File.WriteAllBytes(output, compiled.Dll);
        File.WriteAllText(Path.ChangeExtension(output, ".lines.json"), compiled.Lines);
    }
    return JsonSerializer.Serialize(new
    {
        ok = compiled.Dll != null,
        ms = Math.Round(clock.Elapsed.TotalMilliseconds, 1),
        messages = compiled.Messages,
    });
}
