using System.Buffers.Binary;
using System.Numerics;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using Space3d.Server;

namespace Space3d.Tests;

/// <summary>
/// The engine's server around the C# rooms of a game, with virtual or real clients
/// (src/crates/space3d-dotnet-server-tests, `examples/driver.rs`). The tests that use it are skipped where it was not
/// built: SPACE3D_SERVER_TEST_NATIVE names the file, or it is in artifacts/server-test.
/// </summary>
internal static unsafe partial class Driver
{
    const string Library = "space3d_dotnet_server_driver";

    public static readonly string? Path = Find();

    static Driver()
    {
        NativeLibrary.SetDllImportResolver(typeof(Driver).Assembly, (name, _, _) => name == Library ? NativeLibrary.Load(Path!) : 0);
        // The server code under test calls the engine of this library.
        if (Path != null) Environment.SetEnvironmentVariable("SPACE3D_SERVER_NATIVE", Path);
    }

    static string? Find()
    {
        if (Environment.GetEnvironmentVariable("SPACE3D_SERVER_TEST_NATIVE") is { Length: > 0 } given) return given;
        var file = Native(Library);
        var built = System.IO.Path.Combine(Play.Root, "artifacts", "server-test", file);
        return File.Exists(built) ? built : null;
    }

    public static string Native(string name) =>
        OperatingSystem.IsWindows() ? $"{name}.dll" : OperatingSystem.IsMacOS() ? $"lib{name}.dylib" : $"lib{name}.so";

    public static void Needed() =>
        Assert.SkipUnless(Path != null, "The server's test library was not built (tools/build-engine.sh server).");

    [LibraryImport(Library)] public static partial nint s3dt_server(Callbacks* callbacks);
    [LibraryImport(Library)] public static partial uint s3dt_join(nint net, byte* name, uint nameLength, byte* protocol, uint protocolLength, delegate* unmanaged[Cdecl]<nint, uint, byte*, uint, Pose*, byte*, uint, float, byte*, uint, uint> movement, nint context);
    [LibraryImport(Library)] public static partial nint s3dt_connect(byte* url, uint urlLength, byte* name, uint nameLength, byte* protocol, uint protocolLength, delegate* unmanaged[Cdecl]<nint, uint, byte*, uint, Pose*, byte*, uint, float, byte*, uint, uint> movement, nint context);
    [LibraryImport(Library)] public static partial uint s3dt_step(nint net, uint ticks, byte* error, uint room);
    [LibraryImport(Library)] public static partial void s3dt_input(nint net, uint client, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial uint s3dt_send(nint net, uint client, uint message, byte* bytes, uint length);
    [LibraryImport(Library)] public static partial uint s3dt_messages(nint net, uint client, byte* to, uint room);
    [LibraryImport(Library)] public static partial uint s3dt_things(nint net, uint client, byte* to, uint room);
    [LibraryImport(Library)] public static partial uint s3dt_status(nint net, uint client, byte* to, uint room);
    [LibraryImport(Library)] public static partial uint s3dt_asked(nint net, byte* to, uint room);
    [LibraryImport(Library)] public static partial void s3dt_free(nint net);
}

/// <summary>A thing as a client sees it.</summary>
internal sealed record Seen(uint Id, bool Mine, Pose Pose, string Name, string Look, Dictionary<int, byte[]> States);

/// <summary>A virtual server with one room of a game, or a real client connected to a running server.</summary>
internal sealed unsafe class NetSession : IDisposable
{
    nint net;
    readonly List<GCHandle> handles = [];
    public NetProtocol Protocol { get; }

    NetSession(NetProtocol protocol) => Protocol = protocol;

    /// <summary>A server in memory.</summary>
    public static NetSession Server(Assembly game)
    {
        Driver.Needed();
        var made = new NetSession(NetProtocol.Of(game));
        fixed (byte* protocol = made.Protocol.Description)
        {
            var callbacks = made.CallbacksFor(made.Protocol, protocol);
            made.net = Driver.s3dt_server(&callbacks);
        }
        Assert.NotEqual(0, made.net);
        return made;
    }

    /// <summary>A real client of a server that runs.</summary>
    public static NetSession Connect(Assembly game, string url, string name)
    {
        Driver.Needed();
        var made = new NetSession(NetProtocol.Of(game));
        var (where, who) = (Encoding.UTF8.GetBytes(url), Encoding.UTF8.GetBytes(name));
        fixed (byte* protocol = made.Protocol.Description, u = where, n = who)
        {
            var callbacks = made.CallbacksFor(made.Protocol, protocol);
            made.net = Driver.s3dt_connect(u, (uint)where.Length, n, (uint)who.Length, protocol,
                (uint)made.Protocol.Description.Length, callbacks.Movement, callbacks.Context);
        }
        Assert.NotEqual(0, made.net);
        return made;
    }

    Callbacks CallbacksFor(NetProtocol protocol, byte* description)
    {
        var handle = GCHandle.Alloc(new Hosting(protocol));
        handles.Add(handle);
        return Hosting.CallbacksOf(GCHandle.ToIntPtr(handle), description, protocol.Description.Length);
    }

    /// <summary>Join a virtual client, built from the same game, or from <paramref name="other"/>.</summary>
    public Client Join(string name, Assembly? other = null)
    {
        var protocol = other == null ? Protocol : NetProtocol.Of(other);
        var who = Encoding.UTF8.GetBytes(name);
        fixed (byte* n = who, description = protocol.Description)
        {
            var callbacks = CallbacksFor(protocol, description);
            var client = Driver.s3dt_join(net, n, (uint)who.Length, other == null ? null : description,
                other == null ? 0 : (uint)protocol.Description.Length, callbacks.Movement, callbacks.Context);
            Assert.NotEqual(uint.MaxValue, client);
            return new Client(this, client, protocol);
        }
    }

    /// <summary>The one client of <see cref="Connect"/>.</summary>
    public Client Me => me ??= new(this, 0, Protocol);
    Client? me;

    public nint Handle => net;

    public void Step(uint ticks = 1)
    {
        var error = new byte[4096];
        fixed (byte* e = error)
        {
            var length = Driver.s3dt_step(net, ticks, e, (uint)error.Length);
            if (length != 0) throw new InvalidOperationException(Encoding.UTF8.GetString(error, 0, (int)Math.Min(length, error.Length)));
        }
    }

    /// <summary>
    /// What the rooms asked of the engine since the last call, besides saved data: <c>score ...</c>, <c>end ...</c> and
    /// <c>close ...</c> (see <c>s3dt_asked</c>).
    /// </summary>
    public string[] Asked()
    {
        var bytes = new byte[1 << 16];
        fixed (byte* p = bytes)
        {
            var length = Driver.s3dt_asked(net, p, (uint)bytes.Length);
            Assert.True(length <= bytes.Length, "too much");
            return Encoding.UTF8.GetString(bytes, 0, (int)length).Split('\n', StringSplitOptions.RemoveEmptyEntries);
        }
    }

    /// <summary>Step until <paramref name="done"/>.</summary>
    public void Until(Func<bool> done, string what, int ticks = 600)
    {
        for (var tick = 0; tick < ticks; tick++)
        {
            if (done()) return;
            Step();
        }
        Assert.Fail($"Not {what} after {ticks} ticks.");
    }

    public void Dispose()
    {
        if (net != 0) Driver.s3dt_free(net);
        net = 0;
        foreach (var handle in handles) handle.Free();
        handles.Clear();
    }
}

/// <summary>One client of a <see cref="NetSession"/>.</summary>
internal sealed unsafe class Client(NetSession net, uint number, NetProtocol protocol)
{
    /// <summary>Messages received, oldest first: the struct's name and the struct.</summary>
    readonly List<(string Name, object Message)> heard = [];

    public string Status
    {
        get
        {
            var bytes = Read(&Driver.s3dt_status);
            return Encoding.UTF8.GetString(bytes);
        }
    }

    public bool Connected => Status == "connected";

    /// <summary>Hold down these fields of the input from now on.</summary>
    public void Hold(params (string Field, object Value)[] fields)
    {
        var bytes = Encode(protocol.Input!.Fields, fields);
        fixed (byte* p = bytes) Driver.s3dt_input(net.Handle, number, p, (uint)bytes.Length);
    }

    /// <summary>Send the message struct named <paramref name="message"/> with these fields.</summary>
    public void Send(string message, params (string Field, object Value)[] fields)
    {
        var kind = protocol.Messages.Single(m => m.Type.Name == message);
        var bytes = Encode(kind.Fields, fields);
        fixed (byte* p = bytes)
            Assert.Equal(1u, Driver.s3dt_send(net.Handle, number, (uint)kind.Index, p, (uint)bytes.Length));
    }

    static byte[] Encode(NetFields fields, (string Field, object Value)[] values)
    {
        var made = Activator.CreateInstance(fields.Type)!;
        foreach (var (name, value) in values) fields.Type.GetField(name)!.SetValue(made, value);
        var to = new NetWriter();
        fields.Write(made, to);
        return to.Written.ToArray();
    }

    /// <summary>What came in until now.</summary>
    public IReadOnlyList<(string Name, object Message)> Heard
    {
        get
        {
            var bytes = Read(&Driver.s3dt_messages);
            for (var at = 0; at < bytes.Length;)
            {
                var kind = protocol.Messages[BinaryPrimitives.ReadInt32LittleEndian(bytes.AsSpan(at))];
                var length = BinaryPrimitives.ReadInt32LittleEndian(bytes.AsSpan(at + 4));
                heard.Add((kind.Type.Name, kind.Decode(bytes.AsSpan(at + 8, length))));
                at += 8 + length;
            }
            return heard;
        }
    }

    public List<Seen> Things
    {
        get
        {
            var bytes = Read(&Driver.s3dt_things);
            List<Seen> things = [];
            var from = new NetReader(bytes);
            var left = bytes.Length;
            while (left > 0)
            {
                var id = BinaryPrimitives.ReadUInt32LittleEndian(from.Take(4));
                var mine = from.Take(1)[0] != 0;
                var pose = MemoryMarshal.Read<Pose>(from.Take(40));
                var name = Text(ref from, out var nameLength);
                var look = Text(ref from, out var lookLength);
                var count = from.Take(1)[0];
                Dictionary<int, byte[]> states = [];
                var taken = 4 + 1 + 40 + 1 + nameLength + 1 + lookLength + 1;
                for (var i = 0; i < count; i++)
                {
                    var index = from.Take(1)[0];
                    var length = from.U16();
                    states[index] = from.Take(length).ToArray();
                    taken += 3 + length;
                }
                left -= taken;
                things.Add(new Seen(id, mine, pose, name, look, states));
            }
            return things;
        }
    }

    static string Text(ref NetReader from, out int length)
    {
        length = from.Take(1)[0];
        return Encoding.UTF8.GetString(from.Take(length));
    }

    /// <summary>A field of the replicated struct <paramref name="type"/> of a thing this client sees.</summary>
    public object Field(Seen thing, string type, string field)
    {
        var state = protocol.States.Single(s => s.Type.Name == type);
        var from = new NetReader(thing.States[state.Index]);
        var value = state.Packed.Fields.Read(ref from);
        return state.Type.GetField(field)!.GetValue(value)!;
    }

    byte[] Read(delegate*<nint, uint, byte*, uint, uint> from)
    {
        var bytes = new byte[1 << 16];
        fixed (byte* p = bytes)
        {
            var length = from(net.Handle, number, p, (uint)bytes.Length);
            Assert.True(length <= bytes.Length, "too much");
            return bytes[..(int)length];
        }
    }
}
