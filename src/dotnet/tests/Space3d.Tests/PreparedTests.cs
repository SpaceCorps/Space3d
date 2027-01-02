using Space3d.Testing;

namespace Space3d.Tests;

public sealed class PreparedTests : IDisposable
{
    readonly string folder = Directory.CreateTempSubdirectory("space3d-prepared-").FullName;

    public void Dispose() => Directory.Delete(folder, recursive: true);

    [Fact]
    public void BuildsOnceAndGivesCopies()
    {
        var builds = 0;
        var prepared = new Prepared<List<int>>(() => { Interlocked.Increment(ref builds); return [1, 2]; },
            copy: list => [.. list]);
        Parallel.For(0, 16, i => prepared.Fresh().Add(i));
        Assert.Equal([1, 2], prepared.Value);
        Assert.Equal(1, builds);
        Assert.Throws<InvalidOperationException>(() => new Prepared<int>(() => 1).Fresh());
    }

    [Fact]
    public void SnapshotIsBuiltOnceUntilAnInputChanges()
    {
        var assets = Directory.CreateDirectory(Path.Combine(folder, "assets")).FullName;
        var level = Path.Combine(assets, "level.ron");
        File.WriteAllText(level, "one");
        var kept = Path.Combine(folder, "kept");
        var builds = 0;
        byte[] Get(string seed) => Snapshot.GetOrBuild("level", () => [(byte)builds++], [seed], [assets], kept);

        Assert.Equal([0], Get("1"));
        Assert.Equal([0], Get("1"));
        Assert.Equal([1], Get("2"));
        File.WriteAllText(level, "two");
        Assert.Equal([2], Get("2"));
        Assert.Single(Directory.GetFiles(kept, "*.bin"));
        Assert.Throws<FileNotFoundException>(() =>
            Snapshot.GetOrBuild("x", () => [], paths: [Path.Combine(folder, "none")], directory: kept));
    }

    [Fact]
    public void AskersAtOnceShareOneBuild()
    {
        var builds = 0;
        var askers = Enumerable.Range(0, 8).Select(_ => new Thread(() => Snapshot.GetOrBuild("slow",
            () => { Interlocked.Increment(ref builds); Thread.Sleep(30); return [9]; }, directory: folder))).ToList();
        askers.ForEach(thread => thread.Start());
        askers.ForEach(thread => thread.Join());
        Assert.Equal(1, builds);
    }
}
