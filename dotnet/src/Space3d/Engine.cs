using System.Buffers.Binary;
using System.Numerics;
using System.Text;

namespace Space3d;

/// <summary>The C# side of the shared memory: reads what the engine wrote and queues commands.</summary>
internal sealed unsafe class Engine
{
    /// <summary>The game that runs right now. A shell with two apps sets it before each entry.</summary>
    public static Engine Current = null!;

    readonly byte* region;
    readonly delegate*<uint, int, int> call;
    int used;

    public readonly Header* Header;
    public readonly Action* Actions;
    public readonly Event* Events;
    public readonly Row* Rows;
    readonly Out* output;

    public bool RowsChanged;
    public int RowsUsed;

    public Engine(byte* region, delegate*<uint, int, int> call)
    {
        this.region = region;
        this.call = call;
        Header = (Header*)region;
        Actions = (Action*)(region + Wire.ActionsAt);
        Events = (Event*)(region + Wire.EventsAt);
        Rows = (Row*)(region + Wire.RowsAt);
        output = (Out*)(region + Wire.OutAt);
    }

    /// <summary>The engine wrote a layout that this library does not know: an old half with a new one.</summary>
    public void CheckHash()
    {
        var theirs = Header->HashHigh * 0x1_0000_0000UL + Header->HashLow;
        if (theirs != Wire.Hash)
            throw new InvalidOperationException(
                $"The engine (layout {theirs:x16}) and Space3d.dll (layout {Wire.Hash:x16}) are not from the same build.");
    }

    /// <summary>After the rules: tell the engine what is there for it.</summary>
    public void Finish()
    {
        output->CommandsUsed = (uint)used;
        output->RowsChanged = RowsChanged ? 1u : 0u;
        output->RowsUsed = (uint)RowsUsed;
        used = 0;
        RowsChanged = false;
    }

    public void Forget()
    {
        used = 0;
        RowsChanged = false;
    }

    // ---- commands ------------------------------------------------------------------------

    /// <summary>Begin a command of at most this many bytes, words and text together.</summary>
    Words Command(uint op, int most)
    {
        if (most > ushort.MaxValue * 4) throw new ArgumentException("That is too much for one command.");
        if (used + 4 + most > Wire.CommandBytes)
        {
            output->CommandsUsed = (uint)used;
            used = 0;
            Ask(Op.Flush, 0);
        }
        return new Words(region + Wire.CommandsAt + used, op);
    }

    void End(Words words) => used += words.Close();

    static int Room(string text) => 8 + Encoding.UTF8.GetMaxByteCount(text.Length);

    public void Spawn(string path, bool placed, Vector3 at, ReadOnlySpan<int> slots)
    {
        var words = Command(Op.Spawn, Room(path) + 20 + slots.Length * 8);
        words.Text(path);
        words.UInt(placed ? 1u : 0u);
        words.Vector(at);
        words.UInt((uint)slots.Length);
        foreach (var slot in slots)
        {
            words.UInt((uint)slot);
            words.UInt(Rows[slot].Generation);
        }
        End(words);
    }

    public void Despawn(int slot, uint generation)
    {
        var words = Command(Op.Despawn, 8);
        words.UInt((uint)slot);
        words.UInt(generation);
        End(words);
    }

    public void Colour(int slot, uint generation, Colour colour)
    {
        var words = Command(Op.Colour, 24);
        words.UInt((uint)slot);
        words.UInt(generation);
        words.Colour(colour);
        End(words);
    }

    public void Sound(string path, float volume, float pitch)
    {
        var words = Command(Op.Sound, Room(path) + 8);
        words.Text(path);
        words.Float(volume);
        words.Float(pitch);
        End(words);
    }

    public void Text(string name, string value, Corner corner, float size, Colour colour)
    {
        var words = Command(Op.Text, Room(name) + Room(value) + 24);
        words.Text(name);
        words.Text(value);
        words.UInt((uint)corner);
        words.Float(size);
        words.Colour(colour);
        End(words);
    }

    public void Bind(int action, int part, Key? key)
    {
        var name = key?.ToString() ?? "";
        var words = Command(Op.Bind, 8 + Room(name));
        words.UInt((uint)action);
        words.UInt((uint)part);
        words.Text(name);
        End(words);
    }

    public void Ambient(Colour colour, float intensity)
    {
        var words = Command(Op.Ambient, 16);
        words.Vector(new Vector3(colour.R, colour.G, colour.B));
        words.Float(intensity);
        End(words);
    }

    public void Log(uint level, string line)
    {
        if (line.Length > 2000) line = line[..2000];
        var words = Command(Op.Log, 4 + Room(line));
        words.UInt(level);
        words.Text(line);
        End(words);
    }

    // ---- direct calls --------------------------------------------------------------------

    public float* CallFloats => (float*)(region + Wire.CallAt);
    public uint* CallWords => (uint*)(region + Wire.CallAt);

    /// <summary>The request is in the call part already. Throws with the engine's own words.</summary>
    public int Ask(uint op, int length)
    {
        var answer = call(op, length);
        if (answer >= 0) return answer;
        throw new InvalidOperationException(answer == int.MinValue
            ? "The engine can only be asked while the game runs."
            : Encoding.UTF8.GetString(region + Wire.CallAt, -answer));
    }

    public Reader Describe(string path)
    {
        var name = Encoding.UTF8.GetBytes(path);
        if (name.Length > 1000) throw new ArgumentException($"The path of a scene file has {name.Length} letters; that is too long.");
        var bytes = new Span<byte>(region + Wire.CallAt, Wire.CallBytes);
        // In parts, each as long as fits: a scene file can have thousands of things.
        byte[] all = [];
        for (var from = 0; from == 0 || from < all.Length;)
        {
            BinaryPrimitives.WriteInt32LittleEndian(bytes, name.Length);
            name.CopyTo(bytes[4..]);
            var end = 4 + (name.Length + 3 & ~3);
            BinaryPrimitives.WriteInt32LittleEndian(bytes[end..], from);
            var length = Ask(Op.Describe, end + 4);
            if (from == 0) all = new byte[BinaryPrimitives.ReadInt32LittleEndian(bytes)];
            bytes[4..length].CopyTo(all.AsSpan(from));
            from += length - 4;
        }
        return new Reader(all);
    }
}

/// <summary>Writes one command.</summary>
internal unsafe ref struct Words(byte* start, uint op)
{
    byte* at = start + 4;

    public void UInt(uint value)
    {
        *(uint*)at = value;
        at += 4;
    }

    public void Float(float value)
    {
        *(float*)at = value;
        at += 4;
    }

    public void Vector(Vector3 value)
    {
        Float(value.X);
        Float(value.Y);
        Float(value.Z);
    }

    public void Colour(Colour value)
    {
        Float(value.R);
        Float(value.G);
        Float(value.B);
        Float(value.A);
    }

    public void Text(string text)
    {
        var most = Encoding.UTF8.GetMaxByteCount(text.Length);
        var count = Encoding.UTF8.GetBytes(text, new Span<byte>(at + 4, most));
        *(int*)at = count;
        at += 4 + count;
        while ((at - start) % 4 != 0) *at++ = 0;
    }

    public readonly int Close()
    {
        var length = (int)(at - start);
        *(uint*)start = op | (uint)(length / 4 - 1) << 16;
        return length;
    }
}

/// <summary>Reads an answer.</summary>
internal sealed class Reader(byte[] bytes)
{
    int at;

    public int Int()
    {
        at += 4;
        return BinaryPrimitives.ReadInt32LittleEndian(bytes.AsSpan(at - 4));
    }

    public float Float()
    {
        at += 4;
        return BinaryPrimitives.ReadSingleLittleEndian(bytes.AsSpan(at - 4));
    }

    public Vector3 Vector() => new(Float(), Float(), Float());

    public string Text()
    {
        var length = Int();
        var text = Encoding.UTF8.GetString(bytes, at, length);
        at += length + 3 & ~3;
        return text;
    }
}
