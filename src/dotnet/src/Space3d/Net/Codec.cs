using System.Buffers.Binary;
using System.Numerics;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d;

// The bytes of the structs of a game: their fields one after another, without gaps, little-endian, in the order of
// their names (reflection does not promise one order on every runtime). The engine reads the same
// (src/crates/space3d-dotnet-schema).

/// <summary>The kinds of fields, numbered as the protocol's description numbers them.</summary>
internal enum NetKind : byte
{
    Bool = 1, I8, U8, I16, U16, I32, U32, I64, U64, F32, F64, Vec2, Vec3, Vec4, Quat, Text, List, Struct, Entity,
}

/// <summary>One field of a struct of the game.</summary>
internal sealed class NetField
{
    public required FieldInfo Info { get; init; }
    public required string Name { get; init; }
    public required NetKind Kind { get; init; }
    public bool Snap { get; init; }
    /// <summary>Of a text or a list: how long it may be.</summary>
    public int Max { get; init; }
    /// <summary>Of a list: the kind of its items, their type, and their fields if they are structs.</summary>
    public NetKind ItemKind { get; init; }
    public Type? ItemType { get; init; }
    public NetFields? Item { get; init; }

    /// <summary>The most bytes a value has.</summary>
    public int MostBytes => Kind switch
    {
        NetKind.Text => 2 + 3 * Max,
        NetKind.List => 2 + Max * (Item?.MostBytes ?? Bytes(ItemKind)),
        _ => Bytes(Kind),
    };

    public static int Bytes(NetKind kind) => kind switch
    {
        NetKind.Bool or NetKind.I8 or NetKind.U8 => 1,
        NetKind.I16 or NetKind.U16 => 2,
        NetKind.I32 or NetKind.U32 or NetKind.F32 => 4,
        NetKind.I64 or NetKind.U64 or NetKind.F64 or NetKind.Vec2 or NetKind.Entity => 8,
        NetKind.Vec3 => 12,
        NetKind.Vec4 or NetKind.Quat => 16,
        _ => throw new InvalidOperationException($"{kind} has no fixed size."),
    };
}

/// <summary>The fields of a struct, and a slow codec by reflection for any of them (messages).</summary>
internal sealed class NetFields(Type type, NetField[] fields)
{
    public Type Type { get; } = type;
    public NetField[] All { get; } = fields;
    public int MostBytes { get; } = fields.Sum(field => field.MostBytes);

    public void Write(object value, NetWriter to)
    {
        foreach (var field in All)
        {
            var what = field.Info.GetValue(value);
            if (field.Kind == NetKind.Text)
            {
                var text = (string?)what ?? "";
                if (text.Length > field.Max)
                    throw new ArgumentException($"{Type.Name}.{field.Name} is {text.Length} characters long, [MaxLength] says {field.Max}.");
                to.Text(text);
            }
            else if (field.Kind == NetKind.List)
            {
                var list = (Array?)what ?? Array.CreateInstance(field.ItemType!, 0);
                if (list.Length > field.Max)
                    throw new ArgumentException($"{Type.Name}.{field.Name} has {list.Length} items, [MaxLength] says {field.Max}.");
                to.U16((ushort)list.Length);
                foreach (var item in list)
                    if (field.Item is { } fields) fields.Write(item!, to);
                    else Plain(field.ItemKind, item!, to);
            }
            else Plain(field.Kind, what!, to);
        }
    }

    public object Read(ref NetReader from)
    {
        var value = Activator.CreateInstance(Type)!;
        foreach (var field in All)
        {
            object what;
            if (field.Kind == NetKind.Text) what = from.Text();
            else if (field.Kind == NetKind.List)
            {
                var list = Array.CreateInstance(field.ItemType!, from.U16());
                for (var i = 0; i < list.Length; i++)
                    list.SetValue(field.Item is { } fields ? fields.Read(ref from) : Plain(field.ItemKind, field.ItemType!, ref from), i);
                what = list;
            }
            else what = Plain(field.Kind, field.Info.FieldType, ref from);
            field.Info.SetValue(value, what);
        }
        return value;
    }

    static void Plain(NetKind kind, object value, NetWriter to)
    {
        switch (kind)
        {
            case NetKind.Bool: to.U8((byte)((bool)value ? 1 : 0)); break;
            case NetKind.I8: to.U8((byte)(sbyte)value); break;
            case NetKind.U8: to.U8((byte)value); break;
            case NetKind.I16: to.U16((ushort)(short)value); break;
            case NetKind.U16: to.U16((ushort)value); break;
            case NetKind.I32: BinaryPrimitives.WriteInt32LittleEndian(to.Take(4), (int)value); break;
            case NetKind.U32: BinaryPrimitives.WriteUInt32LittleEndian(to.Take(4), (uint)value); break;
            case NetKind.I64: BinaryPrimitives.WriteInt64LittleEndian(to.Take(8), (long)value); break;
            case NetKind.U64: BinaryPrimitives.WriteUInt64LittleEndian(to.Take(8), (ulong)value); break;
            case NetKind.F32: BinaryPrimitives.WriteSingleLittleEndian(to.Take(4), (float)value); break;
            case NetKind.F64: BinaryPrimitives.WriteDoubleLittleEndian(to.Take(8), (double)value); break;
            case NetKind.Vec2: MemoryMarshal.Write(to.Take(8), (Vector2)value); break;
            case NetKind.Vec3: MemoryMarshal.Write(to.Take(12), (Vector3)value); break;
            case NetKind.Vec4: MemoryMarshal.Write(to.Take(16), value is Colour c ? new Vector4(c.R, c.G, c.B, c.A) : (Vector4)value); break;
            case NetKind.Quat: MemoryMarshal.Write(to.Take(16), (Quaternion)value); break;
            case NetKind.Entity: BinaryPrimitives.WriteUInt64LittleEndian(to.Take(8), ((NetEntity)value).Id); break;
            default: throw new InvalidOperationException($"{kind} is not a plain kind.");
        }
    }

    static object Plain(NetKind kind, Type type, ref NetReader from)
    {
        object value = kind switch
        {
            NetKind.Bool => from.Take(1)[0] != 0,
            NetKind.I8 => (sbyte)from.Take(1)[0],
            NetKind.U8 => from.Take(1)[0],
            NetKind.I16 => (short)from.U16(),
            NetKind.U16 => from.U16(),
            NetKind.I32 => BinaryPrimitives.ReadInt32LittleEndian(from.Take(4)),
            NetKind.U32 => BinaryPrimitives.ReadUInt32LittleEndian(from.Take(4)),
            NetKind.I64 => BinaryPrimitives.ReadInt64LittleEndian(from.Take(8)),
            NetKind.U64 => BinaryPrimitives.ReadUInt64LittleEndian(from.Take(8)),
            NetKind.F32 => BinaryPrimitives.ReadSingleLittleEndian(from.Take(4)),
            NetKind.F64 => BinaryPrimitives.ReadDoubleLittleEndian(from.Take(8)),
            NetKind.Vec2 => MemoryMarshal.Read<Vector2>(from.Take(8)),
            NetKind.Vec3 => MemoryMarshal.Read<Vector3>(from.Take(12)),
            NetKind.Vec4 => MemoryMarshal.Read<Vector4>(from.Take(16)),
            NetKind.Quat => MemoryMarshal.Read<Quaternion>(from.Take(16)),
            NetKind.Entity => new NetEntity(BinaryPrimitives.ReadUInt64LittleEndian(from.Take(8))),
            _ => throw new InvalidOperationException($"{kind} is not a plain kind."),
        };
        if (type.IsEnum) return Enum.ToObject(type, value);
        if (type == typeof(Colour) && value is Vector4 v) return new Colour(v.X, v.Y, v.Z, v.W);
        return value;
    }
}

internal sealed class NetWriter
{
    byte[] bytes = new byte[256];
    int used;

    public ReadOnlySpan<byte> Written => bytes.AsSpan(0, used);

    public Span<byte> Take(int count)
    {
        if (used + count > bytes.Length) Array.Resize(ref bytes, Math.Max(bytes.Length * 2, used + count));
        used += count;
        return bytes.AsSpan(used - count, count);
    }

    public void U8(byte value) => Take(1)[0] = value;

    public void U16(ushort value) => BinaryPrimitives.WriteUInt16LittleEndian(Take(2), value);

    public void Text(string text)
    {
        var length = Encoding.UTF8.GetByteCount(text);
        U16((ushort)length);
        Encoding.UTF8.GetBytes(text, Take(length));
    }

    /// <summary>A name in the description: at most 255 bytes.</summary>
    public void Name(string name)
    {
        var length = Encoding.UTF8.GetByteCount(name);
        if (length > 200) throw new InvalidOperationException($"The name {name} is too long for the network.");
        U8((byte)length);
        Encoding.UTF8.GetBytes(name, Take(length));
    }
}

internal ref struct NetReader(ReadOnlySpan<byte> bytes)
{
    ReadOnlySpan<byte> rest = bytes;

    public ReadOnlySpan<byte> Take(int count)
    {
        if (count > rest.Length) throw new InvalidOperationException("A message ends too early.");
        var taken = rest[..count];
        rest = rest[count..];
        return taken;
    }

    public ushort U16() => BinaryPrimitives.ReadUInt16LittleEndian(Take(2));

    public string Text() => Encoding.UTF8.GetString(Take(U16()));
}

/// <summary>The bytes of a flat struct, copied field by field between its memory and the packed form.</summary>
internal abstract class NetPacked(NetFields fields)
{
    public NetFields Fields { get; } = fields;
    /// <summary>Bytes of the packed form.</summary>
    public int Size => Fields.MostBytes;
}

internal sealed class NetPacked<T>(NetFields fields) : NetPacked(fields) where T : unmanaged
{
    /// <summary>Where each field is in the memory of a T, in the order of the packed form.</summary>
    (int At, int Size)[]? places;

    (int At, int Size)[] Places => places ??= [.. Fields.All.Select(one => (Offset(one), NetField.Bytes(one.Kind)))];

    public void Pack(in T value, Span<byte> to)
    {
        ref var memory = ref Unsafe.As<T, byte>(ref Unsafe.AsRef(in value));
        var at = 0;
        foreach (var (from, size) in Places)
        {
            MemoryMarshal.CreateSpan(ref Unsafe.Add(ref memory, from), size).CopyTo(to.Slice(at, size));
            at += size;
        }
    }

    public void Unpack(ReadOnlySpan<byte> from, ref T value)
    {
        ref var memory = ref Unsafe.As<T, byte>(ref value);
        var at = 0;
        foreach (var (into, size) in Places)
        {
            from.Slice(at, size).CopyTo(MemoryMarshal.CreateSpan(ref Unsafe.Add(ref memory, into), size));
            at += size;
        }
    }

    /// <summary>
    /// Where a field lies in memory: set it, and nothing else, to a value whose first byte is not 0, and look where
    /// that byte is. (The runtime keeps a struct as it likes; this asks it.)
    /// </summary>
    static int Offset(NetField field)
    {
        object box = default(T);
        var type = field.Info.FieldType;
        var bit = BitConverter.Int32BitsToSingle(1);
        object mark = field.Kind switch
        {
            NetKind.Bool => true,
            NetKind.F32 => bit,
            NetKind.F64 => BitConverter.Int64BitsToDouble(1),
            NetKind.Vec2 => new Vector2(bit),
            NetKind.Vec3 => new Vector3(bit),
            NetKind.Vec4 => type == typeof(Colour) ? new Colour(bit, bit, bit, bit) : new Vector4(bit),
            NetKind.Quat => new Quaternion(bit, bit, bit, bit),
            NetKind.Entity => new NetEntity(1),
            _ => type.IsEnum ? Enum.ToObject(type, 1) : Convert.ChangeType(1, type, System.Globalization.CultureInfo.InvariantCulture),
        };
        field.Info.SetValue(box, mark);
        var value = (T)box;
        var at = MemoryMarshal.AsBytes(new ReadOnlySpan<T>(in value)).IndexOfAnyExcept((byte)0);
        return at >= 0 ? at : throw new InvalidOperationException($"The field {typeof(T).Name}.{field.Name} was not found in memory.");
    }
}
