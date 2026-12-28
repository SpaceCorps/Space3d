/// <summary>
/// The arena as a player sees it: walk with the arrow keys or WASD, greet the others with Space, look for a duel with
/// one other player with M. Friends gather by a code: H makes a lobby, J types the code of one (up and down choose the
/// letter, left and right the place) and Enter goes into it. In a lobby Enter says ready, and once two or more are in it
/// and all of them are, its host's program starts it; L leaves. It needs the game's server (`Space3d.Server` with this
/// game); see src/dotnet/README.md. With an account it counts the visits, shows how it stands on the leaderboard of
/// greetings, finds duels and gathers in lobbies. On a phone a finger drags to walk and taps Hi to greet, and a button
/// deletes the player's account after asking: both app stores require that of a game with accounts. Duels and lobbies
/// have keys only.
/// </summary>
public sealed class Arena : Game
{
    /// <summary>The letters of a lobby's code: no I, O, 0 or 1, which are read as one another.</summary>
    const string Letters = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

    /// <summary>Where each thing was first seen, until it walked away from there.</summary>
    readonly Dictionary<Entity, Vector3> still = [];
    readonly Dictionary<Entity, int> greetings = [];
    readonly List<string> lines = [];
    /// <summary>Whether the player asked for a duel or a lobby, and is not back in the arena since it ended.</summary>
    bool away;
    /// <summary>Why the player is back in the arena, shown until <see cref="until"/>.</summary>
    string back = "";
    float until;
    /// <summary>The code that is being typed, each letter as its place in <see cref="Letters"/>, or null.</summary>
    int[]? code;
    /// <summary>The letter of it that up and down change.</summary>
    int place;
    /// <summary>Whether the player said that they are ready.</summary>
    bool ready;
    /// <summary>The lobby as it was said last, and whether everybody was ready in it.</summary>
    NetLobby? lobby;
    bool allReady;
    /// <summary>Whether the player is asked if their account should be deleted.</summary>
    bool asking;
    /// <summary>What became of the account, once the player had it deleted: said at the top left instead.</summary>
    string? deleted;

    int Greetings(Entity thing) => greetings.TryGetValue(thing, out var count) ? count : 0;

    public override void Setup()
    {
        Input.Stick("walk", Keys.Wasd, Keys.Arrows);
        Input.Drag("walk"); // a finger on a touch screen
        Input.Button("greet", Key.Space);
        Input.ScreenButton("greet", "Hi"); // for a finger or the mouse
        Input.ScreenButton("account", "Delete account", Corner.TopRight);
        Input.Button("duel", Key.KeyM);
        Input.Button("host", Key.KeyH);
        Input.Button("join", Key.KeyJ);
        Input.Button("enter", Key.Enter);
        Input.Button("leave", Key.KeyL);
        Input.Button("up", Key.ArrowUp, Key.KeyW);
        Input.Button("down", Key.ArrowDown, Key.KeyS);
        Input.Button("left", Key.ArrowLeft, Key.KeyA);
        Input.Button("right", Key.ArrowRight, Key.KeyD);
    }

    public override void Start()
    {
        Light.Ambient(new Colour(0.65f, 0.75f, 1f), 0.35f);
        // Nobody walks while a code is typed with the same keys.
        Net.Input(() => new Walk { Stick = code == null ? Input.Stick("walk") : default });
        Net.OnStatus(status =>
        {
            Log.Info($"arena: {status} {Net.Why}".TrimEnd());
            // A search that found nobody, a duel that is over and a lobby that closed leave the player nowhere: back to
            // the arena.
            if (status == NetStatus.Offline && away)
            {
                away = false;
                // Kept to be shown: Connect goes on at once, and Net.Why is of the way back then.
                (back, until) = (Net.Why, Time.Now + 5);
                Net.Connect();
            }
        });
        Net.OnCame(thing =>
        {
            var mine = Net.IsMine(thing);
            thing.Paint(mine ? new Colour(1f, 0.35f, 0.02f) : new Colour(0.1f, 0.45f, 1f));
            still[thing] = thing.Position;
            Log.Info($"arena: {thing.Name} is here{(mine ? ", that is me" : "")}");
        });
        Net.OnWent(thing =>
        {
            still.Remove(thing);
            greetings.Remove(thing);
            Log.Info($"arena: {thing.Name} left");
        });
        Net.On<Greeted>(greeted =>
        {
            Log.Info($"arena: {greeted.Name} says \"{greeted.Words}\"");
            lines.Add($"{greeted.Name}: {greeted.Words}");
            if (lines.Count > 4) lines.RemoveAt(0);
            Ui.Text("greetings", string.Join('\n', lines), Corner.BottomLeft, 20);
        });
        // The address is --server, or the "server" of game.json, or else on the web that of the page, or else the one
        // of a server on this computer.
        Net.Connect();
        // Kept in the player's account: a player may write "settings". The developer's ws:// way keeps nothing.
        Net.Load("settings", saved =>
        {
            var visit = int.TryParse(saved, out var before) ? before + 1 : 1;
            Log.Info($"arena: visit {visit}");
            Net.Save("settings", $"{visit}", () => Log.Info($"arena: saved visit {visit}"));
        }, why => Log.Info($"arena: visits are not counted: {why}"));
        // The room writes this board when a player leaves; every player may read it.
        Net.MyScore("arena.greetings", mine =>
        {
            if (mine is not { } row) return;
            Log.Info($"arena: my best visit: {row.Score} greetings, rank {row.Rank}");
            Net.Leaderboard("arena.greetings", top =>
                Log.Info($"arena: most greetings: {string.Join(", ", top.Select(one => $"{one.Name} {one.Score}"))}"), 5);
        }, why => Log.Info($"arena: no leaderboard: {why}"));
    }

    public override void Tick()
    {
        Account();
        // Once the account is deleted, the next connect would make a new one: nothing does.
        if (deleted == null)
        {
            if (code != null) Type(code);
            else Press();
        }
        if (Net.Lobby != lobby) Gathered(Net.Lobby);
        foreach (var thing in Net.Things)
        {
            if (still.TryGetValue(thing, out var from) && Vector3.Distance(from, thing.Position) > 1)
            {
                still.Remove(thing);
                Log.Info($"arena: {thing.Name} walks");
            }
            var count = Net.Get<Score>(thing)?.Greetings ?? 0;
            if (count != Greetings(thing))
            {
                greetings[thing] = count;
                Log.Info($"arena: {thing.Name} greeted {count} times");
            }
        }
        Ui.Text("score", Time.Now < until ? $"{back}\n{Top()}" : Top(), Corner.TopLeft, 24);
    }

    /// <summary>What the keys do, while no code is typed.</summary>
    void Press()
    {
        if (Input.Pressed("greet") && Net.Online && Net.Me is { } me)
            Net.Send(new Greet { Words = $"hello from {me.Name}" });
        if (lobby == null)
        {
            // A duel and the room of a lobby are rooms of their own: this one is left for them.
            if (Input.Pressed("duel"))
            {
                Away();
                Net.Match("duel");
            }
            if (Input.Pressed("host"))
            {
                Away();
                // In the room of an earlier lobby, the same again would change nothing.
                Net.Leave();
                Net.Host();
            }
            if (Input.Pressed("join")) (code, place) = (new int[6], 0);
        }
        // Said before the lobby is there, it counts too.
        if (Input.Pressed("enter") && away && !Net.Online) Net.Ready(ready = !ready);
        if (Input.Pressed("leave") && away)
        {
            away = false;
            Net.Connect();
        }
    }

    void Away() => (away, ready, until) = (true, false, 0);

    /// <summary>Delete the account, after the player said yes.</summary>
    void Account()
    {
        if (Input.Pressed("account") && !asking)
        {
            asking = true;
            Ui.Text("account", "Delete your account and everything saved with it?\nThis cannot be undone.", Corner.Centre, 24);
            Input.RemoveScreenButton("account");
            Input.ScreenButton("delete", "Delete", Corner.Centre);
            Input.ScreenButton("keep", "Keep", Corner.Centre);
        }
        else if (asking && (Input.Pressed("delete") || Input.Pressed("keep")))
        {
            var yes = Input.Pressed("delete");
            asking = false;
            Ui.Remove("account");
            Input.RemoveScreenButton("delete");
            Input.RemoveScreenButton("keep");
            if (yes) Delete();
            else Input.ScreenButton("account", "Delete account", Corner.TopRight);
        }
    }

    void Delete()
    {
        // Nothing may connect by itself from now on, or there is a new account at once.
        (away, code, ready) = (false, null, false);
        deleted = "deleting your account...";
        Net.DeleteAccount(
            deleted: () =>
            {
                deleted = "your account is deleted\nStart the game again to play as a new one.";
                Input.RemoveScreenButton("greet");
                Log.Info("arena: your account is deleted");
            },
            failed: why =>
            {
                deleted = null;
                Log.Warn($"arena: your account may not be deleted: {why}");
                (back, until) = ($"your account may not be deleted: {why}", Time.Now + 10);
                Input.ScreenButton("account", "Delete account", Corner.TopRight);
            });
    }

    /// <summary>A code, typed without letter keys: up and down choose the letter, left and right the place.</summary>
    void Type(int[] typed)
    {
        if (Input.Pressed("up")) typed[place] = (typed[place] + 1) % Letters.Length;
        if (Input.Pressed("down")) typed[place] = (typed[place] + Letters.Length - 1) % Letters.Length;
        if (Input.Pressed("right")) place = (place + 1) % typed.Length;
        if (Input.Pressed("left")) place = (place + typed.Length - 1) % typed.Length;
        if (Input.Pressed("join")) code = null;
        else if (Input.Pressed("enter"))
        {
            code = null;
            Away();
            Net.Join(string.Concat(typed.Select(letter => Letters[letter])));
        }
    }

    /// <summary>The lobby changed, or is no more.</summary>
    void Gathered(NetLobby? now)
    {
        lobby = now;
        var all = now != null && now.Players.Count > 1 && now.Players.All(one => one.Ready);
        if (now != null)
        {
            Log.Info($"arena: lobby {now.Code}: {string.Join(", ", now.Players.Select(Said))}");
            if (ready) Net.Ready(true);
            // Once, when the last of them says so: a start that fails is tried again when somebody says ready anew.
            if (all && !allReady && now.Hosting) Net.StartLobby();
        }
        allReady = all;
    }

    static string Said(NetLobbyPlayer one) =>
        $"{one.Player.Name}{(one.Host ? " (host)" : "")}{(one.Ready ? " is ready" : "")}";

    /// <summary>What the top left says.</summary>
    string Top()
    {
        if (deleted != null) return deleted;
        if (code != null)
        {
            var typed = code.Select((letter, at) => at == place ? $"[{Letters[letter]}]" : $" {Letters[letter]} ");
            return $"code {string.Concat(typed)}\nup and down, left and right, Enter goes in, J does not";
        }
        if (lobby != null)
            return $"lobby {lobby.Code}\n{string.Join('\n', lobby.Players.Select(Said))}\nEnter: ready   L: leave\n{Net.Why}";
        if (Net.Status == NetStatus.Searching) return $"looking for a duel, {Net.Waited:0} s";
        if (!Net.Online) return $"{Net.Status}  {Net.Why}";
        return string.Join("    ", Net.Things.Select(thing => $"{thing.Name} {Greetings(thing)}"));
    }
}
