namespace Space3d.Tests;

/// <summary>The addresses that <c>Net.Connect</c> takes for a server with accounts.</summary>
public class AddressTests
{
    [Theory]
    [InlineData("https://example.com")]
    [InlineData("https://example.com:7777/")]
    [InlineData("http://127.0.0.1:7777")]
    [InlineData("http://LocalHost")]
    [InlineData("http://[::1]:7777")]
    public void An_address_of_a_server_with_accounts(string address) => NetPlay.CheckAccounts(address);

    [Theory]
    [InlineData("example.com:7777", "neither https://")]
    [InlineData("tcp://example.com", "neither https://")]
    [InlineData("https://example.com/play", "a path")]
    [InlineData("https://example.com?room=1", "a path")]
    [InlineData("https://me@example.com", "a user")]
    [InlineData("https://", "no host")]
    [InlineData("http://192.168.0.2:7777", "only for this computer")]
    public void A_wrong_address_says_what_to_write(string address, string why)
    {
        var thrown = Assert.Throws<ArgumentException>(() => NetPlay.CheckAccounts(address));
        Assert.Contains(why, thrown.Message);
        Assert.EndsWith("Write https://host or https://host:port.", thrown.Message);
    }
}
