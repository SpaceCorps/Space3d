using System.Numerics;
using System.Text;

namespace Space3d;

// A multiplayer game as one of its players runs it: the engine's client replication (src/crates/space3d-dotnet-client)
// keeps the things of the room, and C# shows them and talks with the server's NetRoom.

/// <summary>Where the connection of a multiplayer game is.</summary>
public enum NetStatus
{
    /// <summary>Not in a room, and not on the way into one. <see cref="Net.Why"/> says why, when something went wrong.</summary>
    Offline = Wire.NetOffline,
    /// <summary>Connecting, or the things of the room are still coming.</summary>
    Connecting = Wire.NetConnecting,
    /// <summary>In the room.</summary>
    Online = Wire.NetOnline,
    /// <summary>
    /// The connection broke and comes back. The things stay where they were, unless the way back leads into a new room.
    /// </summary>
    Reconnecting = Wire.NetReconnecting,
    /// <summary>Waiting for other players of a match (<see cref="Net.Match"/>); <see cref="Net.Waited"/> says how long.</summary>
    Searching = Wire.NetSearching,
    /// <summary>
    /// In a lobby (<see cref="Net.Host"/>, <see cref="Net.Join"/>) until its host starts it; <see cref="Net.Lobby"/>
    /// says who is there.
    /// </summary>
    Lobby = Wire.NetLobby,
}

/// <summary>
/// The network of a multiplayer game, for a player. The server's <see cref="NetRoom"/> makes things; each comes to
/// every player as the entities of its look (a scene file), which move with it: the player's own at once, by the
/// game's <see cref="MovementAttribute"/> function, the others smoothly. Set up the handlers in <c>Start</c>, then
/// <see cref="Connect"/>.
/// </summary>
public static class Net
{
    static NetPlay Play => World.Current.Network;

    /// <summary>
    /// Join a room of the game's server. The address is the player program's <c>--server</c> (on the page
    /// <c>?server=</c>), or else <paramref name="url"/>, or else the "server" of game.json, or else, on a web page,
    /// where the page is, if the game server serves it or it is of another computer, or else
    /// <c>http://127.0.0.1:7777</c>. <c>https://host[:port]</c> is a server with accounts (<c>http://</c> only for this
    /// computer): the player is a guest account, kept on this device, and the server gives it a room. <c>ws://</c> or
    /// <c>wss://</c> with <c>/play</c> is the developer's way, with just a name, which a server allows only on this
    /// computer. The name is <c>--name</c>, or else <paramref name="name"/>, or else the account's own (on the
    /// developer's way a made one), at most 32 characters (32 bytes on the developer's way). A server with accounts
    /// gives a room of <paramref name="mode"/>, one of the game's <see cref="NetModeAttribute"/>s ("play" for a game
    /// without any); the developer's way has one room of its own. Asking for the same again while on the way or in
    /// the room does nothing, so <c>if (Net.Status == NetStatus.Offline) Net.Connect();</c> in <c>Tick</c> is fine:
    /// tries start at least two seconds apart, and <see cref="Why"/> says meanwhile why the last one failed. (Not
    /// <c>!Net.Online</c>: that is true while <see cref="Match"/> searches too, which <c>Connect</c> would stop.)
    /// Written so, a game comes back after a <see cref="NetRoom.Kick"/> too, and after the same account joined from
    /// elsewhere (two copies with one <c>--name</c> then push each other out in turn): connect once in <c>Start</c>
    /// where that is not wanted.
    /// </summary>
    public static void Connect(string? url = null, string? name = null, string mode = "play") =>
        Play.Connect(url, name, mode);

    /// <summary>
    /// Look for a match of <paramref name="mode"/>, one of the game's <see cref="NetModeAttribute"/>s:
    /// <see cref="NetStatus.Searching"/> until enough players of similar rating look for one too, then into a room of
    /// their own, as <see cref="Connect"/> goes. The server is <c>--server</c>, or else <paramref name="url"/>, or else
    /// that of the last <see cref="Connect"/> or <c>Match</c>, or else the one that <see cref="Connect"/> would take.
    /// It needs accounts: with a <c>ws://</c> address nothing changes, and a warning says so. The name is that of
    /// <see cref="Connect"/>. A search that finds nobody in time ends as <see cref="NetStatus.Offline"/> with
    /// <see cref="Why"/> "no match found", and a match that is lost is over: nothing puts the player into another room.
    /// <see cref="Leave"/> stops the search. Calling it again for the same mode while searching or in the match does
    /// nothing.
    /// </summary>
    public static void Match(string mode, string? url = null) => Play.Match(mode, url);

    /// <summary>Seconds that <see cref="Match"/> has waited for other players; 0 when not searching.</summary>
    public static float Waited => Play.Waited;

    /// <summary>
    /// Make a lobby for friends and wait in it (<see cref="NetStatus.Lobby"/>): <see cref="Lobby"/> then has its code,
    /// which they give to <see cref="Join"/>. When its host starts it (<see cref="StartLobby"/>), everyone in it goes
    /// into one room of <paramref name="mode"/>, on no team: at most <paramref name="maxPlayers"/> of them, and no more
    /// than the mode takes. A mode with teams has no lobbies, since its matches have full teams (<see cref="Match"/>):
    /// then nothing changes, and a warning says so, as <see cref="Why"/> does when offline. The server, the name and the
    /// account are those of <see cref="Match"/>; lobbies need accounts too, so on the developer's <c>ws://</c> way
    /// nothing changes either. A room of a lobby that is lost is over. <see cref="Leave"/> leaves the lobby, which closes
    /// it when its host does; a program that the server has not heard from for 5 minutes leaves it too. The same again,
    /// in the lobby or in its room, changes nothing: for a new lobby from there, call <see cref="Leave"/> first.
    /// </summary>
    public static void Host(string mode = "play", int maxPlayers = 8, string? url = null) =>
        Play.Host(mode, maxPlayers, url);

    /// <summary>
    /// Go into the lobby with this code, in capitals or not, and wait in it as <see cref="Host"/> says. A code that no
    /// lobby has, a lobby that started and a full one end as <see cref="NetStatus.Offline"/> with <see cref="Why"/>.
    /// </summary>
    public static void Join(string code, string? url = null) => Play.Join(code, url);

    /// <summary>The lobby that the player waits in, or null. It is a new one each time something in it changes.</summary>
    public static NetLobby? Lobby => Play.Lobby;

    /// <summary>
    /// In a lobby: say that this player is ready, or is not. The others see it; nothing starts by it. Elsewhere it does
    /// nothing.
    /// </summary>
    public static void Ready(bool ready = true) => Play.Ready(ready);

    /// <summary>
    /// For the host of a lobby: start it, so that everyone in it goes into one room, ready or not. A start that the
    /// server refuses leaves them in the lobby, and <see cref="Why"/> says why. Elsewhere it does nothing.
    /// </summary>
    public static void StartLobby() => Play.StartLobby();

    /// <summary>Leave the room or the lobby, or stop on the way into one, or looking for a match. Its things go.</summary>
    public static void Leave() => Play.Leave();

    public static NetStatus Status => Play.Status;

    /// <summary>In the room.</summary>
    public static bool Online => Status == NetStatus.Online;

    /// <summary>This player, once in a room or a lobby.</summary>
    public static NetPlayer? Me => Play.Me;

    /// <summary>Why the connection broke or ended. While the same is tried again, why the last try did.</summary>
    public static string Why => Play.Why;

    /// <summary>
    /// This player's name: the one that was set here, else the account's once signed in, else the one asked for, else
    /// "". Setting it renames the account (now when signed in, else at the next sign-in) and counts over the name of
    /// <see cref="Connect"/> until that is given another one. A room that the player is in keeps the name they came
    /// with.
    /// </summary>
    public static string Name
    {
        get => Play.Name;
        set => Play.Name = value;
    }

    /// <summary>
    /// Read what is saved for this player under <paramref name="key"/> (1 to 64 of <c>A-Z a-z 0-9 _ . -</c>).
    /// <paramref name="loaded"/> gets it in a later tick, null when nothing is saved; <paramref name="failed"/> gets
    /// why it cannot be read. It signs in by itself, no room is needed: at the address of the last
    /// <see cref="Connect"/> or <see cref="Match"/>, or else the one that <see cref="Connect"/> would take. Only a
    /// server with accounts keeps anything.
    /// </summary>
    public static void Load(string key, System.Action<string?> loaded, System.Action<string>? failed = null) =>
        Play.Load(key, loaded, failed);

    /// <summary>
    /// Keep <paramref name="value"/>, text of at most 16 KiB, for this player under <paramref name="key"/>; the last
    /// save wins. <paramref name="saved"/> is called once it is kept, <paramref name="failed"/> with why when it is
    /// not. A player writes only the keys that the server lets players write: <c>settings</c>, unless its
    /// <c>player_service.client_writable_keys</c> says otherwise. The other keys are the room's
    /// (<see cref="NetRoom.Save"/>).
    /// </summary>
    public static void Save(string key, string value, System.Action? saved = null, System.Action<string>? failed = null) =>
        Play.Save(key, value, saved, failed);

    /// <summary>
    /// Read the leaderboard <paramref name="board"/>, which is named as a key of <see cref="Load"/> is, and which rooms
    /// write (<see cref="NetRoom.SubmitScore"/>). <paramref name="got"/> gets its best <paramref name="top"/> players
    /// (1 to 100), best first, in a later tick, none for a board without scores; <paramref name="failed"/> gets why it
    /// cannot be read. It signs in by itself, as <see cref="Load"/> does.
    /// </summary>
    public static void Leaderboard(string board, System.Action<NetScore[]> got, int top = 10,
        System.Action<string>? failed = null) => Play.Leaderboard(board, got, top, failed);

    /// <summary>
    /// Read this player's row of the leaderboard <paramref name="board"/>, as <see cref="Leaderboard"/> does:
    /// <paramref name="got"/> gets null while they are not on it.
    /// </summary>
    public static void MyScore(string board, System.Action<NetScore?> got, System.Action<string>? failed = null) =>
        Play.MyScore(board, got, failed);

    /// <summary>
    /// Delete this player's account, for good: the server removes their name, saved data, leaderboard rows and match
    /// history, and the device forgets the secret of the account. There is no undo and nothing asks here: have the
    /// player confirm first. The server is <c>--server</c>, or else <paramref name="url"/>, or else that of the last
    /// <see cref="Connect"/>, <see cref="Match"/>, <see cref="Host"/> or <see cref="Join"/>, or else the one that
    /// <see cref="Connect"/> would take: a game whose players pick a server names it here, or connects first.
    /// <paramref name="deleted"/> is called in a later tick once it is done, <paramref name="failed"/> with why when it
    /// is not: the device has no account at that server (none is made to be deleted), or the server cannot be reached.
    /// Then the account may be deleted all the same, as the answer can be lost on the way, and asking again is safe. It
    /// signs in by itself, as <see cref="Load"/> does, and once it is done the room or lobby that the player joined is
    /// left. Loads, saves and leaderboards asked for before the answer fail. The next <see cref="Connect"/>,
    /// <see cref="Match"/>, <see cref="Host"/>, <see cref="Join"/>, <see cref="Load"/>, <see cref="Save"/>,
    /// <see cref="Leaderboard"/> or <see cref="MyScore"/> makes a new, empty account, so a game that does one of these
    /// in every tick stops doing that first. Another running copy of the game that was signed in to the account (another
    /// browser tab) does not sign in again: its calls fail until it connects anew or starts again.
    /// </summary>
    public static void DeleteAccount(System.Action? deleted = null, System.Action<string>? failed = null,
        string? url = null) => Play.DeleteAccount(deleted, failed, url);

    /// <summary>Call this each time <see cref="Status"/> changes.</summary>
    public static void OnStatus(System.Action<NetStatus> handle) => Play.StatusChanged += handle;

    /// <summary>
    /// How to read what this player holds down, once a tick: the game's <see cref="NetInputAttribute"/> struct.
    /// The server and the player's own movement get it.
    /// </summary>
    public static void Input<T>(Func<T> read) where T : unmanaged => Play.Input(read);

    /// <summary>Call <paramref name="handle"/> with each message of this type from the server.</summary>
    public static void On<T>(System.Action<T> handle) where T : struct => Play.On(handle);

    /// <summary>Send a message to the server. False when not <see cref="Online"/>: then it is not sent.</summary>
    public static bool Send<T>(in T message) where T : struct => Play.Send(message);

    /// <summary>The things of the room, one entity each: the first of its look.</summary>
    public static IReadOnlyList<Entity> Things => Play.Things;

    /// <summary>The first thing that this player controls, if there is one.</summary>
    public static Entity? Mine => Play.Mine;

    /// <summary>Whether this player controls the thing that the entity shows.</summary>
    public static bool IsMine(Entity entity) => Play.IsMine(entity);

    /// <summary>Call this with each thing that comes, after its entities are made.</summary>
    public static void OnCame(System.Action<Entity> handle) => Play.Came += handle;

    /// <summary>Call this with each thing that goes, before its entities are removed.</summary>
    public static void OnWent(System.Action<Entity> handle) => Play.Went += handle;

    /// <summary>The thing that an entity shows, or <see cref="NetEntity.None"/>: for messages that name things.</summary>
    public static NetEntity IdOf(Entity entity) => Play.IdOf(entity);

    /// <summary>The entity of a thing that a message or a struct names, when it is here.</summary>
    public static Entity? Thing(NetEntity id) => Play.Thing(id);

    /// <summary>The <see cref="ReplicatedAttribute"/> struct of the thing that an entity shows, if it has one.</summary>
    public static T? Get<T>(Entity entity) where T : unmanaged => Play.TryGet<T>(entity, out var value) ? value : null;

    public static bool TryGet<T>(Entity entity, out T value) where T : unmanaged => Play.TryGet(entity, out value);
}

/// <summary>Writes the packed input of a tick and gives its length.</summary>
internal delegate int NetSample(Span<byte> to);

/// <summary>What <see cref="Net"/> keeps in one run of a game.</summary>
internal sealed unsafe class NetPlay(World world, Engine engine, NetProtocol protocol)
{
    /// <summary>The most bytes of a name on the developer's way (the engine's limit).</summary>
    const int MostName = 32;
    /// <summary>The longest code that is sent: the server's codes have six characters.</summary>
    const int MostCode = 32;
    const string LocalPort = "7777", Local = $"http://127.0.0.1:{LocalPort}";
    /// <summary>The server when nothing names one: where the page is, or else <see cref="Local"/>.</summary>
    string Otherwise => PageServer(engine.PageOrigin) ?? Local;

    /// <summary>What a game asked for.</summary>
    enum Goal
    {
        Play,
        Match,
        Host,
        Join,
    }

    sealed class Held
    {
        public required Entity[] Parts;
        public required bool Mine;
        public Entity Main => Parts[0];
    }

    readonly Dictionary<uint, Held> things = [];
    readonly Dictionary<Entity, uint> ids = [];
    readonly List<Entity> mains = [];
    readonly Dictionary<Type, System.Action<object>> handlers = [];
    /// <summary>The engine's answer, copied: handlers ask the engine while it is read.</summary>
    readonly byte[] answered = new byte[Wire.CallBytes];
    NetSample? sample;
    ulong me;
    string name = "";
    int connects;
    /// <summary>
    /// What was asked for, until <see cref="Leave"/>: a room of quick play, a match, a lobby of one's own for at most
    /// <c>Most</c>, or the one with <c>Code</c>.
    /// </summary>
    (string Address, string? Name, string Mode, Goal Goal, string Code, int Most)? asked;
    /// <summary>The name that <see cref="Net.Name"/> set; <see cref="given"/> is the last one Connect was given.</summary>
    string? renamed, given;
    /// <summary>The server of the last Connect or Match, where saved data is too.</summary>
    string? server;
    /// <summary>The last warning of a match that cannot be looked for: a game may ask in every tick.</summary>
    string? warned;
    /// <summary>
    /// Why C# refused a match or a lobby while in no room. The engine knows nothing of it, so it is said over the engine's
    /// answer until something else is asked for.
    /// </summary>
    string? refused;
    /// <summary>
    /// The calls of the player service that wait for their answer, by their number: what takes the value of a load (null
    /// after a save or a deletion) or the rows of a leaderboard.
    /// </summary>
    readonly Dictionary<uint, (System.Action<string?>? Value, System.Action<NetScore[]>? Rows, System.Action<string>? Failed,
        string What)> calls = [];
    uint requests;

    /// <summary>The engine's number of what <see cref="Lobby"/> says, and this player's number there.</summary>
    uint lobbySeen;
    ulong lobbyMe;

    public NetStatus Status { get; private set; }
    public string Why { get; private set; } = "";
    public float Waited { get; private set; }
    public NetLobby? Lobby { get; private set; }
    public NetPlayer? Me => me == 0 ? null : new NetPlayer(me, name);
    public IReadOnlyList<Entity> Things => mains;
    public Entity? Mine => mains.Find(IsMine);

    public event System.Action<NetStatus>? StatusChanged;
    public event System.Action<Entity>? Came, Went;

    public string Name
    {
        get => renamed ?? (name.Length > 0 ? name : given ?? engine.PlayerName ?? "");
        set
        {
            ArgumentNullException.ThrowIfNull(value);
            var cleaned = Clean(value);
            renamed = cleaned.Length > 0 ? cleaned : throw new ArgumentException("A name has a character that shows.");
            engine.NetName(Who);
        }
    }

    /// <summary>The account that saved data and a new name are for.</summary>
    NetWho Who => new(
        server ?? (engine.Server ?? engine.GameServer ?? Otherwise).Trim(),
        Short(renamed ?? given ?? engine.PlayerName), Short(engine.PlayerName), engine.DataFolder);

    public void Load(string key, System.Action<string?> loaded, System.Action<string>? failed)
    {
        ArgumentNullException.ThrowIfNull(loaded);
        SavedData.CheckKey(key);
        engine.NetLoad(Who, ++requests, key);
        calls[requests] = (loaded, null, failed, "Net.Load");
    }

    public void Save(string key, string value, System.Action? saved, System.Action<string>? failed)
    {
        SavedData.CheckKey(key);
        SavedData.CheckValue(value);
        engine.NetSave(Who, ++requests, key, value);
        calls[requests] = (_ => saved?.Invoke(), null, failed, "Net.Save");
    }

    public void Leaderboard(string board, System.Action<NetScore[]> got, int top, System.Action<string>? failed)
    {
        ArgumentNullException.ThrowIfNull(got);
        SavedData.CheckKey(board);
        if (top is < 1 or > 100) throw new ArgumentException($"A leaderboard gives 1 to 100 players at once, not {top}.");
        engine.NetLeaderboard(Who, ++requests, board, top);
        calls[requests] = (null, got, failed, "Net.Leaderboard");
    }

    public void MyScore(string board, System.Action<NetScore?> got, System.Action<string>? failed)
    {
        ArgumentNullException.ThrowIfNull(got);
        SavedData.CheckKey(board);
        engine.NetMyScore(Who, ++requests, board);
        calls[requests] = (null, rows => got(rows.Length > 0 ? rows[0] : null), failed, "Net.MyScore");
    }

    public void DeleteAccount(System.Action? deleted, System.Action<string>? failed, string? url)
    {
        // Another server than that of the last Connect, when the game names one (and --server over both, as for Connect).
        var who = url == null ? Who : Who with { Url = (engine.Server ?? url).Trim() };
        engine.NetDeleteAccount(who, ++requests);
        calls[requests] = (_ => { Forget(); deleted?.Invoke(); }, null, failed, "Net.DeleteAccount");
    }

    /// <summary>What was kept of an account that is gone: the next one starts without its names.</summary>
    void Forget() => (asked, renamed, given, name) = (null, null, null, "");

    public void Connect(string? url, string? called, string mode = "play") => Go(url, called, Goal.Play, mode);

    /// <summary>With the name of the last <see cref="Connect"/>, and at its server unless another is given.</summary>
    public void Match(string mode, string? url) => Go(url ?? server, given, Goal.Match, mode);

    public void Host(string mode, int maxPlayers, string? url)
    {
        CheckMode(mode);
        if (maxPlayers < 1) throw new ArgumentException($"A lobby takes one player at least, not {maxPlayers}.");
        // A game without [NetMode]s has the one mode "play", with 16 players.
        NetModeSpec[] modes = protocol.Modes.Length > 0 ? protocol.Modes : [new("play", 0, 16)];
        var at = Array.FindIndex(modes, one => one.Name == mode);
        if (at < 0) Refuse($"This game has no mode '{mode}', so no lobby of it.");
        else if (modes[at].Teams > 0)
            Refuse($"'{mode}' has teams, so it has no lobbies: its matches have full teams, which Net.Match makes.");
        else Go(url ?? server, given, Goal.Host, mode, most: Math.Min(maxPlayers, modes[at].TeamSize));
    }

    public void Join(string code, string? url)
    {
        ArgumentNullException.ThrowIfNull(code);
        var typed = code.Trim().ToUpperInvariant();
        // A code that a player typed: said as the server would say it, and nothing to stop the game for.
        if (typed.Length is 0 or > MostCode) Refuse($"There is no lobby with the code '{Short(typed)}'.");
        else Go(url ?? server, given, Goal.Join, "", typed);
    }

    public void Ready(bool ready)
    {
        if (Lobby != null) engine.NetReady(ready);
    }

    public void StartLobby()
    {
        if (Lobby is { Hosting: true }) engine.NetStartLobby();
    }

    static void CheckMode(string mode)
    {
        if (!NetProtocol.IsModeName(mode))
            throw new ArgumentException($"A mode is named with 1 to 32 of A-Z a-z 0-9 _ . -: not {mode}.");
    }

    /// <summary>Ask for what cannot be: the game is told why, and warned once. Where the player is, they stay.</summary>
    void Refuse(string why)
    {
        if (Status == NetStatus.Offline) Why = refused = why;
        if (why != warned) Log.Warn(why);
        warned = why;
    }

    void Go(string? url, string? called, Goal goal, string mode, string code = "", int most = 0)
    {
        if (goal != Goal.Join) CheckMode(mode);
        var address = (engine.Server ?? url ?? engine.GameServer ?? Otherwise).Trim();
        var developer = address.StartsWith("ws://", StringComparison.Ordinal) || address.StartsWith("wss://", StringComparison.Ordinal);
        if (developer && goal != Goal.Play)
        {
            // Matches and lobbies need accounts, which the developer's way has none of.
            var what = goal == Goal.Match ? "matches" : "lobbies";
            Refuse($"{address} has no {what}: they need accounts, so write https://host.");
            return;
        }
        var wanted = engine.PlayerName ?? called;
        // Net.Name counts over the name given here, set before the first Connect too, until another name is given.
        if (wanted != null && wanted != given)
        {
            if (given != null) renamed = null;
            given = wanted;
        }
        var wish = (address, wanted, mode, goal, code, most);
        var again = asked == wish;
        // The same again while on the way, or there, changes nothing.
        if (Status != NetStatus.Offline && again) return;
        if (developer)
        {
            name = Cut(renamed ?? wanted ?? $"player-{Random.Shared.Next(1000, 10000)}");
            engine.NetSignOut();
            engine.NetConnect(address, name);
        }
        else
        {
            CheckAccounts(address);
            name = "";
            // An account keeps its name unless one is given; without --name a desktop copy takes a profile of its own.
            var who = new NetWho(address, Short(renamed ?? wanted), Short(engine.PlayerName), engine.DataFolder);
            switch (goal)
            {
                case Goal.Match: engine.NetMatch(who, mode); break;
                case Goal.Host: engine.NetHost(who, mode, most); break;
                case Goal.Join: engine.NetJoin(who, code); break;
                default: engine.NetSignIn(who, mode); break;
            }
        }
        (asked, server) = (wish, address);
        connects++;
        // Trying the same again: why the last try failed stays said until this one ends.
        (me, Why, Waited) = (0, again && refused == null ? Why : "", 0);
        refused = null;
        (Lobby, lobbySeen) = (null, 0);
        Set(goal == Goal.Match ? NetStatus.Searching : NetStatus.Connecting);
    }

    /// <summary>
    /// A name as it goes to the engine, which keeps 32 characters of it: <c>--name</c> or <c>?name=</c> may be far longer
    /// than a command has room for.
    /// </summary>
    static string Short(string? name) => name is null ? "" : name.Length <= 256 ? name : name[..256];

    /// <summary>
    /// The server that a web page at <paramref name="origin"/> takes when nothing names one: the page's own, as a
    /// game's server serves its page. Not for a page of this computer, which a tool such as <c>tools/serve.mjs</c>
    /// serves while the server is at <see cref="Local"/>; but on that port it is the server itself, at whatever name.
    /// Null for none. (A game server says of its own page that it is one, at any port: web/main.js.)
    /// </summary>
    internal static string? PageServer(string? origin)
    {
        // Such as https://host:8443; a page of no origin (a file, a sandboxed frame) says "null".
        var start = origin?.StartsWith("https://", StringComparison.Ordinal) == true ? 8
            : origin?.StartsWith("http://", StringComparison.Ordinal) == true ? 7 : 0;
        if (start == 0) return null;
        var authority = origin![start..];
        var colon = authority.LastIndexOf(':');
        // The colons of an address such as [::1] are not the port's.
        var (host, port) = colon > authority.LastIndexOf(']') ? (authority[..colon], authority[(colon + 1)..]) : (authority, "");
        var here = host is "localhost" or "[::1]" || host.EndsWith(".localhost", StringComparison.Ordinal)
            || (host.StartsWith("127.", StringComparison.Ordinal) && host.All(c => char.IsAsciiDigit(c) || c == '.'));
        return !here || port == LocalPort ? origin : null;
    }

    /// <summary>
    /// A server with accounts is <c>https://host[:port]</c>, or <c>http://</c> for this computer: what goes to another
    /// one over http could be read on the way.
    /// </summary>
    internal static void CheckAccounts(string address)
    {
        ArgumentException Wrong(string why) =>
            new($"{address} is not the address of a server: {why}. Write https://host or https://host:port.");
        var secure = address.StartsWith("https://", StringComparison.Ordinal);
        if (!secure && !address.StartsWith("http://", StringComparison.Ordinal))
            throw Wrong("it starts with neither https:// nor http:// (nor ws://)");
        var rest = address[(address.IndexOf("://", StringComparison.Ordinal) + 3)..];
        var end = rest.IndexOfAny(['/', '?', '#']);
        var authority = end < 0 ? rest : rest[..end];
        if (end >= 0 && rest[end..] != "/") throw Wrong("it has a path, a ? or a # part");
        if (authority.Contains('@')) throw Wrong("it has a user in it");
        var host = authority.StartsWith('[') ? authority[..(authority.IndexOf(']') + 1)] : authority.Split(':')[0];
        if (host.Length == 0) throw Wrong("it has no host");
        if (!secure && host is not ("127.0.0.1" or "[::1]") && !host.Equals("localhost", StringComparison.OrdinalIgnoreCase))
            throw Wrong("http:// is only for this computer (localhost, 127.0.0.1 or [::1])");
    }

    public void Leave()
    {
        (asked, refused) = (null, null);
        Waited = 0;
        (Lobby, lobbySeen) = (null, 0);
        engine.NetSignOut();
        engine.NetLeave();
    }

    /// <summary>A name as a server takes it: no control characters, no spaces at its ends, at most 32 characters.</summary>
    static string Clean(string name)
    {
        var kept = new StringBuilder();
        var count = 0;
        foreach (var rune in name.EnumerateRunes())
        {
            if (Rune.IsControl(rune) || (count == 0 && Rune.IsWhiteSpace(rune))) continue;
            kept.Append(rune.ToString());
            if (++count == 32) break;
        }
        return kept.ToString().TrimEnd();
    }

    static string Cut(string name)
    {
        name = name.Trim();
        while (Encoding.UTF8.GetByteCount(name) > MostName) name = name[..^(char.IsLowSurrogate(name[^1]) ? 2 : 1)];
        return name.Length > 0 ? name : "player";
    }

    void Set(NetStatus next)
    {
        if (next == Status) return;
        Status = next;
        world.Doing = "OnStatus";
        StatusChanged?.Invoke(next);
    }

    public void Input<T>(Func<T> read) where T : unmanaged
    {
        var packed = protocol.Input as NetPacked<T>
            ?? throw new InvalidOperationException($"{typeof(T).Name} is not the [NetInput] of the game.");
        sample = to =>
        {
            var value = read();
            packed.Pack(in value, to);
            return packed.Size;
        };
    }

    /// <summary>The input of this tick; nothing is pressed while there is no reader.</summary>
    public int Sample(Span<byte> to) => sample?.Invoke(to) ?? 0;

    public void On<T>(System.Action<T> handle) where T : struct
    {
        if (protocol.Message(typeof(T)).By == SentBy.Client)
            throw new InvalidOperationException($"{typeof(T).Name} is sent by players only: see its [NetMessage].");
        System.Action<object> typed = message => handle((T)message);
        handlers[typeof(T)] = handlers.TryGetValue(typeof(T), out var before) ? before + typed : typed;
    }

    public bool Send<T>(in T message) where T : struct
    {
        var kind = protocol.Message(typeof(T));
        if (kind.By == SentBy.Server)
            throw new InvalidOperationException($"{typeof(T).Name} is sent by the server only: see its [NetMessage].");
        if (Status != NetStatus.Online) return false;
        engine.NetSend(kind.Index, kind.Encode(message));
        return true;
    }

    public bool IsMine(Entity entity) => ids.TryGetValue(entity, out var id) && things[id].Mine;

    public NetEntity IdOf(Entity entity) => ids.TryGetValue(entity, out var id) ? new NetEntity(id) : NetEntity.None;

    public Entity? Thing(NetEntity id) =>
        id.Id <= uint.MaxValue && things.TryGetValue((uint)id.Id, out var thing) && thing.Main.Alive ? thing.Main : null;

    /// <summary>The game removed an entity itself: it shows nothing now.</summary>
    public void Despawned(Entity entity)
    {
        if (ids.Remove(entity, out var id) && things.TryGetValue(id, out var held) && held.Main == entity) mains.Remove(entity);
    }

    public bool TryGet<T>(Entity entity, out T value) where T : unmanaged
    {
        value = default;
        var state = protocol.State(typeof(T));
        if (!ids.TryGetValue(entity, out var id)) return false;
        var packed = (NetPacked<T>)state.Packed;
        Span<byte> bytes = stackalloc byte[packed.Size];
        if (!engine.NetState(id, state.Index, bytes)) return false;
        packed.Unpack(bytes, ref value);
        return true;
    }

    /// <summary>At the start of a tick: what came and went, the messages, and the status.</summary>
    public void Poll()
    {
        var before = connects;
        // While the sign-in of an account works, and after it gave up, it says where things stand; else the client.
        var account = new Reader(answered, engine.NetAccount(answered));
        var owns = account.Int() != 0;
        var signIn = (NetStatus)account.Int();
        var signInWhy = account.Text();
        // The developer's way has no account: its name is the one it joined with.
        if (account.Text() is { Length: > 0 } called && server?.StartsWith("ws", StringComparison.Ordinal) != true) name = called;
        var waited = account.Float();
        var lobby = account.UInt();
        if (lobby != lobbySeen) (Lobby, lobbySeen) = (lobby == 0 ? null : ReadLobby(), lobby);
        NetStatus next;
        bool more;
        do
        {
            var answer = new Reader(answered, engine.NetPoll(answered));
            next = (NetStatus)answer.Int();
            more = answer.Int() != 0;
            var player = answer.UInt() | (ulong)answer.UInt() << 32;
            var why = answer.Text();
            // A handler that connected again: the answer is of the connection before.
            if (connects == before)
            {
                if (owns) (next, why) = (signIn, signInWhy);
                // In a lobby the player is the account. On the way back into a room the engine knows no player yet:
                // this one stays.
                if (owns && next == NetStatus.Lobby) me = lobbyMe;
                else if (player != 0 || !(owns && next == NetStatus.Reconnecting)) me = player;
                (Why, Waited) = (next == NetStatus.Offline ? refused ?? why : why, waited);
            }
            while (!answer.AtEnd) Record(answer);
        }
        while (more);
        if (connects == before) Set(next);
        Answers();
    }

    /// <summary>The engine's lobby, and this player's number in it.</summary>
    NetLobby? ReadLobby()
    {
        var answer = new Reader(answered, engine.NetLobbyState(answered));
        if (answer.Int() == 0) return null;
        var code = answer.Text();
        var hosting = answer.Int() != 0;
        var most = answer.Int();
        lobbyMe = answer.UInt() | (ulong)answer.UInt() << 32;
        var players = new NetLobbyPlayer[answer.Int()];
        for (var i = 0; i < players.Length; i++)
        {
            var id = answer.UInt() | (ulong)answer.UInt() << 32;
            var ready = answer.Int() != 0;
            var host = answer.Int() != 0;
            players[i] = new NetLobbyPlayer(new NetPlayer(id, answer.Text()), ready, host);
        }
        return new NetLobby(code, hosting, most, players);
    }

    /// <summary>The loads, saves, leaderboards and deletions that were answered since the last tick.</summary>
    void Answers()
    {
        while (calls.Count > 0)
        {
            var answer = new Reader(answered, engine.NetData(answered));
            if (answer.Int() == 0) break;
            var request = answer.UInt();
            var outcome = answer.Int();
            // Read whole before a handler runs.
            var rows = outcome == Wire.DataScores ? Scores(answer) : [];
            var text = outcome == Wire.DataScores ? "" : answer.Text();
            if (!calls.Remove(request, out var call)) continue;
            world.Doing = $"the answer to {call.What}";
            if (outcome == Wire.DataScores) call.Rows?.Invoke(rows);
            else if (outcome == Wire.DataValue) call.Value?.Invoke(text);
            else if (outcome == Wire.DataDone) call.Value?.Invoke(null);
            else if (call.Failed != null) call.Failed(text);
            else Log.Warn($"{call.What} failed: {text}");
        }
    }

    static NetScore[] Scores(Reader answer)
    {
        var rows = new NetScore[answer.Int()];
        for (var i = 0; i < rows.Length; i++)
        {
            var rank = answer.UInt() | (ulong)answer.UInt() << 32;
            var score = answer.UInt() | (ulong)answer.UInt() << 32;
            var me = answer.Int() != 0;
            rows[i] = new NetScore((long)rank, answer.Text(), (long)score, me);
        }
        return rows;
    }

    void Record(Reader answer)
    {
        var kind = answer.Int();
        switch (kind)
        {
            case Wire.NetCame:
                Come(answer);
                break;
            case Wire.NetWent:
                Go(answer.UInt());
                break;
            case Wire.NetChanged:
                var id = answer.UInt();
                var mine = answer.Int() != 0;
                var called = answer.Text();
                if (!things.TryGetValue(id, out var thing)) break;
                thing.Mine = mine;
                if (called.Length > 0) thing.Main.Name = called;
                break;
            case Wire.NetMessage:
                var message = protocol.Messages[answer.Int()];
                var bytes = answer.Counted();
                if (!handlers.TryGetValue(message.Type, out var handler)) break;
                var value = message.Decode(bytes);
                world.Doing = $"a handler of {message.Type.Name}";
                handler(value);
                break;
            default:
                throw new InvalidOperationException($"The engine answered with {kind}, which this library does not know.");
        }
    }

    /// <summary>A thing came: make the entities of its look, and let them move with it.</summary>
    void Come(Reader answer)
    {
        var id = answer.UInt();
        var mine = answer.Int() != 0;
        var called = answer.Text();
        var look = answer.Text();
        var pose = new Pose { Position = answer.Vector(), Rotation = answer.Quaternion(), Scale = answer.Vector() };
        Go(id);
        world.Doing = look;
        var parts = world.Spawn(look, true, pose.Position);
        // Turned and sized as the engine does from now on: `Start` sees them where they are.
        foreach (var part in parts)
        {
            var row = part.Row;
            row->Position = pose.Position + Vector3.Transform(pose.Scale * (row->Position - pose.Position), pose.Rotation);
            row->Rotation = pose.Rotation * row->Rotation;
            row->Scale = pose.Scale * row->Scale;
        }
        engine.NetBind(id, pose.Position, parts);
        if (called.Length > 0) parts[0].Name = called;
        things.Add(id, new Held { Parts = parts, Mine = mine });
        foreach (var part in parts) ids[part] = id;
        mains.Add(parts[0]);
        world.Doing = "OnCame";
        Came?.Invoke(parts[0]);
    }

    void Go(uint id)
    {
        if (!things.Remove(id, out var thing)) return;
        mains.Remove(thing.Main);
        world.Doing = "OnWent";
        Went?.Invoke(thing.Main);
        foreach (var part in thing.Parts)
        {
            ids.Remove(part);
            world.Despawn(part);
        }
    }
}
