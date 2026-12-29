using System;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

// Both runs start here. One passes a C# routine to the native renderer.
internal static unsafe class WavePair
{
    [DllImport("paired_wave", CallingConvention = CallingConvention.Cdecl)]
    static extern void render_wave(delegate* unmanaged[Cdecl]<float*, float*, float*, int, float, void> update,
                                   int useManaged);

    [UnmanagedCallersOnly(CallConvs = new[] { typeof(CallConvCdecl) })]
    static void Update(float* x, float* height, float* green, int count, float t)
    {
        for (int i = 0; i < count; ++i)
        {
            float wave = MathF.Sin(x[i] * 0.15f - t * 9.0f);
            height[i] = wave * 5.0f;
            green[i] = 0.52f + wave * 0.3f;
        }
    }

    static void Main(string[] args)
    {
        if (args.Length != 1 || (args[0] != "csharp" && args[0] != "rust"))
            throw new ArgumentException("Expected csharp or rust");
        render_wave(&Update, args[0] == "csharp" ? 1 : 0);
    }
}
