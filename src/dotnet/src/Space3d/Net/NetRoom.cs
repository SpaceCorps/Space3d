using System.Numerics;
using System.Runtime.InteropServices;

namespace Space3d;

/// <summary>
/// The rules of one room of a multiplayer game, run by the server: who is in it, the things in it, the messages.
/// A game has one class that derives from this; each room has its own object, and rooms run at the same time, so
/// keep what belongs to a room in its fields, not in statics.
/// <para>
/// What the server changes (things, their <see cref="ReplicatedAttribute"/> structs) reaches the players by itself.
/// Each player's thing moves by the game's <see cref="MovementAttribute"/> function and their
/// <see cref="NetInputAttribute"/>, at once on their own screen.
/// </para>
/// <para>
/// The methods below work only inside Start, Joined, Left, Tick, the handlers of <see cref="On{T}"/> and the answers
/// of <see cref="Load"/>.
/// </para>
/// </summary>
public abstract class NetRoom
{
    readonly List<NetPlayer> players = [];
    readonly Dictionary<Type, System.Action<NetPlayer, object>> handlers = [];
    /// <summary>The loads that wait for their answer, by their number.</summary>
    readonly Dictionary<uint, (ulong Player, System.Action<string?> Loaded, System.Action? Failed)> loads = [];
    /// <summary>
    /// The team and the rating that each player came with, also of those who left: a match's results may name them.
    /// </summary>
    readonly Dictionary<ulong, (int Team, double Rating)> standings = [];
    /// <summary>The rating of a player whom the player service does not know, as of a new account.</summary>
    const double Unrated = 1500;
    bool ended, closed;
    uint requests;
    RoomHost? host;
    NetProtocol? protocol;
    Random32 random = new(1);

    // ---- what a game overrides ------------------------------------------------------------

    /// <summary>The room is new: make what is in it from the start.</summary>
    public virtual void Start() { }

    /// <summary>A player came. Give them a thing to control, if the game has one for each.</summary>
    public virtual void Joined(NetPlayer player) { }

    /// <summary>
    /// A player left, also when the room closes or the server stops (not when it is killed or crashes). The things
    /// they control are removed after this.
    /// </summary>
    public virtual void Left(NetPlayer player) { }

    /// <summary>Once per tick, after the movement of everyone.</summary>
    public virtual void Tick() { }

    // ---- the room -------------------------------------------------------------------------

    /// <summary>Who is in the room.</summary>
    public IReadOnlyList<NetPlayer> Players => players;

    /// <summary>The number of this room.</summary>
    public ulong Id { get; private set; }

    /// <summary>The mode of this room: one of the game's <see cref="NetModeAttribute"/>s, or "play".</summary>
    public string Mode { get; private set; } = "play";

    /// <summary>
    /// Whether this is the room of a lobby (<see cref="Net.Host"/> and <see cref="Net.Join"/>), where players who have its
    /// code gathered. Its players are on no team, and <see cref="EndMatch"/> changes no rating there, since anyone can
    /// fill a lobby with accounts of their own.
    /// </summary>
    public bool FromLobby { get; private set; }

    /// <summary>The server's tick.</summary>
    public uint Ticks { get; private set; }

    /// <summary>Seconds between two ticks.</summary>
    public float Step { get; private set; }

    /// <summary>A random number from 0 up to, not including, 1 times the range: from <paramref name="from"/> to <paramref name="to"/>.</summary>
    public float Range(float from, float to) => random.Range(from, to);

    /// <summary>A random whole number from 0 up to, not including, <paramref name="count"/>.</summary>
    public int Below(int count) => random.Below(count);

    // ---- things ---------------------------------------------------------------------------

    /// <summary>
    /// Make a thing drawn as <paramref name="scene"/> (a file of the game). <paramref name="owner"/> controls it, and
    /// its movement follows their input. Its <paramref name="name"/> is the owner's unless you give one; of a long
    /// one the first 128 bytes stay.
    /// </summary>
    public NetEntity Spawn(string scene, Vector3 at, NetPlayer? owner = null, string? name = null) =>
        Spawn(scene, new Pose(at), owner, name);

    public NetEntity Spawn(string scene, Pose pose, NetPlayer? owner = null, string? name = null)
    {
        var made = Host.Spawn(scene, in pose, owner?.Id ?? 0, name ?? owner?.Name ?? "");
        return made != 0
            ? new NetEntity(made)
            : throw new ArgumentException($"{scene} was not spawned: its path is at most 128 bytes, and the pose has finite numbers.");
    }

    /// <summary>Remove a thing. Nothing happens if it went already.</summary>
    public void Despawn(NetEntity thing) => Host.Despawn(thing.Id);

    public bool Exists(NetEntity thing) => Host.Pose(thing.Id, out _);

    public Pose PoseOf(NetEntity thing) => Host.Pose(thing.Id, out var pose) ? pose : throw Gone(thing);

    public void SetPose(NetEntity thing, Pose pose)
    {
        if (Host.SetPose(thing.Id, in pose)) return;
        if (!Exists(thing)) throw Gone(thing);
        throw new ArgumentException("A pose has finite numbers.");
    }

    /// <summary>Put a <see cref="ReplicatedAttribute"/> struct on a thing, or change it.</summary>
    public void Set<T>(NetEntity thing, in T value) where T : unmanaged
    {
        var (state, packed) = State<T>();
        Span<byte> bytes = stackalloc byte[packed.Size];
        packed.Pack(in value, bytes);
        if (!Host.SetState(thing.Id, state, bytes)) throw Gone(thing);
    }

    /// <summary>The <see cref="ReplicatedAttribute"/> struct of a thing.</summary>
    public T Get<T>(NetEntity thing) where T : unmanaged =>
        TryGet<T>(thing, out var value) ? value : throw new InvalidOperationException($"The thing {thing.Id} has no {typeof(T).Name}.");

    public bool TryGet<T>(NetEntity thing, out T value) where T : unmanaged
    {
        var (state, packed) = State<T>();
        Span<byte> bytes = stackalloc byte[packed.Size];
        value = default;
        if (!Host.State(thing.Id, state, bytes)) return false;
        packed.Unpack(bytes, ref value);
        return true;
    }

    public void Remove<T>(NetEntity thing) where T : unmanaged => Host.RemoveState(thing.Id, State<T>().Index);

    /// <summary>
    /// What the player who controls a thing holds down in this tick. False for a thing that nobody controls, and
    /// until their first input came.
    /// </summary>
    public bool TryGetInput<T>(NetEntity thing, out T input) where T : unmanaged
    {
        var packed = Protocol.Input as NetPacked<T>
            ?? throw new InvalidOperationException($"{typeof(T).Name} is not the [NetInput] of the game.");
        Span<byte> bytes = stackalloc byte[packed.Size];
        input = default;
        if (!Host.Input(thing.Id, bytes)) return false;
        packed.Unpack(bytes, ref input);
        return true;
    }

    // ---- players and messages -------------------------------------------------------------

    /// <summary>Call <paramref name="handler"/> with each message of this type that a player sends.</summary>
    protected void On<T>(System.Action<NetPlayer, T> handler) where T : struct
    {
        if (typeof(T).GetCustomAttributes(typeof(NetMessageAttribute), false) is not [NetMessageAttribute { By: not SentBy.Server }])
            throw new InvalidOperationException($"{typeof(T).Name} is not a [NetMessage] that a client sends.");
        System.Action<NetPlayer, object> typed = (player, message) => handler(player, (T)message);
        handlers[typeof(T)] = handlers.TryGetValue(typeof(T), out var before) ? before + typed : typed;
    }

    public void Send<T>(NetPlayer to, in T message) where T : struct => Send(to.Id, 0, message);

    public void SendAll<T>(in T message, NetPlayer? except = null) where T : struct => Send(0, except?.Id ?? 0, message);

    /// <summary>
    /// Disconnect a player, with a reason that they are told. Their client does not come back by itself, but their game
    /// may ask to: to keep them out, remember their <see cref="NetPlayer.Id"/> and kick them again when they join.
    /// </summary>
    public void Kick(NetPlayer player, string reason) => Host.Kick(player.Id, reason);

    void Send<T>(ulong to, ulong except, in T message) where T : struct
    {
        var kind = Protocol.Message(typeof(T));
        if (kind.By == SentBy.Client)
            throw new InvalidOperationException($"{typeof(T).Name} is sent by clients only: see its [NetMessage].");
        if (!Host.Send(kind.Index, to, except, kind.Encode(message)))
            throw new InvalidOperationException($"{typeof(T).Name} was not sent.");
    }

    // ---- saved data ------------------------------------------------------------------------

    /// <summary>
    /// Read what is saved for a player under <paramref name="key"/> (1 to 64 of <c>A-Z a-z 0-9 _ . -</c>), by this
    /// room or by the player's own <see cref="Net.Save"/>. <paramref name="loaded"/> gets it in a later tick, null
    /// when nothing is saved; <paramref name="failed"/> is called instead when it cannot be read, which says nothing
    /// of what is saved. Neither is called for a player who has left, and none is asked for one.
    /// </summary>
    public void Load(NetPlayer player, string key, System.Action<string?> loaded, System.Action? failed = null)
    {
        ArgumentNullException.ThrowIfNull(loaded);
        SavedData.CheckKey(key);
        var server = Host;
        if (players.FindIndex(one => one.Id == player.Id) < 0) return;
        var request = ++requests;
        if (!server.Load(player.Id, key, request))
            throw new InvalidOperationException($"\"{key}\" was not loaded.");
        loads[request] = (player.Id, loaded, failed);
    }

    /// <summary>
    /// Keep <paramref name="value"/>, text of at most 16 KiB, for a player under <paramref name="key"/>; in
    /// <see cref="Left"/> too. It goes to the server's player service after this tick, so a <see cref="Load"/> right
    /// after may still give what was there before: keep your own copy in the room.
    /// </summary>
    public void Save(NetPlayer player, string key, string value)
    {
        SavedData.CheckKey(key);
        SavedData.CheckValue(value);
        if (!Host.Save(player.Id, key, value))
            throw new InvalidOperationException($"\"{key}\" was not saved.");
    }

    // ---- results and leaderboards ----------------------------------------------------------

    /// <summary>
    /// Put a player's score on the leaderboard <paramref name="board"/>, which is named as a key of saved data is (1 to
    /// 64 of <c>A-Z a-z 0-9 _ . -</c>). A board keeps each player's highest score, so only one that is higher than those
    /// the room submitted for them before goes to the server's player service, after this tick. Each such one is a write
    /// of its database: submit when a round ends or a player leaves, not each time a score goes up. Players read it with
    /// <see cref="Net.Leaderboard"/> and <see cref="Net.MyScore"/>. Only a room writes scores: a player's game cannot.
    /// </summary>
    public void SubmitScore(NetPlayer player, string board, long score)
    {
        SavedData.CheckKey(board);
        if (!Host.SubmitScore(player.Id, board, score))
            throw new InvalidOperationException($"The score for \"{board}\" was not submitted.");
    }

    /// <summary>
    /// The match of this room is over. The server's player service records <paramref name="results"/> after this tick and
    /// rates the players with accounts by them (Elo), but not in a lobby's room (<see cref="FromLobby"/>). Name everyone
    /// who played, also those who have left: one whom the results do not name keeps their rating, so leaving would save
    /// them from a loss. The players of <paramref name="winningTeam"/> win. Without a winning team (-1, or one that no
    /// player of the results is on), the players with <see cref="NetResult.Place"/> 1 who are on no team win, and several
    /// of them draw with each other; if there is none, it is a draw. The room takes no new players from then on, and
    /// those in it stay until <see cref="Close"/> or until they leave. A room ends one match: a second call does nothing,
    /// and is logged. For rounds in one room use <see cref="SubmitScore"/>. A room that closes, by <see cref="Close"/> or
    /// because the server stops, takes no result once it has sent its players away, so none from the <see cref="Left"/>
    /// calls that follow: end the match before, or in the same tick.
    /// </summary>
    public void EndMatch(NetResult[] results, int winningTeam = -1)
    {
        ArgumentNullException.ThrowIfNull(results);
        if (winningTeam is < -1 or > ushort.MaxValue)
            throw new ArgumentException($"A winning team is a team from 0 to {ushort.MaxValue}, or -1 for none: not {winningTeam}.");
        var server = Host;
        if (ended)
        {
            Log.Warn("NetRoom.EndMatch was called again: a room ends one match.");
            return;
        }
        var lines = new MatchPlayer[results.Length];
        var named = new HashSet<ulong>();
        var teamed = false;
        for (var i = 0; i < results.Length; i++)
        {
            var (player, score, place) = results[i];
            if (player.Id == 0 || !named.Add(player.Id))
                throw new ArgumentException($"Each result is of another player: {player} is none, or is there twice.");
            if (place is < 0 or > ushort.MaxValue)
                throw new ArgumentException($"A place is from 1 (the winner) to {ushort.MaxValue}, or 0 for none: not {place}.");
            var team = TeamOf(player);
            teamed |= team == winningTeam;
            lines[i] = new MatchPlayer { Player = player.Id, Score = score, Place = (uint)place, Team = team };
        }
        if (winningTeam >= 0 && !teamed)
        {
            // Else nobody would have won, whatever their places say.
            Log.Warn($"NetRoom.EndMatch: no player of the results is on team {winningTeam}, so their places say who won.");
            winningTeam = -1;
        }
        if (!server.EndMatch(lines, winningTeam)) throw new InvalidOperationException("The results were not recorded.");
        ended = true;
    }

    /// <summary>
    /// Whether new players are let into the room. A room is open when it is new. While it is not, none are sent there or
    /// let in; those in it stay, and come back after a short drop (within 20 seconds). <see cref="EndMatch"/>,
    /// <see cref="Close"/> and a server that stops close it for good: setting this to true then does nothing.
    /// </summary>
    public bool Open
    {
        get => Host.IsOpen();
        set
        {
            var server = Host;
            if (!closed) server.SetOpen(value);
        }
    }

    /// <summary>
    /// Close the room: after this tick its players are disconnected and told <paramref name="why"/> (at most 128 bytes
    /// of it), <see cref="Left"/> is called for each, and then the room is gone. Their games do not come back to it by
    /// themselves; they may <see cref="Net.Connect"/> again, for another room. What is saved or submitted in those calls
    /// is kept, but <see cref="EndMatch"/> there is too late.
    /// </summary>
    public void Close(string why = "")
    {
        ArgumentNullException.ThrowIfNull(why);
        Host.Close(why);
        closed = true;
    }

    /// <summary>
    /// The team that a match of <see cref="Net.Match"/> put a player on, from 0, in a mode with
    /// <see cref="NetModeAttribute.Teams"/>. Otherwise -1: after <see cref="Net.Connect"/> (quick play makes no teams), in a
    /// mode with <see cref="NetModeAttribute.Players"/>, and on the developer's <c>ws://</c> way.
    /// </summary>
    public int TeamOf(NetPlayer player) => standings.TryGetValue(player.Id, out var found) ? found.Team : -1;

    /// <summary>
    /// A player's rating (Elo) when they came: 1500 for a new account, and for a player whom the player service does not
    /// know (the developer's <c>ws://</c> way). <see cref="EndMatch"/> changes it (not in a lobby's room), and
    /// <see cref="Net.Match"/> puts players of similar rating together.
    /// </summary>
    public double RatingOf(NetPlayer player) => standings.TryGetValue(player.Id, out var found) ? found.Rating : Unrated;

    // ---- what the server calls -------------------------------------------------------------

    internal void Attach(RoomHost by, NetProtocol of, ulong id, ulong seed, double tickHz, string mode = "play", bool fromLobby = false)
    {
        host = by;
        protocol = of;
        Id = id;
        Mode = mode;
        FromLobby = fromLobby;
        random = new Random32((uint)(seed ^ (seed >> 32) ^ id));
        Step = (float)(1.0 / tickHz);
    }

    internal void RunStart(uint tick)
    {
        Ticks = tick;
        Start();
    }

    internal void RunJoined(NetPlayer player, int team = -1, double rating = Unrated)
    {
        standings[player.Id] = (team, rating);
        players.Add(player);
        Joined(player);
    }

    internal void RunLeft(ulong id)
    {
        var at = players.FindIndex(player => player.Id == id);
        if (at < 0) return;
        var player = players[at];
        players.RemoveAt(at);
        Left(player);
        foreach (var (request, load) in loads)
            if (load.Player == id) loads.Remove(request);
    }

    /// <summary>The answer of a load: its value, null when nothing is saved, or that it could not be read.</summary>
    internal void RunLoaded(uint request, string? value, bool failed)
    {
        if (!loads.Remove(request, out var load) || players.FindIndex(one => one.Id == load.Player) < 0) return;
        if (!failed) load.Loaded(value);
        else if (load.Failed != null) load.Failed();
        else Log.Warn($"Saved data of player {load.Player} could not be read.");
    }

    internal void RunMessage(ulong from, NetMessageType kind, ReadOnlySpan<byte> bytes)
    {
        var at = players.FindIndex(player => player.Id == from);
        if (at >= 0 && handlers.TryGetValue(kind.Type, out var handler)) handler(players[at], kind.Decode(bytes));
    }

    internal void RunTick(uint tick)
    {
        Ticks = tick;
        Tick();
    }

    RoomHost Host => host is { Running: true } ? host : throw new InvalidOperationException(
        "A room can be changed only inside its Start, Joined, Left, Tick, message handlers and answers of Load, on their thread.");

    NetProtocol Protocol => protocol ?? throw new InvalidOperationException("The room is not on a server.");

    (int Index, NetPacked<T> Packed) State<T>() where T : unmanaged
    {
        var state = Protocol.State(typeof(T));
        return (state.Index, (NetPacked<T>)state.Packed);
    }

    static InvalidOperationException Gone(NetEntity thing) => new($"The thing {thing.Id} is gone.");
}

/// <summary>What the server does for a room: the engine's side of <see cref="NetRoom"/>.</summary>
internal abstract class RoomHost
{
    /// <summary>Whether this thread is inside a call of the room.</summary>
    public abstract bool Running { get; }

    public abstract ulong Spawn(string scene, in Pose pose, ulong owner, string name);
    public abstract bool Despawn(ulong thing);
    public abstract bool Pose(ulong thing, out Pose pose);
    public abstract bool SetPose(ulong thing, in Pose pose);
    public abstract bool State(ulong thing, int state, Span<byte> to);
    public abstract bool SetState(ulong thing, int state, ReadOnlySpan<byte> bytes);
    public abstract bool RemoveState(ulong thing, int state);
    public abstract bool Input(ulong thing, Span<byte> to);
    public abstract bool Send(int message, ulong to, ulong except, ReadOnlySpan<byte> bytes);
    public abstract bool Kick(ulong player, string reason);
    public abstract bool Load(ulong player, string key, uint request);
    public abstract bool Save(ulong player, string key, string value);
    public abstract bool SubmitScore(ulong player, string board, long score);
    public abstract bool EndMatch(ReadOnlySpan<MatchPlayer> players, int winningTeam);
    public abstract void Close(string why);
    public abstract bool IsOpen();
    public abstract void SetOpen(bool open);
}

/// <summary>A line of the results of a match, as the server takes it (<c>MatchPlayer</c> in src/crates/space3d-dotnet-server).</summary>
[StructLayout(LayoutKind.Sequential)]
internal struct MatchPlayer
{
    public ulong Player;
    public long Score;
    public uint Place;
    public int Team;
}
