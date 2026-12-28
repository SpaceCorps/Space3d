using System.Diagnostics.CodeAnalysis;
using System.Reflection;
using System.Runtime.CompilerServices;

namespace Space3d;

/// <summary>
/// A mode of a game. <paramref name="Teams"/> 0: its players are on no team, and <paramref name="TeamSize"/> is how
/// many a room takes.
/// </summary>
internal readonly record struct NetModeSpec(string Name, int Teams, int TeamSize);

/// <summary>
/// The protocol of a game, read from its dll: the input, the replicated structs, the messages and the movement
/// functions, in one order on every runtime. Server and client build it from the same dll, and the engine registers
/// each thing under a hash of its layout (src/crates/space3d-dotnet-schema), so two different builds of a game do not
/// talk to each other.
/// </summary>
// A game's dll is never trimmed, so what is asked of its types at run time is there.
[UnconditionalSuppressMessage("Trimming", "IL2065"), UnconditionalSuppressMessage("Trimming", "IL2071")]
[UnconditionalSuppressMessage("Trimming", "IL2076")]
internal sealed class NetProtocol
{
    public const int MostStates = 24, MostMessages = 32, MostMovements = 8;
    public const int MostInputBytes = 64, MostStateBytes = 256, MostMessageBytes = 4096;

    /// <summary>The room class; its name is the name of the game.</summary>
    public required Type Room { get; init; }
    /// <summary>Null if the game has no input.</summary>
    public required NetPacked? Input { get; init; }
    public required NetState[] States { get; init; }
    public required NetMessageType[] Messages { get; init; }
    public required NetMovement[] Movements { get; init; }
    /// <summary>What the engine reads.</summary>
    public byte[] Description { get; private set; } = [];
    /// <summary>The <see cref="NetModeAttribute"/>s of the room; the server library gets them beside the description.</summary>
    public NetModeSpec[] Modes { get; private set; } = [];

    static readonly ConditionalWeakTable<Assembly, NetProtocol> read = new();

    /// <summary>The protocol of the game in <paramref name="game"/>.</summary>
    public static NetProtocol Of(Assembly game) => read.GetValue(game, Read);

    /// <summary>The same for a multiplayer game, which has a <see cref="NetRoom"/>; null for the others.</summary>
    public static NetProtocol? IfAny(Assembly game) =>
        game.GetTypes().Any(type => type.IsSubclassOf(typeof(NetRoom)) && !type.IsAbstract) ? Of(game) : null;

    /// <summary>
    /// Run a movement function on packed bytes, as the server does for every player's thing, and a player's client
    /// for its own.
    /// </summary>
    public void Move(uint movement, ReadOnlySpan<byte> input, ref Pose pose, Span<byte> state, float dt)
    {
        Guard.Begin(5);
        Movements[movement].Run(input, ref pose, state, dt);
    }

    /// <summary>
    /// Write what a function of the game threw, for the engine to log; its length, never 0. It runs where an
    /// exception would end the program, so it throws none: not even when the game's own exception does that when it
    /// is asked for its text.
    /// </summary>
    public static uint Report(Exception thrown, Span<byte> to)
    {
        if (thrown is TargetInvocationException { InnerException: { } inner }) thrown = inner;
        string? said = null;
        try { said = thrown.ToString(); }
        catch (Exception) { }
        // Nothing would be 0, which says that all went well.
        if (string.IsNullOrEmpty(said)) said = $"{thrown.GetType()}, which does not say what happened";
        var text = System.Text.Encoding.UTF8.GetBytes(said);
        var length = Math.Min(text.Length, to.Length);
        text.AsSpan(0, length).CopyTo(to);
        return (uint)length;
    }

    public NetState State(Type type) =>
        States.FirstOrDefault(state => state.Type == type)
        ?? throw new InvalidOperationException($"{type.Name} is not marked [Replicated].");

    public NetMessageType Message(Type type) =>
        Messages.FirstOrDefault(message => message.Type == type)
        ?? throw new InvalidOperationException($"{type.Name} is not marked [NetMessage].");

    static NetProtocol Read(Assembly game)
    {
        var types = game.GetTypes().OrderBy(type => type.FullName, StringComparer.Ordinal).ToArray();
        var rooms = types.Where(type => type.IsSubclassOf(typeof(NetRoom)) && !type.IsAbstract).ToArray();
        if (rooms.Length != 1)
            throw new InvalidOperationException(rooms.Length == 0
                ? "A multiplayer game has a class that derives from NetRoom; this one has none."
                : $"A multiplayer game has one NetRoom; this one has {string.Join(" and ", rooms.Select(room => room.Name))}.");
        var room = rooms[0];
        if (room.ContainsGenericParameters || room.GetConstructor(Type.EmptyTypes) == null)
            throw new InvalidOperationException($"{room.Name} needs to be constructed without arguments.");
        if (System.Text.Encoding.UTF8.GetByteCount(room.Name) > 32)
            throw new InvalidOperationException($"The name {room.Name} is longer than 32 bytes.");

        var inputs = Marked<NetInputAttribute>(types);
        if (inputs.Length > 1)
            throw new InvalidOperationException($"A game has one [NetInput]; this one has {string.Join(" and ", inputs.Select(input => input.Name))}.");
        var input = inputs.Length == 0 ? null : Packed(inputs[0], "the input", MostInputBytes);

        var states = Marked<ReplicatedAttribute>(types);
        if (states.Length > MostStates) throw new InvalidOperationException($"A game has at most {MostStates} [Replicated] structs.");
        var state = states.Select((type, index) => new NetState
        {
            Index = index,
            Type = type,
            OwnerOnly = type.GetCustomAttribute<ReplicatedAttribute>()!.OwnerOnly,
            Packed = Packed(type, "a replicated struct", MostStateBytes),
        }).ToArray();

        var messages = Marked<NetMessageAttribute>(types);
        if (messages.Length > MostMessages) throw new InvalidOperationException($"A game has at most {MostMessages} messages.");
        var message = messages.Select((type, index) =>
        {
            var about = type.GetCustomAttribute<NetMessageAttribute>()!;
            var fields = Fields(type, "a message", variable: true);
            if (fields.MostBytes > MostMessageBytes)
                throw new InvalidOperationException($"A {type.Name} can have {fields.MostBytes} bytes, the limit is {MostMessageBytes}: lower its [MaxLength]s.");
            if (about.By is < SentBy.Client or > SentBy.Both)
                throw new InvalidOperationException($"[NetMessage] of {type.Name} names no sender.");
            return new NetMessageType { Index = index, Type = type, By = about.By, Reliable = about.Reliable, Fields = fields };
        }).ToArray();

        var methods = types
            .SelectMany(type => type.GetMethods(BindingFlags.Static | BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly))
            .Where(method => method.IsDefined(typeof(MovementAttribute)))
            .OrderBy(method => $"{method.DeclaringType!.FullName}.{method.Name}", StringComparer.Ordinal)
            .ToArray();
        if (methods.Length > MostMovements) throw new InvalidOperationException($"A game has at most {MostMovements} [Movement]s.");
        var movements = methods.Select(method => Movement(method, input, state)).ToArray();
        if (movements.GroupBy(movement => movement.State).FirstOrDefault(group => group.Count() > 1) is { } twice)
            throw new InvalidOperationException(
                $"Two [Movement]s move {(twice.Key < 0 ? "no struct" : state[twice.Key].Type.Name)}: {string.Join(" and ", twice.Select(m => m.Name))}.");
        if (movements.Length > 1 && movements.Any(movement => movement.State < 0))
            throw new InvalidOperationException("A [Movement] without a replicated struct has to be the only one.");

        var protocol = new NetProtocol { Room = room, Input = input, States = state, Messages = message, Movements = movements };
        protocol.Description = protocol.Describe();
        protocol.Modes = ModesOf(room);
        return protocol;
    }

    /// <summary>The most players of a room.</summary>
    public const int MostPlayers = 1024;

    /// <summary>Whether a mode may be named so, as the player service takes it.</summary>
    public static bool IsModeName(string? mode) =>
        mode is { Length: >= 1 and <= 32 } && mode.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '.' or '-');

    static NetModeSpec[] ModesOf(Type room)
    {
        var modes = room.GetCustomAttributes<NetModeAttribute>().Select(about =>
        {
            var name = $"[NetMode(\"{about.Mode}\")] of {room.Name}";
            if (!IsModeName(about.Mode))
                throw new InvalidOperationException($"{name}: a mode is named with 1 to 32 of A-Z a-z 0-9 _ . -");
            var (players, teams, size) = (about.Players, about.Teams, about.TeamSize);
            if (players < 0 || teams < 0 || size < 0)
                throw new InvalidOperationException($"{name}: Players, Teams and TeamSize are not negative.");
            if (players > 0 && (teams > 0 || size > 0))
                throw new InvalidOperationException($"{name} has both Players and teams: give Players, or Teams and TeamSize.");
            if ((teams > 0) != (size > 0))
                throw new InvalidOperationException($"{name}: Teams and TeamSize go together.");
            if (teams == 0) size = players > 0 ? players : 16;
            if ((long)Math.Max(teams, 1) * size > MostPlayers)
                throw new InvalidOperationException($"{name}: a room takes at most {MostPlayers} players.");
            return new NetModeSpec(about.Mode, teams, size);
        }).ToArray();
        if (modes.GroupBy(mode => mode.Name).FirstOrDefault(group => group.Count() > 1) is { } twice)
            throw new InvalidOperationException($"{room.Name} has two [NetMode(\"{twice.Key}\")].");
        return modes;
    }

    static Type[] Marked<T>(Type[] types) where T : Attribute
    {
        var marked = types.Where(type => type.IsDefined(typeof(T), false)).ToArray();
        if (marked.FirstOrDefault(type => !type.IsValueType || type.IsEnum || type.ContainsGenericParameters) is { } wrong)
            throw new InvalidOperationException($"{wrong.Name} has to be a struct, and not a generic one.");
        return marked;
    }

    static NetPacked Packed(Type type, string what, int most)
    {
        var fields = Fields(type, what, variable: false);
        if (fields.MostBytes > most)
            throw new InvalidOperationException($"{type.Name} has {fields.MostBytes} bytes, {what} has at most {most}.");
        return (NetPacked)Activator.CreateInstance(typeof(NetPacked<>).MakeGenericType(type), fields)!;
    }

    /// <summary>The fields of a struct, by name. <paramref name="variable"/>: strings and arrays are allowed.</summary>
    static NetFields Fields(Type type, string what, bool variable)
    {
        var found = type.GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            .Select(info => (Info: info, Name: Plain(info.Name)))
            .OrderBy(field => field.Name, StringComparer.Ordinal)
            .Select(field => Field(type, field.Info, field.Name, what, variable))
            .ToArray();
        if (found.Length > 64) throw new InvalidOperationException($"{type.Name} has more than 64 fields.");
        return new NetFields(type, found);
    }

    /// <summary>The name of a field as the game wrote it: not that of the field behind a property.</summary>
    static string Plain(string name)
    {
        var end = name.IndexOf('>');
        return name.StartsWith('<') && end > 1 ? name[1..end] : name;
    }

    static NetField Field(Type owner, FieldInfo info, string name, string what, bool variable)
    {
        var type = info.FieldType;
        var snap = Of<SnapAttribute>(owner, info, name) != null;
        if (Kind(type) is { } kind) return new NetField { Info = info, Name = name, Kind = kind, Snap = snap };
        if (variable && type == typeof(string))
            return new NetField { Info = info, Name = name, Kind = NetKind.Text, Max = Length(owner, info, name) };
        if (variable && type.IsSZArray)
        {
            var item = type.GetElementType()!;
            var max = Length(owner, info, name);
            if (Kind(item) is { } plain)
                return new NetField { Info = info, Name = name, Kind = NetKind.List, Max = max, ItemKind = plain, ItemType = item };
            if (item.IsValueType && !item.IsPrimitive)
                return new NetField
                {
                    Info = info, Name = name, Kind = NetKind.List, Max = max, ItemKind = NetKind.Struct, ItemType = item,
                    Item = Fields(item, "an item of a list", variable: false),
                };
        }
        var allowed = variable ? "strings and arrays of them (with [MaxLength])" : "not strings or arrays: send those in a message";
        throw new InvalidOperationException(
            $"{owner.Name}.{name} is a {type.Name}. {char.ToUpperInvariant(what[0])}{what[1..]} holds numbers, bools, enums, vectors, quaternions, colours and NetEntity, {allowed}.");
    }

    static NetKind? Kind(Type type) => Type.GetTypeCode(type) switch
    {
        TypeCode.Boolean => NetKind.Bool,
        TypeCode.SByte => NetKind.I8,
        TypeCode.Byte => NetKind.U8,
        TypeCode.Int16 => NetKind.I16,
        TypeCode.UInt16 => NetKind.U16,
        TypeCode.Int32 => NetKind.I32,
        TypeCode.UInt32 => NetKind.U32,
        TypeCode.Int64 => NetKind.I64,
        TypeCode.UInt64 => NetKind.U64,
        TypeCode.Single => NetKind.F32,
        TypeCode.Double => NetKind.F64,
        _ when type == typeof(System.Numerics.Vector2) => NetKind.Vec2,
        _ when type == typeof(System.Numerics.Vector3) => NetKind.Vec3,
        _ when type == typeof(System.Numerics.Vector4) || type == typeof(Colour) => NetKind.Vec4,
        _ when type == typeof(System.Numerics.Quaternion) => NetKind.Quat,
        _ when type == typeof(NetEntity) => NetKind.Entity,
        _ => null,
    };

    /// <summary>An attribute of a field, of the property it is behind, or of the parameter of a record.</summary>
    static T? Of<T>(Type owner, FieldInfo field, string name) where T : Attribute
    {
        const BindingFlags Any = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        return field.GetCustomAttribute<T>()
            ?? owner.GetProperty(name, Any)?.GetCustomAttribute<T>()
            ?? owner.GetConstructors(Any)
                .SelectMany(constructor => constructor.GetParameters())
                .Where(parameter => parameter.Name == name)
                .Select(parameter => parameter.GetCustomAttribute<T>())
                .FirstOrDefault(attribute => attribute != null);
    }

    static int Length(Type owner, FieldInfo field, string name)
    {
        var length = Of<MaxLengthAttribute>(owner, field, name)?.Length
            ?? throw new InvalidOperationException($"{owner.Name}.{name} needs [MaxLength(n)]: how long it may be.");
        return length is >= 0 and <= ushort.MaxValue
            ? length
            : throw new InvalidOperationException($"[MaxLength] of {owner.Name}.{name} is out of range.");
    }

    static NetMovement Movement(MethodInfo method, NetPacked? input, NetState[] states)
    {
        var name = $"{method.DeclaringType!.FullName}.{method.Name}";
        var parameters = method.GetParameters();
        var shape = $"[Movement] {method.DeclaringType.Name}.{method.Name} has to be: static void {method.Name}(in "
            + $"{input?.Fields.Type.Name ?? "YourInput"} input, ref Pose pose, ref YourState state, float dt), where the state may be left out.";
        if (input == null) throw new InvalidOperationException($"[Movement] {method.Name} needs an input: mark a struct with [NetInput].");
        if (!method.IsStatic || method.IsGenericMethod || method.ReturnType != typeof(void) || parameters.Length is < 3 or > 4
            || parameters[0].ParameterType != input.Fields.Type.MakeByRefType() || !parameters[0].IsIn
            || parameters[1].ParameterType != typeof(Pose).MakeByRefType() || parameters[1].IsIn || parameters[1].IsOut
            || parameters[^1].ParameterType != typeof(float))
            throw new InvalidOperationException(shape);
        if (parameters.Length == 3)
            return (NetMovement)Activator.CreateInstance(
                typeof(NetMovement<>).MakeGenericType(input.Fields.Type), name, method, input)!;
        var moved = parameters[2];
        if (!moved.ParameterType.IsByRef || moved.IsIn || moved.IsOut) throw new InvalidOperationException(shape);
        var state = states.FirstOrDefault(s => s.Type.MakeByRefType() == moved.ParameterType)
            ?? throw new InvalidOperationException($"{moved.ParameterType.GetElementType()!.Name} of {method.Name} is not marked [Replicated].");
        return (NetMovement)Activator.CreateInstance(
            typeof(NetMovement<,>).MakeGenericType(input.Fields.Type, state.Type), name, method, input, state.Packed, state.Index)!;
    }

    /// <summary>The bytes that <c>Protocol::parse</c> of the engine reads.</summary>
    byte[] Describe()
    {
        var to = new NetWriter();
        "S3NP"u8.CopyTo(to.Take(4));
        to.U8(1);
        to.Name(Room.Name);
        Layout(to, Input?.Fields);
        to.U8((byte)States.Length);
        foreach (var state in States)
        {
            to.Name(state.Type.FullName!);
            to.U8((byte)(state.OwnerOnly ? 1 : 0));
            Layout(to, state.Packed.Fields);
        }
        to.U8((byte)Messages.Length);
        foreach (var message in Messages)
        {
            to.Name(message.Type.FullName!);
            to.U8((byte)message.By);
            to.U8((byte)(message.Reliable ? 1 : 0));
            Layout(to, message.Fields);
        }
        to.U8((byte)Movements.Length);
        foreach (var movement in Movements)
        {
            to.Name(movement.Name);
            to.U8((byte)(movement.State < 0 ? 255 : movement.State));
        }
        return to.Written.ToArray();
    }

    static void Layout(NetWriter to, NetFields? fields)
    {
        to.U8((byte)(fields?.All.Length ?? 0));
        foreach (var field in fields?.All ?? [])
        {
            to.Name(field.Name);
            to.U8((byte)field.Kind);
            to.U8((byte)(field.Snap ? 1 : 0));
            if (field.Kind == NetKind.Text) to.U16((ushort)field.Max);
            if (field.Kind != NetKind.List) continue;
            to.U16((ushort)field.Max);
            to.U8((byte)field.ItemKind);
            if (field.Item is { } item) Layout(to, item);
        }
    }
}

/// <summary>A replicated struct.</summary>
internal sealed class NetState
{
    public required int Index { get; init; }
    public required Type Type { get; init; }
    public required bool OwnerOnly { get; init; }
    public required NetPacked Packed { get; init; }
}

/// <summary>A message.</summary>
internal sealed class NetMessageType
{
    public required int Index { get; init; }
    public required Type Type { get; init; }
    public required SentBy By { get; init; }
    public required bool Reliable { get; init; }
    public required NetFields Fields { get; init; }

    /// <summary>The bytes of a message; entities in it are those of the side that writes it.</summary>
    public byte[] Encode(object message)
    {
        var to = new NetWriter();
        Fields.Write(message, to);
        return to.Written.ToArray();
    }

    public object Decode(ReadOnlySpan<byte> bytes)
    {
        var from = new NetReader(bytes);
        return Fields.Read(ref from);
    }
}

internal delegate void Move<TInput>(in TInput input, ref Pose pose, float dt);

internal delegate void Move<TInput, TState>(in TInput input, ref Pose pose, ref TState state, float dt);

/// <summary>A <see cref="MovementAttribute"/> function, called with packed bytes.</summary>
internal abstract class NetMovement(string name, int state)
{
    public string Name { get; } = name;
    /// <summary>The replicated struct it moves, or -1.</summary>
    public int State { get; } = state;

    public abstract void Run(ReadOnlySpan<byte> input, ref Pose pose, Span<byte> moved, float dt);
}

internal sealed class NetMovement<TInput>(string name, MethodInfo method, NetPacked<TInput> inputs)
    : NetMovement(name, -1) where TInput : unmanaged
{
    readonly Move<TInput> move = method.CreateDelegate<Move<TInput>>();

    public override void Run(ReadOnlySpan<byte> input, ref Pose pose, Span<byte> moved, float dt)
    {
        TInput pressed = default;
        inputs.Unpack(input, ref pressed);
        move(in pressed, ref pose, dt);
    }
}

internal sealed class NetMovement<TInput, TState>(string name, MethodInfo method, NetPacked<TInput> inputs, NetPacked<TState> states, int state)
    : NetMovement(name, state) where TInput : unmanaged where TState : unmanaged
{
    readonly Move<TInput, TState> move = method.CreateDelegate<Move<TInput, TState>>();

    public override void Run(ReadOnlySpan<byte> input, ref Pose pose, Span<byte> moved, float dt)
    {
        TInput pressed = default;
        inputs.Unpack(input, ref pressed);
        TState value = default;
        states.Unpack(moved, ref value);
        move(in pressed, ref pose, ref value, dt);
        states.Pack(in value, moved);
    }
}
