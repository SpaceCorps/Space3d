using System.Text;

namespace Space3d;

/// <summary>The rules of saved data, the same for a player (<see cref="Net"/>) and a room (<see cref="NetRoom"/>).</summary>
internal static class SavedData
{
    /// <summary>The most bytes of a value, as UTF-8.</summary>
    public const int MostValue = 16 * 1024;

    public static void CheckKey(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        var good = key.Length is >= 1 and <= 64;
        foreach (var c in key) good &= char.IsAsciiLetterOrDigit(c) || c is '_' or '.' or '-';
        // In the address of a request, "." and ".." are not names: they would never reach the server.
        good &= key is not ("." or "..");
        if (!good) throw new ArgumentException($"\"{key}\" is not a key: 1 to 64 of A-Z a-z 0-9 _ . - are, but not . or ..");
    }

    public static void CheckValue(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        if (Encoding.UTF8.GetByteCount(value) > MostValue)
            throw new ArgumentException("A saved value is text of at most 16 KiB.");
    }
}
