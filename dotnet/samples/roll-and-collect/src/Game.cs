/// <summary>Roll the ball with the arrow keys or WASD, jump with Space, and collect the falling cubes.</summary>
public sealed class RollAndCollect : Game
{
    public int Score;

    public override void Setup()
    {
        Scene = "assets/scene.ron";
        Input.Stick("move", Keys.Wasd, Keys.Arrows);
        Input.Button("jump", Key.Space);
    }

    public override void Start()
    {
        Light.Ambient(new Colour(0.65f, 0.75f, 1f), 0.25f);
        Every(1.5f, DropCube);
        ShowScore();
    }

    void DropCube()
    {
        if (All<Cube>().Count < 10)
            Spawn("assets/cube.ron", new Vector3(Rng.Range(-6f, 6f), 8f, Rng.Range(-6f, 6f)));
    }

    public void Collect(Cube cube)
    {
        Score += cube.Points;
        Sound.Play("assets/pick.wav", pitch: 1f + Score % 12 * 0.06f);
        cube.Entity.Despawn();
        ShowScore();
    }

    void ShowScore() => Ui.Text("score", $"Score {Score}", Corner.TopLeft, size: 32);
}

public sealed class Ball : Behaviour<RollAndCollect>
{
    public float Speed = 6f, Jump = 5.5f; // the scene file can set these
    Vector3 start;

    public override void Start() => start = Position;

    public override void Tick()
    {
        var stick = Input.Stick("move");
        var want = new Vector3(stick.X, 0, -stick.Y) * Speed;
        var flat = Maths.Lerp(Velocity with { Y = 0 }, want, 8f * Time.Step);
        Velocity = flat with { Y = Velocity.Y };
        if (Input.Pressed("jump") && Physics.Ray(Position, Dir.Down, 0.6f, ignore: Entity).Hit)
            Velocity = Velocity with { Y = Jump };
        if (Position.Y < -10f)
        {
            Position = start;
            Velocity = default;
        }
    }

    public override void Hit(Entity other)
    {
        if (other.Get<Cube>() is { } cube) Game.Collect(cube);
    }
}

public sealed class Cube : Behaviour
{
    public int Points = 1;

    public override void Tick()
    {
        if (Position.Y < -10f) Entity.Despawn();
    }
}

public sealed class Follow : Behaviour
{
    public string Target = "ball";
    Vector3 offset;

    public override void Start() => offset = Position - Find(Target).Position;

    public override void Tick() =>
        Position = Maths.Lerp(Position, Find(Target).Position + offset, 4f * Time.Step);
}
