using System.Diagnostics.CodeAnalysis;
using System.Numerics;
using System.Reflection;

namespace Space3d;

/// <summary>Behaviours of one class, in the order they were made. Things that go during the loop are skipped.</summary>
public readonly struct Things<T> where T : Behaviour
{
    readonly List<Behaviour> list;
    internal Things(List<Behaviour> list) => this.list = list;

    public int Count
    {
        get
        {
            var count = 0;
            foreach (var one in list) if (!one.Gone) count++;
            return count;
        }
    }

    public Enumerator GetEnumerator() => new(list);

    public struct Enumerator
    {
        readonly List<Behaviour> list;
        readonly int count;
        int at;

        // What is made during the loop comes the next time.
        internal Enumerator(List<Behaviour> list) => (this.list, count, at) = (list, list.Count, -1);
        public readonly T Current => (T)list[at];

        public bool MoveNext()
        {
            while (++at < count)
                if (!list[at].Gone) return true;
            return false;
        }
    }
}

/// <summary>What was written in a <see cref="Row"/>. The engine takes only what is marked.</summary>
public static class Changed
{
    public const uint Position = Wire.ChangedPosition, Rotation = Wire.ChangedRotation, Scale = Wire.ChangedScale,
        Velocity = Wire.ChangedVelocity, Spin = Wire.ChangedSpin;
}

/// <summary>
/// The rows of all things with a behaviour of one class: the fast way for thousands of things.
/// Mark what you write: <c>row.Changed |= Changed.Position</c>.
/// </summary>
public readonly unsafe struct Rows<T> where T : Behaviour
{
    readonly List<Behaviour> list;
    internal Rows(List<Behaviour> list) => this.list = list;
    public Enumerator GetEnumerator() => new(list);

    public struct Enumerator
    {
        readonly List<Behaviour> list;
        readonly int count;
        int at;
        Row* row;

        internal Enumerator(List<Behaviour> list) => (this.list, count, at) = (list, list.Count, -1);
        public readonly ref Row Current => ref *row;

        public bool MoveNext()
        {
            while (++at < count)
            {
                var one = list[at];
                if (one.Gone) continue;
                row = one.Row;
                return true;
            }
            return false;
        }
    }
}

/// <summary>Everything C# keeps about the things in the world.</summary>
internal sealed unsafe class World
{
    public static World Current = null!;

    sealed class Class
    {
        public required Type Type;
        public required bool Ticks;
        public readonly List<Behaviour> All = [];
        public readonly Dictionary<string, FieldInfo> Fields = [];
    }

    sealed class Blueprint
    {
        public required string Name;
        public required bool Body;
        public required Vector3 Position, Scale;
        public required Quaternion Rotation;
        public required List<(Class Class, List<(FieldInfo Field, object Value)> Values)> Components;
    }

    sealed class Clock
    {
        public required Behaviour? Owner;
        public required int Next, Period;
        public required System.Action What;
    }

    readonly Engine engine;
    readonly Assembly game;
    NetPlay? network;
    readonly Type[] types;
    readonly Dictionary<Type, Class> classes = [];
    readonly Dictionary<string, Blueprint[]> scenes = [];
    readonly Dictionary<string, int> actions = [];
    readonly Dictionary<string, (string, Corner, float, Colour)> texts = [];
    readonly Dictionary<string, (string, Corner)> screenButtons = [];
    readonly List<Behaviour> order = [];
    readonly List<Clock> clocks = [];
    readonly Stack<int> free = [];
    readonly List<Entity> freed = [];
    int slots;
    bool swept;

    /// <summary>What is in each slot, or was there last.</summary>
    public readonly List<Entity> Things = [];
    public readonly Random32 Random;
    public Game Game = null!;
    public int Tick;
    /// <summary>The game asked to be closed.</summary>
    public bool QuitAsked { get; private set; }

    /// <summary>What ran last, for the message when it throws.</summary>
    public string Doing = "";
    Behaviour? doing;
    Type? making;
    bool warned;

    public World(Engine engine, Assembly game, uint seed)
    {
        this.engine = engine;
        this.game = game;
        types = game.GetTypes();
        Random = new Random32(seed);
    }

    /// <summary>What <see cref="Net"/> keeps, made at its first use.</summary>
    public NetPlay Network => network ??= engine.Networked
        ? new NetPlay(this, engine, NetProtocol.Of(game))
        : throw new InvalidOperationException(NetProtocol.IfAny(game) == null
            ? "Net is for multiplayer games, which have a class that derives from NetRoom; this one has none."
            : "There is no network here: multiplayer games are played by the desktop player and on the web page.");

    /// <summary>The same, if the game used it.</summary>
    public NetPlay? Networked => network;

    // ---- the four entries ----------------------------------------------------------------

    public void Begin()
    {
        Type? found = null;
        foreach (var type in types)
        {
            if (!type.IsSubclassOf(typeof(Game)) || type.IsAbstract) continue;
            if (found != null) throw new InvalidOperationException($"There are two games: {found.Name} and {type.Name}.");
            found = type;
        }
        if (found == null) throw new InvalidOperationException("There is no class that is a Game: `class MyGame : Game`.");
        Doing = $"{found.Name}.Setup";
        making = found;
        Game = (Game)Activator.CreateInstance(found)!;
        making = null;
        Game.Setup();
        Doing = Game.Scene;
        Spawn(Game.Scene, false, default);
        Doing = $"{found.Name}.Start";
        Game.Start();
        Sweep();
        engine.RowsUsed = slots;
    }

    public void Step()
    {
        network?.Poll();
        Touches();
        Clocks();
        Doing = "Tick";
        // By index: things made during the loop have their first tick at once, after the others.
        for (var i = 0; i < order.Count; i++)
        {
            var one = order[i];
            if (one.Gone) continue;
            doing = one;
            if (!one.Started)
            {
                one.Started = true;
                Doing = "Start";
                one.Start();
                Doing = "Tick";
                if (one.Gone) continue;
            }
            if (one.Ticks) one.Tick();
        }
        doing = null;
        Doing = "Game.Tick";
        Game.Tick();
        Sweep();
        Tick++;
        engine.RowsUsed = slots;
    }

    /// <summary>The app left the screen (true) or is back, as on a phone: no tick passes, the game is only told.</summary>
    public void Away(bool away)
    {
        Doing = away ? "Game.Paused" : "Game.Resumed";
        if (away) Game.Paused();
        else Game.Resumed();
        Sweep();
        engine.RowsUsed = slots;
    }

    public void Quit()
    {
        if (QuitAsked) return;
        QuitAsked = true;
        engine.Quit();
    }

    /// <summary>Class and method that ran, and on which thing.</summary>
    public string Where() => making is { } type ? $"the constructor or a field of {type.Name}" : doing is { } one ? $"{one.GetType().Name}.{Doing} on \"{one.Entity.Name}\"" : Doing;

    void Touches()
    {
        for (var i = 0; i < engine.Header->EventsUsed; i++)
        {
            ref var touch = ref engine.Events[i];
            // Either can be gone by now, and another thing be in its slot.
            if (At(touch.ASlot, touch.AGeneration) is not { } a || At(touch.BSlot, touch.BGeneration) is not { } b) continue;
            Tell(touch.Kind, a, b);
            Tell(touch.Kind, b, a);
        }
    }

    void Tell(uint kind, Entity one, Entity other)
    {
        // Both can be gone by what the first of them did.
        for (var i = 0; i < one.Behaviours.Count && one.Alive && other.Alive; i++)
        {
            doing = one.Behaviours[i];
            if (kind == Wire.TouchBegan)
            {
                Doing = "Hit";
                doing.Hit(other);
            }
            else
            {
                Doing = "Left";
                doing.Left(other);
            }
        }
        doing = null;
    }

    void Clocks()
    {
        for (var i = 0; i < clocks.Count; i++)
        {
            var clock = clocks[i];
            if (clock.Owner is { Gone: true })
            {
                clocks.RemoveAt(i--);
                continue;
            }
            if (Tick < clock.Next) continue;
            if (clock.Period > 0) clock.Next += clock.Period;
            else clocks.RemoveAt(i--);
            doing = clock.Owner;
            Doing = "a timer";
            clock.What();
        }
        doing = null;
    }

    /// <summary>Behaviours of things that went leave the lists, and their slots are free again.</summary>
    void Sweep()
    {
        if (!swept) return;
        swept = false;
        order.RemoveAll(one => one.Gone);
        foreach (var one in classes.Values) one.All.RemoveAll(behaviour => behaviour.Gone);
        foreach (var gone in freed)
        {
            foreach (var behaviour in gone.Behaviours) behaviour.Row = null;
            gone.Behaviours.Clear(); // the next thing in this slot gets the list
            gone.Row->Changed = 0;
            free.Push(gone.Slot);
        }
        freed.Clear();
    }

    // ---- things --------------------------------------------------------------------------

    /// <summary>The thing in this slot, when it is still the one of this generation.</summary>
    public Entity? At(uint slot, uint generation) =>
        slot < Things.Count && Things[(int)slot] is var thing && thing.Generation == generation ? thing : null;

    /// <summary>A thing that is gone was used.</summary>
    [DoesNotReturn]
    public static void Gone(Entity entity) =>
        throw new InvalidOperationException($"This thing is gone: \"{entity.Name}\". Ask `Alive` before you use a thing that you kept.");

    /// <summary>A behaviour was used that is on no thing.</summary>
    [DoesNotReturn]
    public static void Dead(Behaviour behaviour) => throw new InvalidOperationException(behaviour.Entity is { } entity
        ? $"This {behaviour.GetType().Name} is gone with its thing \"{entity.Name}\". Ask `Entity.Alive` before you use a behaviour that you kept."
        : $"This {behaviour.GetType().Name} is on no thing yet. Its position and the like are there from `Start` on, not in its constructor or its fields.");

    /// <summary>A speed was written. Without a dynamic body nothing moves by it, which is worth one line.</summary>
    public static Row* Moving(Row* row, Entity entity)
    {
        if ((row->Flags & Wire.Body) == 0) Current.NoBody(entity);
        return row;
    }

    void NoBody(Entity entity)
    {
        if (warned) return;
        warned = true;
        engine.Log(1, $"\"{entity.Name}\" has no dynamic Body, so its Velocity and Spin do nothing (in {Where()}).");
    }

    /// <summary>The game is over: whoever still holds one of its things, in a static field, finds it gone.</summary>
    public void End()
    {
        foreach (var thing in Things) thing.Alive = false;
        foreach (var behaviour in order) behaviour.Row = null;
    }

    int Take()
    {
        if (free.TryPop(out var slot)) return slot;
        return slots++;
    }

    public Entity[] Spawn(string path, bool placed, Vector3 at)
    {
        if (!scenes.TryGetValue(path, out var scene)) scenes.Add(path, scene = Describe(path));
        if (scene.Length == 0) throw new InvalidOperationException($"{path} is empty.");
        // Before the first slot is taken: a scene comes as a whole or not at all.
        if (scene.Length > free.Count + Wire.MaxRows - slots)
            throw new InvalidOperationException($"There can be {Wire.MaxRows} things at once, not more.");
        var made = new Entity[scene.Length];
        Span<int> chosen = scene.Length <= 64 ? stackalloc int[scene.Length] : new int[scene.Length];
        for (var i = 0; i < scene.Length; i++)
        {
            var (slot, blueprint) = (Take(), scene[i]);
            chosen[i] = slot;
            var last = slot < Things.Count ? Things[slot] : null;
            var row = engine.Rows + slot;
            *row = new Row
            {
                Position = placed ? blueprint.Position + at : blueprint.Position,
                Rotation = blueprint.Rotation,
                Scale = blueprint.Scale,
                Flags = (uint)(Wire.Alive | (blueprint.Body ? Wire.Body : 0)),
                Generation = (last?.Generation ?? 0) + 1,
            };
            made[i] = new Entity(slot, row->Generation, row, last?.Behaviours ?? [], blueprint.Name);
            if (last == null) Things.Add(made[i]);
            else Things[slot] = made[i];
        }
        engine.Spawn(path, placed, at, chosen);
        engine.RowsUsed = slots;
        for (var i = 0; i < scene.Length; i++)
            foreach (var (kind, values) in scene[i].Components)
            {
                making = kind.Type;
                var behaviour = (Behaviour)Activator.CreateInstance(kind.Type)!;
                making = null;
                foreach (var (field, value) in values) field.SetValue(behaviour, value);
                Attach(made[i], behaviour, kind);
            }
        return made;
    }

    public void Attach(Entity entity, Behaviour behaviour)
    {
        if (!entity.Alive) Gone(entity);
        if (behaviour.Entity != null) throw new InvalidOperationException($"This {behaviour.GetType().Name} is on a thing already.");
        Attach(entity, behaviour, ClassOf(behaviour.GetType()));
    }

    void Attach(Entity entity, Behaviour behaviour, Class kind)
    {
        behaviour.Entity = entity;
        behaviour.Row = entity.Row;
        behaviour.Ticks = kind.Ticks;
        entity.Behaviours.Add(behaviour);
        kind.All.Add(behaviour);
        order.Add(behaviour);
    }

    public void Despawn(Entity entity)
    {
        // Twice is no mistake: two things can remove each other when they touch.
        if (!entity.Alive) return;
        entity.Alive = false;
        foreach (var behaviour in entity.Behaviours) behaviour.Gone = true;
        network?.Despawned(entity);
        engine.Despawn(entity.Slot, entity.Generation);
        // The row stays readable until the end of the tick; then the slot is free.
        freed.Add(entity);
        swept = true;
    }

    public Entity Find(string name)
    {
        foreach (var thing in Things)
            if (thing.Alive && thing.Name == name) return thing;
        throw new InvalidOperationException($"There is no thing with the name \"{name}\".");
    }

    public Things<T> All<T>() where T : Behaviour => new(ClassOf(typeof(T)).All);

    public Rows<T> RowsOf<T>() where T : Behaviour
    {
        engine.RowsChanged = true;
        return new(ClassOf(typeof(T)).All);
    }

    Class ClassOf(Type type)
    {
        if (classes.TryGetValue(type, out var known)) return known;
        var made = new Class
        {
            Type = type,
            Ticks = type.GetMethod(nameof(Behaviour.Tick), Type.EmptyTypes)!.DeclaringType != typeof(Behaviour),
        };
        foreach (var field in type.GetFields(BindingFlags.Public | BindingFlags.Instance)) made.Fields.Add(field.Name, field);
        classes.Add(type, made);
        return made;
    }

    // ---- scene files ---------------------------------------------------------------------

    Blueprint[] Describe(string path)
    {
        var answer = engine.Describe(path);
        var scene = new Blueprint[answer.Int()];
        for (var i = 0; i < scene.Length; i++)
        {
            scene[i] = new Blueprint
            {
                Name = answer.Text(),
                Body = answer.Int() != 0,
                Position = answer.Vector(),
                Rotation = new Quaternion(answer.Vector(), answer.Float()),
                Scale = answer.Vector(),
                Components = [],
            };
            var components = answer.Int();
            for (var c = 0; c < components; c++) scene[i].Components.Add(Component(answer, path, scene[i].Name));
        }
        return scene;
    }

    (Class, List<(FieldInfo, object)>) Component(Reader answer, string path, string entity)
    {
        var name = answer.Text();
        var type = Array.Find(types, type => type.Name == name && type.IsSubclassOf(typeof(Behaviour)) && !type.IsAbstract)
            ?? throw new InvalidOperationException($"{path}: \"{entity}\" has a {name}, and there is no `class {name} : Behaviour`.");
        var kind = ClassOf(type);
        var values = new List<(FieldInfo, object)>();
        var fields = answer.Int();
        for (var f = 0; f < fields; f++)
        {
            var fieldName = answer.Text();
            if (!kind.Fields.TryGetValue(fieldName, out var field))
                throw new InvalidOperationException($"{path}: \"{entity}\" sets {name}.{fieldName}, and {name} has no such public field.");
            values.Add((field, Value(answer, field.FieldType)
                ?? throw new InvalidOperationException($"{path}: {name}.{fieldName} of \"{entity}\" is not a {field.FieldType.Name}.")));
        }
        return (kind, values);
    }

    static object? Value(Reader answer, Type type)
    {
        switch (answer.Int())
        {
            case Wire.ValueBool:
                var yes = answer.Int() != 0;
                return type == typeof(bool) ? yes : null;
            case Wire.ValueNumber:
                var number = answer.Float();
                return type == typeof(float) ? number : type == typeof(int) && number == (int)number ? (int)number : null;
            case Wire.ValueText:
                var text = answer.Text();
                return type == typeof(string) ? text : null;
            default:
                var list = new float[answer.Int()];
                for (var i = 0; i < list.Length; i++) list[i] = answer.Float();
                if (type == typeof(Vector3) && list.Length == 3) return new Vector3(list[0], list[1], list[2]);
                if (type == typeof(Colour) && list.Length == 4) return new Colour(list[0], list[1], list[2], list[3]);
                return null;
        }
    }

    // ---- the rest ------------------------------------------------------------------------

    public void Timer(Behaviour? owner, float seconds, bool again, System.Action what)
    {
        // A year is enough, and a number that is none would run at once.
        if (!(seconds >= 0 && seconds < 3e7f)) throw new ArgumentException($"A timer cannot wait {seconds} seconds.");
        var ticks = Math.Max(1, (int)MathF.Round(seconds / engine.Header->Step));
        clocks.Add(new Clock { Owner = owner, Next = Tick + ticks, Period = again ? ticks : 0, What = what });
    }

    public int Action(string name, bool make)
    {
        if (actions.TryGetValue(name, out var action)) return action;
        if (!make) throw new InvalidOperationException($"There is no control \"{name}\". Make it in Setup with Input.Stick or Input.Button.");
        if (actions.Count == Wire.MaxActions) throw new InvalidOperationException($"There can be {Wire.MaxActions} controls, not more.");
        actions.Add(name, actions.Count);
        return actions.Count - 1;
    }

    /// <summary>A button on the screen; an empty label takes it away.</summary>
    public void ScreenButton(string name, string label, Corner corner)
    {
        var item = (label, corner);
        // Nothing changes, or there is nothing to take away.
        if (screenButtons.TryGetValue(name, out var before) ? before == item : label.Length == 0) return;
        screenButtons[name] = item;
        engine.ScreenButton(Action(name, true), corner, label);
    }

    public void Text(string name, string text, Corner corner, float size, Colour colour)
    {
        var item = (text, corner, size, colour);
        if (texts.TryGetValue(name, out var before) && before == item) return;
        texts[name] = item;
        engine.Text(name, text, corner, size, colour);
    }
}
