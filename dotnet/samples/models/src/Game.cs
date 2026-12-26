/// <summary>Models and a picture from files. One ship stands where the scene file puts it, the other has a body and falls.</summary>
public sealed class Models : Game
{
    public override void Setup() => Light.Ambient(new Colour(0.65f, 0.75f, 1f), 0.4f);
}

public sealed class Lands : Behaviour
{
    public int Hits;
    public override void Hit(Entity other) => Hits++;
}
