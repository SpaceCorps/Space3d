namespace Space3d.Tests;

/// <summary>What a key and a value of saved data can be, for <c>Net</c> and <c>NetRoom</c> alike.</summary>
public class SavedDataTests
{
    [Theory]
    [InlineData("settings")]
    [InlineData("A-z_0.9")]
    public void A_key(string key) => SavedData.CheckKey(key);

    [Theory]
    [InlineData("")]
    [InlineData("a key")]
    [InlineData("a/key")]
    [InlineData("clé")]
    [InlineData(".")]
    [InlineData("..")]
    public void Not_a_key(string key) => Assert.Throws<ArgumentException>(() => SavedData.CheckKey(key));

    [Fact]
    public void A_key_has_at_most_64_characters_and_a_value_16_KiB()
    {
        SavedData.CheckKey(new string('k', 64));
        Assert.Throws<ArgumentException>(() => SavedData.CheckKey(new string('k', 65)));
        SavedData.CheckValue(new string('v', 16 * 1024));
        Assert.Throws<ArgumentException>(() => SavedData.CheckValue(new string('v', 16 * 1024 + 1)));
        // As many bytes as UTF-8 takes, not characters.
        Assert.Throws<ArgumentException>(() => SavedData.CheckValue(new string('é', 8 * 1024 + 1)));
    }
}
