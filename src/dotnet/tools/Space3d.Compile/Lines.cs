using System.Reflection.Metadata;
using System.Reflection.Metadata.Ecma335;
using System.Reflection.PortableExecutable;
using System.Text.Json;

namespace Space3d.Compile;

/// <summary>
/// Which line each part of a dll comes from, for the page: .NET for the browser says only the number of a method and the
/// place in it. <c>{"6000008": ["src/Game.cs", [[0, 34], [9, 36]]]}</c>: from place 9 on it is line 36.
/// </summary>
static class Lines
{
    public static string Of(byte[] dll)
    {
        using var file = new PEReader(new MemoryStream(dll));
        var entry = file.ReadDebugDirectory().First(one => one.Type == DebugDirectoryEntryType.EmbeddedPortablePdb);
        using var symbols = file.ReadEmbeddedPortablePdbDebugDirectoryData(entry);
        var reader = symbols.GetMetadataReader();
        var methods = new Dictionary<string, object[]>();
        foreach (var handle in reader.MethodDebugInformation)
        {
            var method = reader.GetMethodDebugInformation(handle);
            if (method.Document.IsNil) continue;
            var points = method.GetSequencePoints().Where(point => !point.IsHidden).Select(point => new[] { point.Offset, point.StartLine }).ToArray();
            var path = reader.GetString(reader.GetDocument(method.Document).Name);
            methods.Add(MetadataTokens.GetToken(handle.ToDefinitionHandle()).ToString("x"), [path, points]);
        }
        return JsonSerializer.Serialize(methods);
    }
}
