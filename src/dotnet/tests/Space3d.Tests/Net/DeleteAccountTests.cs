using System.Buffers.Binary;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

namespace Space3d.Tests;

/// <summary>The deletion of the account as a player's program asks for it, and what it keeps of it afterwards.</summary>
public unsafe class DeleteAccountTests
{
    const string Server = "https://games.example";
    static byte* region;
    static NetStatus status;
    /// <summary>What the engine still has to answer of the calls of the player service.</summary>
    static readonly Queue<byte[]> answers = new();

    /// <summary>An engine whose connection stands as <see cref="status"/> says, with the answers above.</summary>
    static int Ask(uint op, int length)
    {
        var reply = op == Op.NetData ? (answers.TryDequeue(out var next) ? next : Words(0))
            : op == Op.NetAccount ? Words(0, 0, "", "", 0, 0)
            : Words((int)status, 0, 0, 0, "");
        reply.CopyTo(new Span<byte>(region + Wire.CallAt, Wire.CallBytes));
        return reply.Length;
    }

    /// <summary>Numbers as four bytes each, texts as their length and their UTF-8, filled to four bytes.</summary>
    static byte[] Words(params object[] words)
    {
        var bytes = new List<byte>();
        foreach (var word in words)
        {
            var text = word is string said ? Encoding.UTF8.GetBytes(said) : null;
            var number = new byte[4];
            BinaryPrimitives.WriteInt32LittleEndian(number, text?.Length ?? (int)word);
            bytes.AddRange(number);
            if (text == null) continue;
            bytes.AddRange(text);
            bytes.AddRange(new byte[-text.Length & 3]);
        }
        return [.. bytes];
    }

    /// <summary>The commands written so far: the number of each, and its words.</summary>
    static List<(uint Op, byte[] Words)> Commands()
    {
        var commands = new List<(uint, byte[])>();
        for (var at = region + Wire.CommandsAt; *(uint*)at != 0;)
        {
            var first = *(uint*)at;
            var length = (int)(first >> 16) * 4;
            commands.Add((first & 0xFFFF, new Span<byte>(at + 4, length).ToArray()));
            at += 4 + length;
        }
        return commands;
    }

    [Fact]
    public void Its_names_are_forgotten_once_it_is_deleted_and_not_before()
    {
        var compiled = Play.Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        var game = Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
        region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        try
        {
            var net = new World(new Engine(region, &Ask) { Networked = true }, game, 1).Network;
            var deleted = 0;
            var failures = new List<string>();
            net.Connect(Server, "Ann");
            status = NetStatus.Online;
            net.Poll();

            net.DeleteAccount(() => deleted++, failures.Add, null);
            answers.Enqueue(Words(1, 1, Wire.DataFailed, "cannot reach it"));
            net.Poll();
            Assert.Equal((0, "Ann"), (deleted, net.Name));
            Assert.Equal(["cannot reach it"], failures);
            // Still the same account, so this changes nothing.
            net.Connect(Server, "Ann");

            net.DeleteAccount(() => deleted++, failures.Add, null);
            answers.Enqueue(Words(1, 2, Wire.DataDone, ""));
            net.Poll();
            Assert.Equal((1, ""), (deleted, net.Name));
            // The same address again signs in again, without the old name.
            net.Connect(Server, null);
            // A server that the game names goes in place of that of the last Connect.
            net.DeleteAccount(null, null, " https://other.example ");

            var commands = Commands();
            Assert.Equal(
                [Op.NetSignIn, Op.NetDeleteAccount, Op.NetDeleteAccount, Op.NetSignIn, Op.NetDeleteAccount],
                commands.Select(command => command.Op));
            Assert.Equal(Words(Server, "Ann", "", "", 1), commands[1].Words);
            Assert.Equal(Words(Server, "", "", "", "play"), commands[3].Words);
            Assert.Equal(Words("https://other.example", "", "", "", 3), commands[4].Words);
        }
        finally
        {
            NativeMemory.Free(region);
        }
    }
}
