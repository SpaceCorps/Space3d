// A single section is a horizontal grid. Reuse it for each layer.
public sealed class Drop : Game
{
    public override void Start()
    {
        Light.Ambient(new Colour(0.8f, 0.87f, 1f), 0.45f);
        int layers = Find("floor").Get<StackSize>()!.Layers;
        for (int i = 0; i < layers; ++i)
            Spawn("assets/layer.ron", new Vector3(0, 4.5f + i * 1.05f, 0));
    }
}

public sealed class StackSize : Behaviour
{
    public int Layers;
}
