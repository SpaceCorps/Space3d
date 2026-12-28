using System.Diagnostics;
using System.Reflection;

namespace Space3d;

/// <summary>One run of one game, for the shells: nothing that a game throws gets out of here.</summary>
internal sealed class Session(Engine engine)
{
    World? world;
    Assembly? game;
    uint seed = 1;

    /// <summary>What went wrong, for a person. Empty while all is well.</summary>
    public string Error { get; private set; } = "";
    public World? World => world;

    public void Use(Assembly assembly, uint seed)
    {
        game = assembly;
        this.seed = seed;
    }

    public int Start()
    {
        Error = "";
        engine.Forget();
        End();
        try
        {
            engine.CheckHash();
            Engine.Current = engine;
            World.Current = world = new World(engine, game ?? throw new InvalidOperationException("There is no game."), seed);
            Guard.Begin(10);
            world.Begin();
            engine.Finish();
            return 0;
        }
        catch (Exception error)
        {
            return Fail(error);
        }
    }

    public int Tick()
    {
        if (world == null) return 1;
        Engine.Current = engine;
        World.Current = world;
        try
        {
            Guard.Begin(5);
            if (engine.AppState == Wire.AppRuns) world.Step();
            else world.Away(engine.AppState == Wire.AppPaused);
            engine.Finish();
            return 0;
        }
        catch (Exception error)
        {
            return Fail(error);
        }
    }

    /// <summary>The input of a tick for the server, which the engine asks for outside the game's tick.</summary>
    public int Sample(Span<byte> to)
    {
        if (world?.Networked is not { } network) return 0;
        Engine.Current = engine;
        World.Current = world;
        try
        {
            world.Doing = "the input";
            Guard.Begin(5);
            return network.Sample(to);
        }
        catch (Exception error)
        {
            Fail(error);
            return 0;
        }
    }

    /// <summary>
    /// The movement of this player's thing for a tick that the engine predicts. When it throws, the game stops as
    /// after a tick, and the exception goes on to the caller, which tells the engine.
    /// </summary>
    public void Move(NetProtocol protocol, uint movement, ReadOnlySpan<byte> input, ref Pose pose, Span<byte> state, float dt)
    {
        if (world == null) return;
        Engine.Current = engine;
        World.Current = world;
        try
        {
            world.Doing = "[Movement]";
            protocol.Move(movement, input, ref pose, state, dt);
        }
        catch (Exception error)
        {
            Fail(error);
            throw;
        }
    }

    int Fail(Exception error)
    {
        engine.Forget();
        // .NET puts the exception of a constructor or of a static field into another one, which says nothing.
        while (error is TargetInvocationException or TypeInitializationException && error.InnerException is { } inner) error = inner;
        Error = $"{error.GetType().Name}: {Say(() => error.Message)}{(Where() is { Length: > 0 } where ? $"\nin {where}" : "")}\n{Say(() => Trace(error))}";
        End();
        return 1;
    }

    /// <summary>What ran last: also when it did not come back, and the page has to say it.</summary>
    public string Where() => world is { } one ? Say(one.Where) : "";

    /// <summary>No game runs any more, and whoever kept one of its things finds it gone.</summary>
    public void End()
    {
        world?.End();
        world = null;
        // A test's game is freed next, its engine with it: what logs after that is to find none, not freed memory.
        if (ReferenceEquals(Engine.Current, engine)) Engine.Current = null!;
    }

    /// <summary>
    /// The calls that led there. .NET for the browser cannot read which line a call is in, so a call of the game gets
    /// <c>[method+place]</c>: the page has the list of lines that the compile service made, and puts the line there.
    /// </summary>
    string Trace(Exception error)
    {
        var known = error.StackTrace ?? "";
        if (known.Contains(":line ")) return known;
        var text = new System.Text.StringBuilder();
        foreach (var frame in new StackTrace(error).GetFrames())
        {
            if (frame.GetMethod() is not { } method) continue;
            text.Append($"   at {method.DeclaringType}.{method.Name}");
            if (method.Module.Assembly == game) text.Append($" [{method.MetadataToken:x}+{frame.GetILOffset():x}]");
            text.Append('\n');
        }
        return text.ToString();
    }

    /// <summary>A text that the game makes itself, and that can fail too.</summary>
    static string Say(Func<string> text)
    {
        try
        {
            return text();
        }
        catch (Exception error)
        {
            return $"(its text cannot be shown: that throws a {error.GetType().Name})";
        }
    }
}
