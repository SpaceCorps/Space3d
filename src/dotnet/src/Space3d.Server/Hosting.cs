using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Server;

/// <summary>
/// The C# side of the engine's server: the rooms of one game, and the functions the engine calls. A call never lets
/// an exception out; it returns its text instead, and the engine rebuilds the room.
/// </summary>
internal sealed unsafe class Hosting(NetProtocol protocol)
{
    /// <summary>Seconds a loop of the game may run in one call (a compiled game counts its loops).</summary>
    const int Seconds = 5;

    public NetProtocol Protocol { get; } = protocol;

    /// <summary>The modes of the game as the engine reads them, and their names; pinned while this object lives.</summary>
    readonly (ModeEntry[] Entries, byte[] Names) modes = Pinned(protocol.Modes);

    static (ModeEntry[], byte[]) Pinned(NetModeSpec[] modes)
    {
        var names = GC.AllocateArray<byte>(modes.Sum(mode => Encoding.UTF8.GetByteCount(mode.Name)), pinned: true);
        var entries = GC.AllocateArray<ModeEntry>(modes.Length, pinned: true);
        var at = 0;
        for (var i = 0; i < modes.Length; i++)
        {
            var length = Encoding.UTF8.GetBytes(modes[i].Name, names.AsSpan(at));
            entries[i] = new ModeEntry
            {
                Name = (byte*)Unsafe.AsPointer(ref names[at]),
                NameLength = (uint)length,
                Teams = (uint)modes[i].Teams,
                TeamSize = (uint)modes[i].TeamSize,
            };
            at += length;
        }
        return (entries, names);
    }

    /// <summary>Run the engine's server with these arguments; its exit code.</summary>
    public static int Run(Hosting? game, IEnumerable<string> arguments)
    {
        var args = Encoding.UTF8.GetBytes(string.Concat(arguments.Select(argument => argument + "\0")));
        if (game == null)
            fixed (byte* a = args)
                return Native.s3ds_run(null, a, (uint)args.Length);
        var handle = GCHandle.Alloc(game);
        try
        {
            fixed (byte* protocol = game.Protocol.Description, a = args)
            {
                var callbacks = CallbacksOf(GCHandle.ToIntPtr(handle), protocol, game.Protocol.Description.Length);
                return Native.s3ds_run(&callbacks, a, (uint)args.Length);
            }
        }
        finally
        {
            handle.Free();
        }
    }

    /// <summary>The functions of a game; <paramref name="context"/> is a <see cref="GCHandle"/> of its hosting.</summary>
    public static Callbacks CallbacksOf(nint context, byte* protocol, int length)
    {
        var entries = ((Hosting)GCHandle.FromIntPtr(context).Target!).modes.Entries;
        return new()
        {
            Size = (uint)sizeof(Callbacks),
            ProtocolLength = (uint)length,
            Protocol = protocol,
            Context = context,
            RoomNew = &RoomNew,
            RoomFree = &RoomFree,
            Start = &Start,
            Joined = &Joined,
            Left = &Left,
            Message = &Message,
            Tick = &Tick,
            Loaded = &Loaded,
            Movement = &Movement,
            Modes = (ModeEntry*)Unsafe.AsPointer(ref MemoryMarshal.GetArrayDataReference(entries)),
            ModeCount = (uint)entries.Length,
        };
    }

    static HostedRoom Of(nint room) => (HostedRoom)GCHandle.FromIntPtr(room).Target!;

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint RoomNew(nint context, RoomInfo* info, nint* room, byte* error, uint errorRoom)
    {
        try
        {
            var game = (Hosting)GCHandle.FromIntPtr(context).Target!;
            Guard.Begin(Seconds);
            var made = (NetRoom)Activator.CreateInstance(game.Protocol.Room)!;
            var hosted = new HostedRoom(made, game.Protocol);
            var mode = info->ModeLength == 0 ? "play" : Encoding.UTF8.GetString(info->Mode, (int)info->ModeLength);
            made.Attach(hosted, game.Protocol, info->Room, info->Seed, info->TickHz, mode, info->Lobby != 0);
            *room = GCHandle.ToIntPtr(GCHandle.Alloc(hosted));
            return 0;
        }
        catch (Exception thrown)
        {
            return Report(thrown, error, errorRoom);
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static void RoomFree(nint room) => GCHandle.FromIntPtr(room).Free();

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Start(nint room, nint ctx, uint tick, byte* error, uint errorRoom) =>
        Of(room).Call(ctx, tick, static (hosted, t) => hosted.Room.RunStart(t), error, errorRoom);

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Joined(nint room, nint ctx, ulong player, byte* name, uint nameLength, int team, double rating, byte* error, uint errorRoom)
    {
        var got = (who: new NetPlayer(player, Encoding.UTF8.GetString(name, (int)nameLength)), team, rating);
        return Of(room).Call(ctx, got,
            static (hosted, j) => hosted.Room.RunJoined(j.who, j.team, j.rating), error, errorRoom);
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Left(nint room, nint ctx, ulong player, byte* error, uint errorRoom) =>
        Of(room).Call(ctx, player, static (hosted, p) => hosted.Room.RunLeft(p), error, errorRoom);

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Message(nint room, nint ctx, ulong player, uint message, byte* bytes, uint length, byte* error, uint errorRoom)
    {
        var got = (player, message, bytes: new ReadOnlySpan<byte>(bytes, (int)length).ToArray());
        return Of(room).Call(ctx, got,
            static (hosted, m) => hosted.Room.RunMessage(m.player, hosted.Protocol.Messages[m.message], m.bytes),
            error, errorRoom);
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Tick(nint room, nint ctx, uint tick, byte* error, uint errorRoom) =>
        Of(room).Call(ctx, tick, static (hosted, t) => hosted.Room.RunTick(t), error, errorRoom);

    /// <summary>The answer of a load; <paramref name="found"/>: 0 a value, 1 nothing saved, 2 not read.</summary>
    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Loaded(nint room, nint ctx, ulong player, uint request, uint found, byte* value, uint length, byte* error, uint errorRoom)
    {
        var got = (request, value: found == 0 ? Encoding.UTF8.GetString(value, (int)length) : null, failed: found == 2);
        return Of(room).Call(ctx, got,
            static (hosted, a) => hosted.Room.RunLoaded(a.request, a.value, a.failed), error, errorRoom);
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    static uint Movement(nint context, uint movement, byte* input, uint inputLength, Pose* pose, byte* state, uint stateLength, float dt, byte* error, uint errorRoom)
    {
        try
        {
            var game = (Hosting)GCHandle.FromIntPtr(context).Target!;
            game.Protocol.Move(movement, new ReadOnlySpan<byte>(input, (int)inputLength), ref *pose,
                new Span<byte>(state, (int)stateLength), dt);
            return 0;
        }
        catch (Exception thrown)
        {
            return Report(thrown, error, errorRoom);
        }
    }

    /// <summary>Write what went wrong for the engine to log; its length, never 0.</summary>
    static uint Report(Exception thrown, byte* to, uint room) => NetProtocol.Report(thrown, new Span<byte>(to, (int)room));

    /// <summary>One room object, and the engine's context while the engine calls it.</summary>
    sealed class HostedRoom(NetRoom room, NetProtocol protocol) : RoomHost
    {
        nint context;
        int thread;

        public NetRoom Room { get; } = room;
        public NetProtocol Protocol { get; } = protocol;

        public override bool Running => context != 0 && thread == Environment.CurrentManagedThreadId;

        public uint Call<T>(nint ctx, T argument, System.Action<HostedRoom, T> what, byte* error, uint errorRoom)
        {
            context = ctx;
            thread = Environment.CurrentManagedThreadId;
            try
            {
                Guard.Begin(Seconds);
                what(this, argument);
                return 0;
            }
            catch (Exception thrown)
            {
                return Report(thrown, error, errorRoom);
            }
            finally
            {
                context = 0;
            }
        }

        public override ulong Spawn(string scene, in Pose pose, ulong owner, string name)
        {
            var look = Encoding.UTF8.GetBytes(scene);
            var called = Encoding.UTF8.GetBytes(name);
            var at = pose;
            fixed (byte* l = look, n = called)
                return Native.s3ds_spawn(context, l, (uint)look.Length, &at, owner, n, (uint)called.Length);
        }

        public override bool Despawn(ulong thing) => Native.s3ds_despawn(context, thing) != 0;

        public override bool Pose(ulong thing, out Pose pose)
        {
            var found = default(Pose);
            var there = Native.s3ds_pose(context, thing, &found) != 0;
            pose = found;
            return there;
        }

        public override bool SetPose(ulong thing, in Pose pose)
        {
            var at = pose;
            return Native.s3ds_set_pose(context, thing, &at) != 0;
        }

        public override bool State(ulong thing, int state, Span<byte> to)
        {
            fixed (byte* p = to) return Native.s3ds_state(context, thing, (uint)state, p, (uint)to.Length) != 0;
        }

        public override bool SetState(ulong thing, int state, ReadOnlySpan<byte> bytes)
        {
            fixed (byte* p = bytes) return Native.s3ds_set_state(context, thing, (uint)state, p, (uint)bytes.Length) != 0;
        }

        public override bool RemoveState(ulong thing, int state) => Native.s3ds_remove_state(context, thing, (uint)state) != 0;

        public override bool Input(ulong thing, Span<byte> to)
        {
            fixed (byte* p = to) return Native.s3ds_input(context, thing, p, (uint)to.Length) != 0;
        }

        public override bool Send(int message, ulong to, ulong except, ReadOnlySpan<byte> bytes)
        {
            fixed (byte* p = bytes) return Native.s3ds_send(context, (uint)message, to, except, p, (uint)bytes.Length) != 0;
        }

        public override bool Kick(ulong player, string reason)
        {
            var why = Encoding.UTF8.GetBytes(reason);
            fixed (byte* p = why) return Native.s3ds_kick(context, player, p, (uint)why.Length) != 0;
        }

        public override bool Load(ulong player, string key, uint request)
        {
            var bytes = Encoding.UTF8.GetBytes(key);
            fixed (byte* k = bytes) return Native.s3ds_load(context, player, k, (uint)bytes.Length, request) != 0;
        }

        public override bool Save(ulong player, string key, string value)
        {
            var name = Encoding.UTF8.GetBytes(key);
            var text = Encoding.UTF8.GetBytes(value);
            fixed (byte* k = name, v = text)
                return Native.s3ds_save(context, player, k, (uint)name.Length, v, (uint)text.Length) != 0;
        }

        public override bool SubmitScore(ulong player, string board, long score)
        {
            var name = Encoding.UTF8.GetBytes(board);
            fixed (byte* b = name) return Native.s3ds_submit_score(context, player, b, (uint)name.Length, score) != 0;
        }

        public override bool EndMatch(ReadOnlySpan<MatchPlayer> players, int winningTeam)
        {
            fixed (MatchPlayer* p = players) return Native.s3ds_end_match(context, p, (uint)players.Length, winningTeam) != 0;
        }

        public override void Close(string why)
        {
            var bytes = Encoding.UTF8.GetBytes(why);
            fixed (byte* p = bytes) Native.s3ds_close(context, p, (uint)bytes.Length);
        }

        public override bool IsOpen() => Native.s3ds_is_open(context) != 0;

        public override void SetOpen(bool open) => Native.s3ds_set_open(context, open ? 1u : 0);
    }
}
