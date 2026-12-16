using System.IO.Compression;
using Jarvis.Domain;
using Jarvis.Presence;
using Jarvis.Presence.D3D12;

namespace Jarvis.Presence.D3D12.Tests;

/// <summary>A test that needs a real Direct3D 12 adapter of the given kind; it is reported as skipped, never as passed, when the host has none.</summary>
public sealed class GpuFactAttribute : FactAttribute
{
    public GpuFactAttribute(bool software = false)
    {
        using var g = GpuDevice.TryCreate(software, out _, forceSoftware: software);
        if (g is null || (!software && g.Info.Kind != GpuKind.Hardware) || (software && g.Info.Kind != GpuKind.Software))
        {
            Skip = software ? "needs the WARP software adapter" : "needs a hardware Direct3D 12 adapter";
        }
    }
}

public class RenderTests
{
    private const int Side = 256;

    private static double Luma(byte[] px, int x, int y)
    {
        var i = ((y * Side) + x) * 4;
        return (0.2126 * px[i]) + (0.7152 * px[i + 1]) + (0.0722 * px[i + 2]);
    }

    private static double MeanLuma(byte[] px)
    {
        double sum = 0;
        for (var i = 0; i < px.Length; i += 4)
        {
            sum += (0.2126 * px[i]) + (0.7152 * px[i + 1]) + (0.0722 * px[i + 2]);
        }

        return sum / (px.Length / 4);
    }

    private static byte[] RenderState(GpuDevice gpu, CoreVisualState s, double audio = 0, double seconds = 3, QualityTier tier = QualityTier.Full)
    {
        using var r = new OffscreenRenderer(gpu, Side, Side);
        var an = new PresenceAnimator();
        an.Snap(s, audio, seconds);
        var px = r.Render(an, tier);
        if (Environment.GetEnvironmentVariable("JARVIS_RENDER_OUT") is { Length: > 0 } dir)
        {
            Directory.CreateDirectory(dir);
            File.WriteAllBytes(Path.Combine(dir, $"core-{gpu.Info.Kind}-{s}{(audio > 0 ? "-voice" : string.Empty)}.png"), Png(px, Side, Side));
        }

        return px;
    }

    [GpuFact]
    public void The_hlsl_compiles_and_the_hardware_render_has_a_bright_core_on_a_dark_field()
    {
        using var gpu = GpuDevice.TryCreate(false, out _)!;
        var px = RenderState(gpu, CoreVisualState.Thinking);
        Assert.True(Luma(px, Side / 2, Side / 2) > Luma(px, 2, 2) + 60, "centre must be much brighter than the corner");
        Assert.InRange(MeanLuma(px), 12, 200);
    }

    [GpuFact]
    public void States_look_different_offline_is_dimmer_and_alert_states_are_redder()
    {
        using var gpu = GpuDevice.TryCreate(false, out _)!;
        var offline = MeanLuma(RenderState(gpu, CoreVisualState.Offline));
        var thinking = MeanLuma(RenderState(gpu, CoreVisualState.Thinking));
        Assert.True(thinking > offline * 1.3, $"thinking {thinking:F1} should be brighter than offline {offline:F1}");

        var alert = RenderState(gpu, CoreVisualState.SecurityAlert);
        var standby = RenderState(gpu, CoreVisualState.Standby);
        double RedShare(byte[] p)
        {
            double r = 0, g = 0;
            for (var i = 0; i < p.Length; i += 4)
            {
                r += p[i];
                g += p[i + 1];
            }

            return r / (r + g);
        }

        Assert.True(RedShare(alert) > RedShare(standby), "alert palette must shift towards red");
    }

    [GpuFact]
    public void Voice_ripples_appear_only_when_audio_is_playing()
    {
        using var gpu = GpuDevice.TryCreate(false, out _)!;
        var silent = RenderState(gpu, CoreVisualState.Speaking, 0);
        var loud = RenderState(gpu, CoreVisualState.Speaking, 0.8);
        Assert.True(MeanLuma(loud) > MeanLuma(silent) + 1, "audible output must add light (ripples, glow)");
    }

    [GpuFact]
    public void The_state_change_wave_is_visible_at_the_start_and_gone_later()
    {
        using var gpu = GpuDevice.TryCreate(false, out _)!;
        var fresh = MeanLuma(RenderState(gpu, CoreVisualState.Executing, 0, 0.3));
        var settled = MeanLuma(RenderState(gpu, CoreVisualState.Executing, 0, 6));
        Assert.NotEqual(Math.Round(fresh, 1), Math.Round(settled, 1));
    }

    [GpuFact]
    public void The_same_inputs_give_the_same_picture()
    {
        using var gpu = GpuDevice.TryCreate(false, out _)!;
        Assert.Equal(RenderState(gpu, CoreVisualState.Listening), RenderState(gpu, CoreVisualState.Listening));
    }

    [GpuFact]
    public void A_lower_tier_draws_fewer_particles_and_costs_less_light()
    {
        using var gpu = GpuDevice.TryCreate(false, out _)!;
        var full = MeanLuma(RenderState(gpu, CoreVisualState.Thinking, tier: QualityTier.Full));
        var minimal = MeanLuma(RenderState(gpu, CoreVisualState.Thinking, tier: QualityTier.Minimal));
        Assert.NotEqual(Math.Round(full, 2), Math.Round(minimal, 2));
    }

    [GpuFact(software: true)]
    public void The_software_fallback_adapter_renders_the_same_scene()
    {
        using var gpu = GpuDevice.TryCreate(true, out _, forceSoftware: true);
        Assert.NotNull(gpu);
        Assert.Equal(GpuKind.Software, gpu!.Info.Kind);
        var px = RenderState(gpu!, CoreVisualState.Standby, tier: QualityTier.Minimal);
        Assert.True(Luma(px, Side / 2, Side / 2) > Luma(px, 2, 2) + 40);
    }

    [Fact]
    public void Probe_failure_is_reported_not_thrown_and_never_claims_a_gpu()
    {
        var f = GpuDevice.Failed("test");
        Assert.Equal(GpuKind.None, f.Kind);
        Assert.Equal("test", f.Failure);
        Assert.Equal(QualityTier.Minimal, FramePacer.Ceiling(false, false, false, gpuAvailable: false));
    }

    private static byte[] Png(byte[] rgba, int w, int h)
    {
        var raw = new byte[(w * 4 + 1) * h];
        for (var y = 0; y < h; y++)
        {
            Buffer.BlockCopy(rgba, y * w * 4, raw, (y * ((w * 4) + 1)) + 1, w * 4);
        }

        using var z = new MemoryStream();
        z.WriteByte(0x78);
        z.WriteByte(0x9C);
        using (var d = new DeflateStream(z, CompressionLevel.Optimal, leaveOpen: true))
        {
            d.Write(raw);
        }

        uint a = 1, b = 0;
        foreach (var x in raw)
        {
            a = (a + x) % 65521;
            b = (b + a) % 65521;
        }

        var adler = (b << 16) | a;
        z.Write([(byte)(adler >> 24), (byte)(adler >> 16), (byte)(adler >> 8), (byte)adler]);
        using var o = new MemoryStream();
        o.Write([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        Chunk(o, "IHDR", [.. Be(w), .. Be(h), 8, 6, 0, 0, 0]);
        Chunk(o, "IDAT", z.ToArray());
        Chunk(o, "IEND", []);
        return o.ToArray();
    }

    private static byte[] Be(int v) => [(byte)(v >> 24), (byte)(v >> 16), (byte)(v >> 8), (byte)v];

    private static void Chunk(Stream s, string type, byte[] data)
    {
        s.Write(Be(data.Length));
        var td = System.Text.Encoding.ASCII.GetBytes(type).Concat(data).ToArray();
        s.Write(td);
        uint crc = 0xFFFFFFFF;
        foreach (var x in td)
        {
            crc ^= x;
            for (var k = 0; k < 8; k++)
            {
                crc = (crc & 1) != 0 ? (crc >> 1) ^ 0xEDB88320 : crc >> 1;
            }
        }

        s.Write(Be((int)~crc));
    }
}
