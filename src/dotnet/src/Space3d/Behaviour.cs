using System.Numerics;

namespace Space3d;

/// <summary>
/// A component of your own. Public fields are its settings: a scene file can set them.
/// </summary>
public abstract unsafe class Behaviour
{
    // Straight into the shared rows: a property costs one step and no search. Null before the behaviour is on a
    // thing, and from the end of the tick in which its thing went.
    internal Row* Row;
    internal bool Started, Gone, Ticks;

    /// <summary>The thing this behaviour is on.</summary>
    public Entity Entity { get; internal set; } = null!;

    public Vector3 Position
    {
        get => There()->Position;
        set => Write(Wire.ChangedPosition)->Position = value;
    }

    public Quaternion Rotation
    {
        get => There()->Rotation;
        set => Write(Wire.ChangedRotation)->Rotation = value;
    }

    public Vector3 Scale
    {
        get => There()->Scale;
        set => Write(Wire.ChangedScale)->Scale = value;
    }

    /// <summary>Metres per second. Only things with a dynamic body have one.</summary>
    public Vector3 Velocity
    {
        get => There()->Velocity;
        set => World.Moving(Write(Wire.ChangedVelocity), Entity)->Velocity = value;
    }

    /// <summary>Radians per second. Only things with a dynamic body have one.</summary>
    public Vector3 Spin
    {
        get => There()->Spin;
        set => World.Moving(Write(Wire.ChangedSpin), Entity)->Spin = value;
    }

    Row* There()
    {
        var row = Row;
        if (row == null) World.Dead(this);
        return row;
    }

    Row* Write(uint bit)
    {
        var row = There();
        row->Changed |= bit;
        Engine.Current.RowsChanged = true;
        return row;
    }

    /// <summary>Once, before the first <see cref="Tick"/>.</summary>
    public virtual void Start() { }

    /// <summary>60 times a second, after the physics.</summary>
    public virtual void Tick() { }

    /// <summary>This thing and another began to touch.</summary>
    public virtual void Hit(Entity other) { }

    /// <summary>This thing and another stopped touching. Not when the other one is removed.</summary>
    public virtual void Left(Entity other) { }

    protected static Entity Spawn(string scene, Vector3 at) => World.Current.Spawn(scene, true, at)[0];
    protected static Entity Find(string name) => World.Current.Find(name);
    protected static Things<T> All<T>() where T : Behaviour => World.Current.All<T>();
    protected static Rows<T> Rows<T>() where T : Behaviour => World.Current.RowsOf<T>();
    protected void After(float seconds, System.Action what) => World.Current.Timer(this, seconds, false, what);
    protected void Every(float seconds, System.Action what) => World.Current.Timer(this, seconds, true, what);
}

/// <summary>A behaviour that knows the class of its game.</summary>
public abstract class Behaviour<TGame> : Behaviour where TGame : Game
{
    protected static TGame Game => (TGame)World.Current.Game;
}

/// <summary>The game itself. There is one, and it is made new at each start.</summary>
public abstract class Game
{
    /// <summary>The first scene file.</summary>
    protected internal string Scene = "assets/scene.ron";

    /// <summary>Before anything is loaded: the controls and the first scene.</summary>
    public virtual void Setup() { }

    /// <summary>When the first scene is there.</summary>
    public virtual void Start() { }

    /// <summary>60 times a second, after all behaviours.</summary>
    public virtual void Tick() { }

    /// <summary>
    /// The app left the screen, as a phone's does when its player turns to another one. No tick runs until
    /// <see cref="Resumed"/>: a game that should wait for its player pauses here. A desktop game is never told.
    /// No frame runs either, so what this asks of the network, as with <c>Net.Send</c>, and <see cref="App.Quit"/>
    /// wait until the app is back. A message is lost if the connection ends before that.
    /// </summary>
    public virtual void Paused() { }

    /// <summary>The app is back after <see cref="Paused"/>.</summary>
    public virtual void Resumed() { }

    protected static Entity Spawn(string scene, Vector3 at) => World.Current.Spawn(scene, true, at)[0];
    protected static Entity Find(string name) => World.Current.Find(name);
    protected static Things<T> All<T>() where T : Behaviour => World.Current.All<T>();
    protected static Rows<T> Rows<T>() where T : Behaviour => World.Current.RowsOf<T>();
    protected static void After(float seconds, System.Action what) => World.Current.Timer(null, seconds, false, what);
    protected static void Every(float seconds, System.Action what) => World.Current.Timer(null, seconds, true, what);
}
