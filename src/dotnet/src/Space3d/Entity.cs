using System.Numerics;

namespace Space3d;

/// <summary>
/// A thing in the world. There is one object for each thing, from its spawn to its end: two handles of the same
/// thing are equal, and an old one never reaches a new thing in the same slot.
/// </summary>
public sealed unsafe class Entity
{
    // A class and not a value, so that `Entity.Position = ...`, `hit.Entity.Position = ...` and
    // `list[0].Position = ...` compile. It is made at the spawn, so a tick makes nothing.
    internal readonly int Slot;
    internal readonly uint Generation;
    internal readonly Row* Row;
    internal readonly List<Behaviour> Behaviours;

    internal Entity(int slot, uint generation, Row* row, List<Behaviour> behaviours, string name)
    {
        Slot = slot;
        Generation = generation;
        Row = row;
        Behaviours = behaviours;
        Name = name;
    }

    /// <summary>Whether the thing is still there.</summary>
    public bool Alive { get; internal set; } = true;

    /// <summary>The name in the scene file, or in a multiplayer game the name the server gave the thing.</summary>
    public string Name { get; internal set; }

    Row* Read()
    {
        if (!Alive) World.Gone(this);
        return Row;
    }

    Row* Write(uint bit)
    {
        if (!Alive) World.Gone(this);
        Row->Changed |= bit;
        Engine.Current.RowsChanged = true;
        return Row;
    }

    public Vector3 Position
    {
        get => Read()->Position;
        set => Write(Wire.ChangedPosition)->Position = value;
    }

    public Quaternion Rotation
    {
        get => Read()->Rotation;
        set => Write(Wire.ChangedRotation)->Rotation = value;
    }

    public Vector3 Scale
    {
        get => Read()->Scale;
        set => Write(Wire.ChangedScale)->Scale = value;
    }

    /// <summary>Metres per second. Only things with a dynamic body have one.</summary>
    public Vector3 Velocity
    {
        get => Read()->Velocity;
        set => World.Moving(Write(Wire.ChangedVelocity), this)->Velocity = value;
    }

    /// <summary>Radians per second. Only things with a dynamic body have one.</summary>
    public Vector3 Spin
    {
        get => Read()->Spin;
        set => World.Moving(Write(Wire.ChangedSpin), this)->Spin = value;
    }

    /// <summary>The first behaviour of this class, or null.</summary>
    public T? Get<T>() where T : Behaviour
    {
        if (Alive)
            foreach (var behaviour in Behaviours)
                if (behaviour is T found) return found;
        return null;
    }

    /// <summary>Give the thing one more behaviour.</summary>
    public T Add<T>(T behaviour) where T : Behaviour
    {
        World.Current.Attach(this, behaviour);
        return behaviour;
    }

    public void Paint(Colour colour)
    {
        if (!Alive) World.Gone(this);
        Engine.Current.Colour(Slot, Generation, colour);
    }

    /// <summary>Remove the thing. Its behaviours do not tick again.</summary>
    public void Despawn() => World.Current.Despawn(this);

    public override string ToString() => Alive ? Name : $"{Name} (gone)";
}
