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
public sealed class Swarm : Behaviour
{
    public int Count = 100;
    /// <summary>behaviours, entities, rows, bodies, still, touch, rays, bulk, churn, garbage</summary>
    public string Way = "behaviours";

    readonly Ray[] rays = new Ray[100];
    readonly RayHit[] hits = new RayHit[100];
    readonly List<Entity> living = [];
    float[] own = []; // for each dot: speed x, z and home x, z
    int next;

    public override void Start()
    {
        var file = Way switch { "behaviours" => "assets/mover.ron", "entities" => "assets/entity-mover.ron", "garbage" => "assets/careless.ron", "bodies" or "churn" => "assets/pusher.ron", _ => "assets/dot.ron" };
        own = new float[Count * 4];
        var side = (int)MathF.Ceiling(MathF.Sqrt(Count));
        for (var i = 0; i < Count; i++)
        {
            var at = new Vector3((i % side - side / 2f) * 1.6f, 0.5f, (i / side - side / 2f) * 1.6f);
            living.Add(Spawn(file, at));
            (own[i * 4 + 2], own[i * 4 + 3]) = (at.X, at.Z);
        }
    }

    public override void Tick()
    {
        switch (Way)
        {
            case "rows":
                var (x, z) = (MathF.Cos(Time.Now) * 3f, MathF.Sin(Time.Now) * 3f);
                var step = Time.Step;
                var at = 0;
                foreach (ref var row in Rows<Dot>())
                {
                    // The same steering as in Mover, written with plain numbers.
                    var (dx, dz) = (own[at + 2] + x - row.Position.X, own[at + 3] + z - row.Position.Z);
                    var far = MathF.Sqrt(dx * dx + dz * dz) + 0.001f;
                    var vx = own[at] += (dx / far * 5f - own[at]) * 2f * step;
                    var vz = own[at + 1] += (dz / far * 5f - own[at + 1]) * 2f * step;
                    at += 4;
                    row.Position.X += vx * step;
                    row.Position.Z += vz * step;
                    row.Changed |= Changed.Position;
                }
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
