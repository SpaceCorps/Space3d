namespace Space3d;

/// <summary>
/// A lobby (<see cref="Net.Lobby"/>), where friends who have its code wait for one another until its host starts it:
/// <see cref="Net.Host"/> makes one, <see cref="Net.Join"/> goes into one.
/// </summary>
public sealed class NetLobby
{
    internal NetLobby(string code, bool hosting, int maxPlayers, NetLobbyPlayer[] players) =>
        (Code, Hosting, MaxPlayers, Players) = (code, hosting, maxPlayers, players);

    /// <summary>What friends give <see cref="Net.Join"/>: capital letters and digits.</summary>
    public string Code { get; }

    /// <summary>This player hosts it, and may start it (<see cref="Net.StartLobby"/>).</summary>
    public bool Hosting { get; }

    /// <summary>The most players that it takes.</summary>
    public int MaxPlayers { get; }

    /// <summary>Who is in it, in the order they came, the host first.</summary>
    public IReadOnlyList<NetLobbyPlayer> Players { get; }
}

/// <summary>A player in a lobby, whether they said that they are ready (<see cref="Net.Ready"/>), and whether they host it.</summary>
public readonly record struct NetLobbyPlayer(NetPlayer Player, bool Ready, bool Host);
