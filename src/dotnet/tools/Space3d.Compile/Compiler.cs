using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Emit;
using Microsoft.CodeAnalysis.Text;

namespace Space3d.Compile;

/// <summary>
/// What came out: a dll with the list of its lines (see <see cref="Lines"/>), or messages like
/// <c>src/Game.cs(12,5): error CS1002: ; expected</c>.
/// </summary>
public sealed record Compiled(byte[]? Dll, string[] Messages, string Lines = "{}");

/// <summary>Keeps the references in memory, so each compile only pays for the game itself.</summary>
public sealed class Compiler
{
    const string Usings =
        "global using System;\nglobal using System.Collections.Generic;\nglobal using System.Linq;\n" +
        "global using System.Numerics;\nglobal using Space3d;\n";

    static readonly CSharpParseOptions Parse = new(LanguageVersion.Latest, DocumentationMode.None);

    /// <summary>
    /// Off: "this field must have a value when the object is made". A behaviour gets its things in Start.
    /// </summary>
    static readonly KeyValuePair<string, ReportDiagnostic>[] Off = [new("CS8618", ReportDiagnostic.Suppress)];

    readonly MetadataReference[] references;
    readonly SyntaxTree usings = Tree("usings", Usings);

    /// <param name="folder">The dlls of the bundle: a game may use what is in them, and nothing else.</param>
    public Compiler(string folder) =>
        references = [.. Directory.GetFiles(folder, "*.dll").Select(file => MetadataReference.CreateFromFile(file))];

    static SyntaxTree Tree(string path, string text) =>
        // `/debug:embedded` wants an encoding.
        CSharpSyntaxTree.ParseText(SourceText.From(text, Encoding.UTF8), Parse, path);

    public Compiled Compile(IEnumerable<(string Path, string Text)> files)
    {
        var options = new CSharpCompilationOptions(
            OutputKind.DynamicallyLinkedLibrary,
            optimizationLevel: OptimizationLevel.Release,
            deterministic: true,
            nullableContextOptions: NullableContextOptions.Enable,
            specificDiagnosticOptions: Off,
            xmlReferenceResolver: null,
            sourceReferenceResolver: null,
            strongNameProvider: null);
        SyntaxTree[] written = [usings, .. files.Select(file => Tree(file.Path, file.Text))];
        var guarded = written.Select(tree => tree.WithRootAndOptions(new LoopGuard(tree.FilePath).Visit(tree.GetRoot()), Parse));
        // A new name each time: .NET keeps every assembly it ever loaded.
        var compilation = CSharpCompilation.Create($"game-{Guid.NewGuid():n}", guarded, references, options);
        using var dll = new MemoryStream();
        var result = compilation.Emit(dll, options: new EmitOptions(debugInformationFormat: DebugInformationFormat.Embedded));
        var diagnostics = Told(result.Diagnostics);
        // The guards move what stands behind them in their line, so the places come from the text as it was written.
        if (diagnostics.Length > 0 && Told(compilation.RemoveAllSyntaxTrees().AddSyntaxTrees(written).GetDiagnostics()) is { Length: > 0 } better)
            diagnostics = better;
        if (result.Success && Refused.In(dll.ToArray(), written) is { Length: > 0 } refused) return new Compiled(null, refused);
        var messages = diagnostics
            .OrderByDescending(one => one.Severity)
            .Select(one => CSharpDiagnosticFormatter.Instance.Format(one));
        // Such a dll would load and not start. An editor that writes in two steps shows an empty file for a moment.
        if (result.Success && !HasGame(compilation)) return new Compiled(null, ["There is no class that is a Game: `class MyGame : Game`."]);
        if (!result.Success) return new Compiled(null, [.. messages.Take(50)]);
        var bytes = dll.ToArray();
        return new Compiled(bytes, [.. messages.Take(50)], Lines.Of(bytes));
    }

    static bool HasGame(CSharpCompilation compilation)
    {
        var game = compilation.GetTypeByMetadataName("Space3d.Game");
        return compilation.GetSymbolsWithName(_ => true, SymbolFilter.Type).OfType<INamedTypeSymbol>().Any(type => !type.IsAbstract && Is(type.BaseType));
        bool Is(INamedTypeSymbol? type) => type != null && (SymbolEqualityComparer.Default.Equals(type, game) || Is(type.BaseType));
    }

    static Diagnostic[] Told(IEnumerable<Diagnostic> all) => [.. all.Where(one => one.Severity >= DiagnosticSeverity.Warning)];
}
