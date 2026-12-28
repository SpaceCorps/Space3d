/// <summary>Roll to every gem, then through the gate.</summary>
public sealed class GemHunt : Game
{
    static readonly Vector3[] Places =
        [new(-6, 1, 5), new(6, 1, 5), new(-3, 1, 0), new(3, 1, 0), new(-6, 1, -5), new(6, 1, -5)];

    public int Found, Wins; // the tests look at these

    public bool GateIsOpen => Found == Places.Length;

    public bool IsPaused { get; private set; }

    public override void Setup()
    {
        Input.Stick("move", Keys.Arrows, Keys.Wasd);
        Input.Drag("move"); // a finger on a touch screen
        Input.Button("pause", Key.KeyP, Key.Escape); // Escape is also Back on an older Android
        Input.ScreenButton("pause", "II", Corner.TopRight); // for a finger or the mouse
    }

    public override void Tick()
    {
        if (Input.Pressed("pause")) Pause(!IsPaused);
    }

    /// <summary>On a phone, when its player turns to another app: the game waits for them.</summary>
    public override void Paused() => Pause(true);

    void Pause(bool on)
    {
        IsPaused = on;
        Input.ScreenButton("pause", on ? ">" : "II", Corner.TopRight);
        if (on) Ui.Text("pause", "Paused", Corner.Centre, size: 48);
        else Ui.Remove("pause");
    }

    public override void Start()
    {
        Light.Ambient(new Colour(0.5f, 0.6f, 1f), 0.35f);
        for (var x = 0; x < 9; x++)
            for (var z = 0; z < 9; z++)
                Spawn("assets/tile.ron", new Vector3(x * 2 - 8, 0, z * 2 - 8))
                    .Paint((x + z) % 2 == 0 ? new Colour(0.05f, 0.07f, 0.16f) : new Colour(0.08f, 0.11f, 0.24f));
        Begin();
    }

    void Begin()
    {
        Found = 0;
        foreach (var place in Places) Spawn("assets/gem.ron", place);
        Ui.Remove("message");
        ShowGems();
    }

    public void Take(Gem gem)
    {
        gem.Entity.Despawn();
        Found++;
        Sound.Play("assets/pick.wav", pitch: 1f + Found * 0.1f);
        ShowGems();
    }

    public void EnterGate()
    {
        if (!GateIsOpen) return;
        Wins++;
        Found = 0; // the gate shuts
        Sound.Play("assets/pick.wav", pitch: 0.6f);
        Ui.Text("message", "You win!", Corner.Centre, size: 72);
        After(3f, Begin);
    }

    void ShowGems() => Ui.Text("gems", GateIsOpen ? "Now to the gate!" : $"Gems {Found} of {Places.Length}", size: 32);
}

/// <summary>The ball that the player steers.</summary>
public sealed class Player : Behaviour<GemHunt>
{
    public float Speed = 7f; // the scene file can set public fields

    public override void Tick()
    {
        if (Game.IsPaused)
        {
            Velocity = Velocity with { X = 0, Z = 0 };
            Spin = Vector3.Zero;
            return;
        }
        var stick = Input.Stick("move");
        var want = new Vector3(stick.X, 0, -stick.Y) * Speed;
        Velocity = Maths.Lerp(Velocity with { Y = 0 }, want, 6f * Time.Step) with { Y = Velocity.Y };
    }

    public override void Hit(Entity other)
    {
        if (other.Get<Gem>() is { } gem) Game.Take(gem);
        if (other.Get<Gate>() != null) Game.EnterGate();
    }
}

/// <summary>Turns and floats until somebody takes it.</summary>
public sealed class Gem : Behaviour
{
    Quaternion tilt;
    Vector3 home;

    public override void Start() => (tilt, home) = (Rotation, Position);

    public override void Tick()
    {
        Rotation = Quaternion.CreateFromAxisAngle(Dir.Up, Time.Now * 1.5f) * tilt;
        Position = home + Dir.Up * (MathF.Sin(Time.Now * 2f + home.X) * 0.15f);
    }
}

/// <summary>Red while gems are missing, green when the player may pass.</summary>
public sealed class Gate : Behaviour<GemHunt>
{
    bool? shown;

    public override void Tick()
    {
        if (shown == Game.GateIsOpen) return;
        shown = Game.GateIsOpen;
        Entity.Paint(Game.GateIsOpen ? new Colour(0.1f, 2.5f, 1f, 0.6f) : new Colour(1.2f, 0.08f, 0.12f, 0.35f));
    }
}

/// <summary>The camera, always the same way behind its target.</summary>
public sealed class Follow : Behaviour
{
    public string Target = "player";
    Vector3 offset;

    public override void Start() => offset = Position - Find(Target).Position;

    public override void Tick() => Position = Maths.Lerp(Position, Find(Target).Position + offset, 4f * Time.Step);
}
