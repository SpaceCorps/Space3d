/// <summary>Not a game: things that C# steers, to measure what a tick costs.</summary>
public sealed class Bench : Game
{
    public override void Setup()
    {
        Input.Stick("move", Keys.Arrows);
        Light.Ambient(Colour.White, 0.4f);
    }
}

/// <summary>Makes the things. The scene file says how many and which way they are steered.</summary>
/// <remarks>
/// The rule steers towards a circle that is the same for every thing. It can be computed once a tick
/// (`behaviours-once`, `rows`, and `steer` of the Rust rule in `space3d-dotnet-steer-bench`) or for every thing
/// (`behaviours`, `entities`, `rows-each`, and `steer_each`): compare only ways that do the same work.
/// </remarks>
public sealed class Swarm : Behaviour
{
    public int Count = 100;
    /// <summary>behaviours, behaviours-once, entities, rows, rows-each, bodies, still, touch, rays, bulk, churn, garbage</summary>
    public string Way = "behaviours";

    /// <summary>The circle of this tick, for <see cref="OnceMover"/>.</summary>
    internal static Vector3 Circle;

    readonly Ray[] rays = new Ray[100];
    readonly RayHit[] hits = new RayHit[100];
    readonly List<Entity> living = [];
    Steered[] own = []; // for each dot, what a mover keeps in its fields
    int next;

    struct Steered { public Vector3 Going, Home; }

    static Vector3 At(float now) => new(MathF.Cos(now) * 3f, 0, MathF.Sin(now) * 3f);

    public override void Start()
    {
        var file = Way switch { "behaviours" => "assets/mover.ron", "behaviours-once" => "assets/once-mover.ron", "entities" => "assets/entity-mover.ron", "garbage" => "assets/careless.ron", "bodies" or "churn" => "assets/pusher.ron", _ => "assets/dot.ron" };
        own = new Steered[Count];
        var side = (int)MathF.Ceiling(MathF.Sqrt(Count));
        for (var i = 0; i < Count; i++)
        {
            var at = new Vector3((i % side - side / 2f) * 1.6f, 0.5f, (i / side - side / 2f) * 1.6f);
            living.Add(Spawn(file, at));
            own[i].Home = at;
        }
    }

    /// <summary>The steering of <see cref="Mover"/> over the rows. <paramref name="each"/>: with the circle for every
    /// thing, as Mover computes it, and otherwise once for all.</summary>
    void Steer(bool each)
    {
        var once = At(Time.Now);
        var step = Time.Step;
        var i = 0;
        foreach (ref var row in Rows<Dot>())
        {
            ref var mine = ref own[i++];
            var way = mine.Home + (each ? At(Time.Now) : once) - row.Position;
            var want = way / (way.Length() + 0.001f) * 5f;
            mine.Going += (want - mine.Going) * (2f * step);
            row.Position += mine.Going * step;
            row.Changed |= Changed.Position;
        }
    }

    public override void Tick()
    {
        switch (Way)
        {
            case "behaviours-once":
                Circle = At(Time.Now); // this thing is the first, so the movers of this tick see it
                break;
            case "rows":
                Steer(each: false);
                break;
            case "rows-each":
                Steer(each: true);
                break;
            case "touch":
                Position = Position; // one changed row: everything is copied back
                break;
            case "rays":
                for (var i = 0; i < 100; i++) hits[0] = Physics.Ray(new Vector3(i % 10, 5, i / 10), Dir.Down, 20f);
                break;
            case "bulk":
                for (var i = 0; i < 100; i++) rays[i] = new Ray(new Vector3(i % 10, 5, i / 10), Dir.Down, 20f);
                Physics.Rays(rays, hits);
                break;
            case "churn":
                // 1,000 things a second go and come.
                for (var i = 0; i < 1000 / 60; i++, next = (next + 1) % living.Count)
                {
                    living[next].Despawn();
                    living[next] = Spawn("assets/pusher.ron", new Vector3(Rng.Range(-9f, 9f), 3f, Rng.Range(-9f, 9f)));
                }
                break;
        }
    }
}

/// <summary>Steers itself towards a point that moves in a circle around its home.</summary>
public sealed class Mover : Behaviour
{
    Vector3 going, home;

    public override void Start() => home = Position;

    public override void Tick()
    {
        var target = home + new Vector3(MathF.Cos(Time.Now) * 3f, 0, MathF.Sin(Time.Now) * 3f);
        var way = target - Position;
        var want = way / (way.Length() + 0.001f) * 5f;
        going += (want - going) * (2f * Time.Step);
        Position += going * Time.Step;
    }
}

/// <summary>As <see cref="Mover"/>, with the circle that <see cref="Swarm"/> computed once for all.</summary>
public sealed class OnceMover : Behaviour
{
    Vector3 going, home;

    public override void Start() => home = Position;

    public override void Tick()
    {
        var target = home + Swarm.Circle;
        var way = target - Position;
        var want = way / (way.Length() + 0.001f) * 5f;
        going += (want - going) * (2f * Time.Step);
        Position += going * Time.Step;
    }
}

/// <summary>The same, written the longer way that many people will write.</summary>
public sealed class EntityMover : Behaviour
{
    Vector3 going, home;

    public override void Start() => home = Entity.Position;

    public override void Tick()
    {
        var target = home + new Vector3(MathF.Cos(Time.Now) * 3f, 0, MathF.Sin(Time.Now) * 3f);
        var way = target - Entity.Position;
        var want = way / (way.Length() + 0.001f) * 5f;
        going += (want - going) * (2f * Time.Step);
        Entity.Position += going * Time.Step;
    }
}

/// <summary>The same with a body: C# gives the speed, the physics does the rest.</summary>
public sealed class Pusher : Behaviour
{
    Vector3 home;

    public override void Start() => home = Position;

    public override void Tick()
    {
        var target = home + new Vector3(MathF.Cos(Time.Now) * 3f, 0, MathF.Sin(Time.Now) * 3f);
        var way = target - Position;
        var want = way / (way.Length() + 0.001f) * 5f;
        Velocity += (want - Velocity with { Y = 0 }) * (2f * Time.Step);
    }
}

public sealed class Dot : Behaviour;

/// <summary>What a careless game does: makes a list and a text for each thing in each tick.</summary>
public sealed class Careless : Behaviour
{
    public override void Tick()
    {
        var near = new List<float> { Position.X, Position.Z };
        var label = $"{near[0]:0.0}";
        Position += new Vector3(label.Length * 0.0001f, 0, 0);
    }
}
