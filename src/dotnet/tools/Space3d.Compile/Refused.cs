using System.Reflection.Metadata;
using System.Reflection.Metadata.Ecma335;
using System.Reflection.PortableExecutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;

namespace Space3d.Compile;

/// <summary>
/// What a game must not name although it is in .NET: files, processes, threads, and the ways to reach them by name.
/// It is read from the finished dll, so it does not matter how the source writes it.
/// </summary>
/// <remarks>
/// This makes it harder and tells honest people early. It is no border: a game that somebody else wrote runs without
/// a window only in a container of its own.
/// </remarks>
static class Refused
{
    static readonly string[] Spaces = ["System.IO", "System.Net", "System.Reflection", "System.Diagnostics", "System.Threading",
        "System.Runtime.InteropServices", "System.Runtime.Loader", "System.Security", "Microsoft"];

    /// <summary>The compiler itself writes these for `lock`, events, iterators, and lists of things in brackets.</summary>
    static readonly HashSet<string> OfTheCompiler = ["System.Threading.Interlocked", "System.Threading.Monitor", "System.Threading.Lock",
        "System.Threading.Volatile", "System.Runtime.InteropServices.CollectionsMarshal", Named];

    /// <summary>`GetType().Name` is read from it. The rest of it stays refused, see below.</summary>
    const string Named = "System.Reflection.MemberInfo";

    /// <summary>These too, but nobody may write them by hand.</summary>
    static readonly HashSet<string> NotByHand = ["System.Runtime.InteropServices.MemoryMarshal", "System.Runtime.CompilerServices.Unsafe",
        "System.Runtime.InteropServices.ImmutableCollectionsMarshal"];

    static readonly HashSet<string> Types = ["System.AppDomain", "System.AppContext", "System.Runtime.CompilerServices.UnsafeAccessorAttribute",
        "System.Runtime.CompilerServices.UnsafeAccessorTypeAttribute", "System.Runtime.InteropServices.DllImportAttribute"];

    static readonly HashSet<string> Members = ["System.Type.GetType", "System.Type.InvokeMember", "System.Delegate.CreateDelegate"];

    /// <summary>A message with file and line for each, or nothing.</summary>
    public static string[] In(byte[] dll, IEnumerable<SyntaxTree> source)
    {
        using var file = new PEReader(new MemoryStream(dll));
        var reader = file.GetMetadataReader();
        List<string> found = [];
        if (reader.GetTableRowCount(TableIndex.ImplMap) > 0) found.Add("DllImport");
        foreach (var handle in reader.TypeReferences)
        {
            var name = Name(reader, handle);
            if (Bad(name)) found.Add(name);
        }
        foreach (var handle in reader.MemberReferences)
        {
            var member = reader.GetMemberReference(handle);
            if (member.Parent.Kind != HandleKind.TypeReference) continue;
            var (type, name) = (Name(reader, (TypeReferenceHandle)member.Parent), reader.GetString(member.Name));
            // An iterator asks for the number of its thread.
            if (Members.Contains($"{type}.{name}") || type == Named && name != "get_Name" || type == "System.Environment" && name != "get_CurrentManagedThreadId") found.Add($"{type}.{name.Replace("get_", "")}");
        }
        if (found.Count == 0) return [];
        var words = source.SelectMany(tree => tree.GetRoot().DescendantTokens()).Where(token => token.IsKind(SyntaxKind.IdentifierToken)).ToLookup(token => token.ValueText);
        List<string> messages = [];
        foreach (var name in found.Distinct())
        {
            var last = name[(name.LastIndexOf('.') + 1)..];
            var place = words[last].Concat(words[last.Replace("Attribute", "")]).Cast<SyntaxToken?>().FirstOrDefault();
            if (place == null && NotByHand.Contains(name)) continue;
            var at = "";
            if (place is { } token)
            {
                var span = token.GetLocation().GetLineSpan();
                at = $"{span.Path}({span.StartLinePosition.Line + 1},{span.StartLinePosition.Character + 1}): ";
            }
            messages.Add($"{at}error SPACE3D1: A game cannot use {name}. It has no files, no network, no threads and no way to look into .NET.");
        }
        return [.. messages];
    }

    static bool Bad(string name) => Types.Contains(name) || NotByHand.Contains(name)
        || Spaces.Any(space => name.StartsWith(space + ".", StringComparison.Ordinal)) && !name.EndsWith("Attribute", StringComparison.Ordinal) && !OfTheCompiler.Contains(name);

    static string Name(MetadataReader reader, TypeReferenceHandle handle)
    {
        var type = reader.GetTypeReference(handle);
        var name = reader.GetString(type.Name);
        // A type inside a type: the outer one decides.
        return type.ResolutionScope.Kind == HandleKind.TypeReference
            ? Name(reader, (TypeReferenceHandle)type.ResolutionScope)
            : $"{reader.GetString(type.Namespace)}.{name}";
    }
}
