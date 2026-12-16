using Jarvis.Domain;

namespace Jarvis.Presence;

/// <summary>Rendering intent for a state (same table as the macOS client's <c>VisualStyle</c>). The renderer blends two styles, so transitions never jump.</summary>
public readonly record struct VisualStyle(
    double Rotation, double Pulse, double PulseRate, double Flow, double Brightness, double Particles, double Warm, double Alert, double Amber)
{
    public static VisualStyle Of(CoreVisualState s) => s switch
    {
        CoreVisualState.Standby => new(0.35, 0.10, 0.25, 0.35, 0.85, 0.45, 0.5, 0, 0),
        CoreVisualState.Listening => new(0.5, 0.2, 0.6, 0.55, 1.0, 0.6, 0.45, 0, 0),
        CoreVisualState.Thinking => new(1.6, 0.25, 1.2, 1.5, 1.05, 1.0, 0.55, 0, 0),
        CoreVisualState.Speaking => new(0.6, 0.45, 1.8, 0.7, 1.05, 0.7, 0.4, 0, 0),
        CoreVisualState.Executing => new(1.0, 0.15, 0.8, 1.8, 1.0, 0.9, 0.6, 0, 0),
        CoreVisualState.AwaitingApproval => new(0.25, 0.5, 0.9, 0.25, 0.95, 0.4, 0.2, 0, 1),
        CoreVisualState.Degraded => new(0.3, 0.2, 0.5, 0.3, 0.8, 0.35, 0.75, 0.35, 0.3),
        CoreVisualState.Suspended => new(0.1, 0.05, 0.15, 0.08, 0.4, 0.15, 0.5, 0, 0),
        CoreVisualState.SecurityAlert => new(0.3, 0.55, 3.0, 0.3, 1.0, 0.35, 1, 1, 0),
        CoreVisualState.Error => new(0.2, 0.35, 2.4, 0.2, 0.9, 0.3, 1, 1, 0),
        _ => new(0.08, 0.04, 0.1, 0.05, 0.28, 0.12, 0.5, 0, 0),
    };

    /// <summary>Exponential approach: frame-rate independent smoothing (<paramref name="halfLife"/> in seconds).</summary>
    public VisualStyle Approaching(VisualStyle target, double dt, double halfLife = 0.35)
    {
        var k = 1 - Math.Pow(0.5, dt / halfLife);
        static double M(double a, double b, double k) => a + ((b - a) * k);
        return new(M(Rotation, target.Rotation, k), M(Pulse, target.Pulse, k), M(PulseRate, target.PulseRate, k), M(Flow, target.Flow, k),
            M(Brightness, target.Brightness, k), M(Particles, target.Particles, k), M(Warm, target.Warm, k), M(Alert, target.Alert, k), M(Amber, target.Amber, k));
    }
}

public enum QualityTier { Minimal = 0, Reduced = 1, Standard = 2, Full = 3 }

/// <summary>Number of particles to draw: scales with the state, the render surface and power conditions.</summary>
public static class ParticleBudget
{
    public static int Count(int baseCount, double share, double pixels, bool lowPower, bool thermalPressure, bool reduceMotion)
    {
        var f = Math.Clamp(share, 0.05, 1);
        f *= Math.Min(1, Math.Max(0.35, pixels / 2_000_000));
        if (lowPower)
        {
            f *= 0.5;
        }

        if (thermalPressure)
        {
            f *= 0.5;
        }

        if (reduceMotion)
        {
            f *= 0.4;
        }

        return Math.Max(64, (int)(baseCount * f));
    }

    /// <summary>The tier also caps the budget, so a slow or software adapter draws far fewer particles.</summary>
    public static double TierShare(QualityTier t) => t switch { QualityTier.Full => 1.0, QualityTier.Standard => 0.7, QualityTier.Reduced => 0.35, _ => 0.1 };
}

/// <summary>Adaptive frame pacing from measured frame times: the tier drops fast when frames miss the budget and recovers slowly, never above what the environment allows.</summary>
public sealed class FramePacer(double targetFps = 60)
{
    private int _good;
    private int _bad;

    public QualityTier Tier { get; private set; } = QualityTier.Full;

    public double BudgetMs { get; } = 1000 / targetFps;

    public int Frames { get; private set; }

    public static QualityTier Ceiling(bool reduceMotion, bool lowPower, bool thermalPressure, bool gpuAvailable) =>
        !gpuAvailable ? QualityTier.Minimal
        : reduceMotion ? QualityTier.Reduced
        : thermalPressure || lowPower ? QualityTier.Standard
        : QualityTier.Full;

    public void Record(double frameMs, QualityTier ceiling)
    {
        Frames++;
        if (frameMs > BudgetMs * 1.25)
        {
            _bad++;
            _good = 0;
        }
        else if (frameMs < BudgetMs * 0.8)
        {
            _good++;
            _bad = 0;
        }
        else
        {
            _bad = 0;
        }

        if (_bad >= 8 && Tier > QualityTier.Minimal)
        {
            Tier--;
            _bad = 0;
        }

        if (_good >= 240 && Tier < QualityTier.Full)
        {
            Tier++;
            _good = 0;
        }

        if (Tier > ceiling)
        {
            Tier = ceiling;
        }
    }
}
