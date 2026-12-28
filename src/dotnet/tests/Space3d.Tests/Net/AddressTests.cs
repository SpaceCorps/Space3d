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

    [Theory]
    [InlineData("https://game.example.com")]
    [InlineData("https://game.example.com:8443")]
    [InlineData("http://192.168.0.2:7777")] // the sign-in then says that it wants https
    [InlineData("https://127.example.com")]
    [InlineData("http://127.0.0.1:7777")]
    [InlineData("http://localhost:7777")]
    [InlineData("http://[::1]:7777")]
    public void A_page_takes_the_server_it_came_from(string origin) => Assert.Equal(origin, NetPlay.PageServer(origin));

    [Theory]
    [InlineData("http://localhost:4780")]
    [InlineData("http://localhost")]
    [InlineData("https://127.0.0.1")]
    [InlineData("http://127.0.0.2:8080")]
    [InlineData("http://[::1]:8080")]
    [InlineData("http://game.localhost:4780")]
    [InlineData("file://")]
    [InlineData("null")]
    [InlineData("")]
    [InlineData(null)]
    public void A_page_of_this_computer_or_of_nowhere_takes_no_server(string? origin) => Assert.Null(NetPlay.PageServer(origin));
}
