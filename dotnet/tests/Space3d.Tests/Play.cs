using System.Reflection;
using System.Text;
using Space3d.Compile;
using Space3d.Testing;

// Games take turns, so running tests at once would only make the times of each longer.
[assembly: Xunit.v3.Parallelization(Mode = Xunit.Sdk.ParallelMode.None)]

namespace Space3d.Tests;

/// <summary>Compiles games as the compile service does: against the trimmed files of the browser.</summary>
static class Play
{
    public static readonly string Root = Up(AppContext.BaseDirectory);
    static readonly Compiler Compiler = new(Path.Combine(Root, "artifacts/references"));

    static string Up(string folder) => File.Exists(Path.Combine(folder, "Directory.Build.props")) ? folder : Up(Path.GetDirectoryName(folder.TrimEnd('/', '\\'))!);

    public static Compiled Compile(string code) => Compiler.Compile([("src/Game.cs", code)]);

    public static TestGame Sample(string name, Func<string, string>? scene = null) => From($"samples/{name}", scene);

    public static TestGame From(string sources, Func<string, string>? scene = null)
    {
        var folder = Path.Combine(Root, sources);
        var code = Directory.GetFiles(Path.Combine(folder, "src"), "*.cs").Select(file => (Path.GetFileName(file), File.ReadAllText(file)));
        var files = Directory.GetFiles(Path.Combine(folder, "assets"), "*", SearchOption.AllDirectories)
            .Select(file => (Path.GetRelativePath(folder, file).Replace('\\', '/'), File.ReadAllBytes(file))).ToList();
        if (scene != null)
        {
            var at = files.FindIndex(file => file.Item1 == "assets/scene.ron");
            files[at] = ("assets/scene.ron", Encoding.UTF8.GetBytes(scene(Encoding.UTF8.GetString(files[at].Item2))));
        }
        return new TestGame(Load(Compiler.Compile(code)), files);
    }

    /// <summary>A small game: its code, and its scene as `name, components` for each thing.</summary>
    public static TestGame Game(string code, params (string Name, string Components)[] things) => Game(code, things, []);

    public static TestGame Game(string code, (string Name, string Components)[] things, params (string Path, string Text)[] files) =>
        new(Load(Compile(code)), [("assets/scene.ron", Scene(things)), ("assets/box.ron", Scene([("box", Box)])), .. files.Select(file => (file.Path, Encoding.UTF8.GetBytes(file.Text)))]);

    public const string Box = """ "Body": {"kind": "dynamic"}, "MeshSource": {"Cube": {"size": 1.0}} """;

    public static byte[] Scene((string Name, string Components)[] things)
    {
        var text = new StringBuilder("(entities: [");
        for (var i = 0; i < things.Length; i++)
            text.Append($"""(id: "00000000-0000-0000-0000-{i + 1:x12}", components: """).Append('{')
                .Append($"""  "Name": "{things[i].Name}", {(things[i].Components is "" ? "" : $"{things[i].Components}, ")}""")
                .Append(""" "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),""");
        return Encoding.UTF8.GetBytes(text.Append("])").ToString());
    }

    static Assembly Load(Compiled compiled) => Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
}
