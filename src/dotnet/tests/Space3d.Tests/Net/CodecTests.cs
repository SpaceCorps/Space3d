using System.Numerics;

namespace Space3d.Tests;

// The types of a game, for the codec: NetProtocol reads this assembly (it has one NetRoom: CodecRoom).

public enum Team : byte { Red, Blue = 200 }

[NetInput]
public record struct Press(float Turn, bool Jump, Team Pick);

[Replicated(OwnerOnly = true)]
public record struct Everything(
    bool A, sbyte B, byte C, short D, ushort E, int F, uint G, long H, ulong I, float J, double K, Vector2 L, Vector3 M,
    Vector4 N, Quaternion O, Colour P, NetEntity Q, Team R);

public struct Hit
{
    public NetEntity Who;
    public float Damage;
}

[NetMessage(SentBy.Both, Reliable = false)]
public record struct Report([MaxLength(12)] string Title, [MaxLength(3)] Hit[] Hits, [MaxLength(4)] int[] Numbers, Team Winner);

public sealed class CodecRoom : NetRoom;

public class CodecTests
{
    static readonly NetProtocol Protocol = NetProtocol.Of(typeof(CodecRoom).Assembly);

    [Fact]
    public void The_bytes_of_a_struct_are_its_fields_in_the_order_of_their_names()
    {
        var packed = (NetPacked<Press>)Protocol.Input!;
        var bytes = new byte[packed.Size];
        packed.Pack(new Press(1.5f, true, Team.Blue), bytes);
        // Jump, Pick, Turn; 1.5 is 0x3FC00000, little-endian.
        Assert.Equal(new byte[] { 1, 200, 0, 0, 0xC0, 0x3F }, bytes);
        var back = default(Press);
        packed.Unpack(bytes, ref back);
        Assert.Equal(new Press(1.5f, true, Team.Blue), back);
    }

    [Fact]
    public void Every_kind_of_field_goes_there_and_back()
    {
        var value = new Everything(true, -2, 3, -4, 5, -6, 7, -8, 9, 1.25f, -2.5, new(1, 2), new(3, 4, 5),
            new(6, 7, 8, 9), new(0, 1, 0, 0), new Colour(0.1f, 0.2f, 0.3f, 0.4f), new NetEntity(11), Team.Blue);
        var state = Protocol.State(typeof(Everything));
        Assert.True(state.OwnerOnly);
        var packed = (NetPacked<Everything>)state.Packed;
        Assert.Equal(120, packed.Size);
        var bytes = new byte[packed.Size];
        packed.Pack(value, bytes);
        var back = default(Everything);
        packed.Unpack(bytes, ref back);
        Assert.Equal(value, back);
        // The codec of messages, by reflection, reads and writes the same bytes.
        var written = new NetWriter();
        state.Packed.Fields.Write(value, written);
        Assert.Equal(bytes, written.Written.ToArray());
        var from = new NetReader(bytes);
        Assert.Equal(value, (Everything)state.Packed.Fields.Read(ref from));
    }

    [Fact]
    public void A_message_carries_text_and_lists()
    {
        var report = Protocol.Message(typeof(Report));
        Assert.False(report.Reliable);
        Assert.Equal(SentBy.Both, report.By);
        var sent = new Report("héllo ✓", [new Hit { Who = new NetEntity(3), Damage = 0.5f }], [1, -1], Team.Blue);
        var back = (Report)report.Decode(report.Encode(sent));
        Assert.Equal(sent.Title, back.Title);
        Assert.Equal(sent.Hits, back.Hits);
        Assert.Equal(sent.Numbers, back.Numbers);
        Assert.Equal(sent.Winner, back.Winner);
        // Nothing is nothing.
        var empty = (Report)report.Decode(report.Encode(default(Report)));
        Assert.Equal(("", 0, 0), (empty.Title, empty.Hits.Length, empty.Numbers.Length));
    }

    [Fact]
    public void A_message_that_is_too_long_is_not_sent()
    {
        var report = Protocol.Message(typeof(Report));
        var title = Assert.Throws<ArgumentException>(() => report.Encode(new Report("0123456789abc", [], [], Team.Red)));
        Assert.Contains("[MaxLength] says 12", title.Message);
        var hits = Assert.Throws<ArgumentException>(() => report.Encode(new Report("", new Hit[4], [], Team.Red)));
        Assert.Contains("[MaxLength] says 3", hits.Message);
    }

    [Theory]
    [InlineData("[Replicated] public struct Wrong { public string Name; }", "send those in a message")]
    [InlineData("[NetMessage(SentBy.Client)] public struct Wrong { public string Name; }", "needs [MaxLength(n)]")]
    [InlineData("[NetInput] public struct Wrong { public float X; } public static class M { [Movement] public static void Move(Wrong input, ref Pose pose, float dt) { } }", "has to be: static void Move")]
    [InlineData("public sealed class Other : NetRoom;", "one NetRoom")]
    public void A_mistake_in_a_game_is_told(string code, string told)
    {
        var compiled = Play.Compile($"{code}\npublic sealed class Room : NetRoom;\npublic sealed class Screen : Game;");
        var game = System.Reflection.Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
        var error = Assert.Throws<InvalidOperationException>(() => NetProtocol.Of(game));
        Assert.Contains(told, error.Message);
    }
}
