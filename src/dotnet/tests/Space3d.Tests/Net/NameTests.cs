using System.Reflection;
using System.Runtime.InteropServices;

namespace Space3d.Tests;

/// <summary>The player's name: the one that <c>Net.Connect</c> gives, and the one that <c>Net.Name</c> sets.</summary>
public unsafe class NameTests
{
    /// <summary>No engine answers: a connect and a name are only commands, written to the shared memory.</summary>
    static int Ask(uint op, int length) => 0;

    [Fact]
    public void A_name_set_before_the_first_Connect_counts_until_Connect_is_given_another()
    {
        var compiled = Play.Compile("public sealed class Screen : Game; public sealed class AnyRoom : NetRoom;");
        var game = Assembly.Load(compiled.Dll ?? throw new InvalidOperationException(string.Join('\n', compiled.Messages)));
        var region = (byte*)NativeMemory.AllocZeroed(Wire.RegionBytes);
        try
        {
            var net = new World(new Engine(region, &Ask) { Networked = true }, game, 1).Network;
            net.Name = "Ann";
            net.Connect("https://example.com", "Player");
            Assert.Equal("Ann", net.Name);
            net.Connect("https://example.com", "Player");
            Assert.Equal("Ann", net.Name);
            net.Connect("https://example.com", "Ben");
            Assert.Equal("Ben", net.Name);
        }
        finally
        {
            NativeMemory.Free(region);
        }
    }
}
