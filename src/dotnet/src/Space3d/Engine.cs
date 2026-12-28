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

    /// <summary>The shell plays multiplayer games: it put the engine's network client on its app.</summary>
    public bool Networked;
    /// <summary>The server's address and the player's name, as the shell was told: they win over the game's.</summary>
    public string? Server, PlayerName;
    /// <summary>
    /// The "server" of game.json, or else, on a page that says its server is where it is, that address. The game's code
    /// wins over it.
    /// </summary>
    public string? GameServer;
    /// <summary>On the web, where the page is: its server, when nothing names one (see NetPlay.PageServer).</summary>
    public string? PageOrigin;
    /// <summary>Where the desktop keeps the accounts of multiplayer games; empty on the web, whose page keeps them.</summary>
    public string DataFolder = "";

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

    /// <summary><see cref="Wire.AppRuns"/> for a tick, else the news that the app left the screen or came back.</summary>
    public uint AppState => Header->AppState;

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

    public void ScreenButton(int action, Corner corner, string label)
    {
        var words = Command(Op.ScreenButton, 8 + Room(label));
        words.UInt((uint)action);
        words.UInt((uint)corner);
        words.Text(label);
        End(words);
    }

    public void Quit() => End(Command(Op.Quit, 0));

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

    public void NetConnect(string url, string name)
    {
        var words = Command(Op.NetConnect, Room(url) + Room(name));
        words.Text(url);
        words.Text(name);
        End(words);
    }

    public void NetLeave() => End(Command(Op.NetLeave, 0));

    public void NetSignIn(in NetWho who, string mode) => Join(Op.NetSignIn, who, mode);

    public void NetMatch(in NetWho who, string mode) => Join(Op.NetMatch, who, mode);

    public void NetJoin(in NetWho who, string code) => Join(Op.NetJoin, who, code);

    /// <summary>A command whose last text is <paramref name="last"/>: a mode, or the code of a lobby.</summary>
    void Join(uint op, in NetWho who, string last)
    {
        var words = For(op, who, Room(last));
        words.Text(last);
        End(words);
    }

    public void NetHost(in NetWho who, string mode, int most)
    {
        var words = For(Op.NetHost, who, Room(mode) + 4);
        words.Text(mode);
        words.UInt((uint)most);
        End(words);
    }

    public void NetReady(bool ready)
    {
        var words = Command(Op.NetReady, 4);
        words.UInt(ready ? 1u : 0u);
        End(words);
    }

    public void NetStartLobby() => End(Command(Op.NetStartLobby, 0));

    public void NetSignOut() => End(Command(Op.NetSignOut, 0));

    public void NetLoad(in NetWho who, uint request, string key)
    {
        var words = For(Op.NetLoad, who, 4 + Room(key));
        words.UInt(request);
        words.Text(key);
        End(words);
    }

    public void NetSave(in NetWho who, uint request, string key, string value)
    {
        var words = For(Op.NetSave, who, 4 + Room(key) + Room(value));
        words.UInt(request);
        words.Text(key);
        words.Text(value);
        End(words);
    }

    public void NetLeaderboard(in NetWho who, uint request, string board, int top)
    {
        var words = For(Op.NetLeaderboard, who, 8 + Room(board));
        words.UInt(request);
        words.Text(board);
        words.UInt((uint)top);
        End(words);
    }

    public void NetMyScore(in NetWho who, uint request, string board)
    {
        var words = For(Op.NetMyScore, who, 4 + Room(board));
        words.UInt(request);
        words.Text(board);
        End(words);
    }

    /// <summary>The account of <paramref name="who"/> is deleted.</summary>
    public void NetDeleteAccount(in NetWho who, uint request)
    {
        var words = For(Op.NetDeleteAccount, who, 4);
        words.UInt(request);
        End(words);
    }

    /// <summary>The account's name becomes that of <paramref name="who"/>.</summary>
    public void NetName(in NetWho who) => End(For(Op.NetName, who, 0));

    /// <summary>Begin a command about the account <paramref name="who"/> says, with <paramref name="more"/> bytes after it.</summary>
    Words For(uint op, in NetWho who, int more)
    {
        var words = Command(op, Room(who.Url) + Room(who.Name) + Room(who.Profile) + Room(who.Folder) + more);
        words.Text(who.Url);
        words.Text(who.Name);
        words.Text(who.Profile);
        words.Text(who.Folder);
        return words;
    }

    public void NetSend(int message, ReadOnlySpan<byte> bytes)
    {
        var words = Command(Op.NetSend, 4 + 8 + bytes.Length);
        words.UInt((uint)message);
        words.Bytes(bytes);
        End(words);
    }

    public void NetBind(uint id, Vector3 at, ReadOnlySpan<Entity> parts)
    {
        var words = Command(Op.NetBind, 20 + parts.Length * 8);
        words.UInt(id);
        words.Vector(at);
        words.UInt((uint)parts.Length);
        foreach (var part in parts)
        {
            words.UInt((uint)part.Slot);
            words.UInt(part.Generation);
        }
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

    /// <summary>What happened on the network since the last question, copied to <paramref name="to"/>; its length.</summary>
    public int NetPoll(byte[] to)
    {
        var length = Ask(Op.NetPoll, 0);
        new ReadOnlySpan<byte>(region + Wire.CallAt, length).CopyTo(to);
        return length;
    }

    /// <summary>Where the sign-in of an account stands, copied to <paramref name="to"/>; its length.</summary>
    public int NetAccount(byte[] to)
    {
        var length = Ask(Op.NetAccount, 0);
        new ReadOnlySpan<byte>(region + Wire.CallAt, length).CopyTo(to);
        return length;
    }

    /// <summary>Who is in the lobby that the player is in, copied to <paramref name="to"/>; its length.</summary>
    public int NetLobbyState(byte[] to)
    {
        var length = Ask(Op.NetLobbyState, 0);
        new ReadOnlySpan<byte>(region + Wire.CallAt, length).CopyTo(to);
        return length;
    }

    /// <summary>The next answer of a load, a save or a leaderboard, copied to <paramref name="to"/>; its length.</summary>
    public int NetData(byte[] to)
    {
        var length = Ask(Op.NetData, 0);
        new ReadOnlySpan<byte>(region + Wire.CallAt, length).CopyTo(to);
        return length;
    }

    /// <summary>A replicated struct of a thing, packed. False when it has none.</summary>
    public bool NetState(uint id, int state, Span<byte> to)
    {
        CallWords[0] = id;
        CallWords[1] = (uint)state;
        var length = Ask(Op.NetState, 8);
        if (CallWords[0] == 0 || length != 4 + to.Length) return false;
        new ReadOnlySpan<byte>(region + Wire.CallAt + 4, to.Length).CopyTo(to);
        return true;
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

/// <summary>
/// Which account a command is about: the one at this server for this profile (empty: the one that no other running
/// copy holds), kept in this folder, under this name (empty: the account's own).
/// </summary>
internal readonly record struct NetWho(string Url, string Name, string Profile, string Folder);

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
        Fill();
    }

    /// <summary>A length, then that many bytes.</summary>
    public void Bytes(ReadOnlySpan<byte> bytes)
    {
        UInt((uint)bytes.Length);
        bytes.CopyTo(new Span<byte>(at, bytes.Length));
        at += bytes.Length;
        Fill();
    }

    /// <summary>Up to four bytes.</summary>
    void Fill()
    {
        while ((at - start) % 4 != 0) *at++ = 0;
    }

    public readonly int Close()
    {
        var length = (int)(at - start);
        *(uint*)start = op | (uint)(length / 4 - 1) << 16;
        return length;
    }
}

/// <summary>Reads an answer: the first <paramref name="length"/> bytes, or all of them.</summary>
internal sealed class Reader(byte[] bytes, int length = -1)
{
    int at;

    public bool AtEnd => at >= (length < 0 ? bytes.Length : length);

    public int Int()
    {
        at += 4;
        return BinaryPrimitives.ReadInt32LittleEndian(bytes.AsSpan(at - 4));
    }

    public uint UInt() => (uint)Int();

    /// <summary>A length, then that many bytes.</summary>
    public ReadOnlySpan<byte> Counted()
    {
        var count = Int();
        var found = bytes.AsSpan(at, count);
        at += count + 3 & ~3;
        return found;
    }

    public Quaternion Quaternion() => new(Float(), Float(), Float(), Float());

    public float Float()
    {
        at += 4;
        return BinaryPrimitives.ReadSingleLittleEndian(bytes.AsSpan(at - 4));
    }

    public Vector3 Vector() => new(Float(), Float(), Float());

    public string Text() => Encoding.UTF8.GetString(Counted());
}
