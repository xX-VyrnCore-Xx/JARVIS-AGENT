using Jarvis.Domain;

namespace Jarvis.Presence;

/// <summary>Deterministic generator so the particle field is identical on every launch (reproducible visuals); same algorithm as the macOS client.</summary>
public sealed class SplitMix64(ulong seed)
{
    private ulong _state = seed;

    public ulong Next()
    {
        unchecked
        {
            _state += 0x9E3779B97F4A7C15UL;
            var z = _state;
            z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9UL;
            z = (z ^ (z >> 27)) * 0x94D049BB133111EBUL;
            return z ^ (z >> 31);
        }
    }

    public double Unit() => (Next() >> 11) / (double)(1UL << 53);
}

public static class ParticleSeeds
{
    public const int Capacity = 12_000;

    /// <summary>x radius, y inclination, z phase, w speed (4 floats per particle); positions are computed on the GPU from these and the clock.</summary>
    public static float[] Generate()
    {
        var rng = new SplitMix64(0x4A4152564953);
        var seeds = new float[Capacity * 4];
        for (var i = 0; i < Capacity; i++)
        {
            var u = rng.Unit();
            var radius = u < 0.7 ? 0.62 + (0.55 * rng.Unit()) : 1.1 + (0.55 * rng.Unit());
            var speed = (0.08 + (0.5 * rng.Unit() / Math.Max(0.6, radius))) * (rng.Unit() < 0.5 ? -1 : 1);
            seeds[i * 4] = (float)radius;
            seeds[(i * 4) + 1] = (float)rng.Unit();
            seeds[(i * 4) + 2] = (float)(rng.Unit() * 6.2831853);
            seeds[(i * 4) + 3] = (float)speed;
        }

        return seeds;
    }
}

/// <summary>Time-dependent look of the core. The state comes from <see cref="Presence"/> (real signals) and the audio level from real playback; nothing here is scripted.</summary>
public sealed class PresenceAnimator
{
    private VisualStyle _target = VisualStyle.Of(CoreVisualState.Offline);
    private double _level;
    private double _smoothedLevel;
    private double _pulsePhase;
    private double _clock;
    private double _stateAge = 10;
    private float _ax = 0.4f;
    private float _ay = 0.2f;
    private float _az;

    public VisualStyle Current { get; private set; } = VisualStyle.Of(CoreVisualState.Offline);

    public CoreVisualState Shown { get; private set; } = CoreVisualState.Offline;

    public bool ReduceMotion { get; set; }

    public double StateAge => _stateAge;

    public void SetState(CoreVisualState s)
    {
        if (s != Shown)
        {
            Shown = s;
            _stateAge = 0;
        }

        _target = VisualStyle.Of(s);
    }

    /// <summary>Playback level 0..1 measured from what is really being played; 0 when nothing plays.</summary>
    public void SetAudioLevel(double v) => _level = Math.Clamp(v, 0, 1);

    public void Step(double dt)
    {
        dt = Math.Clamp(dt, 0, 0.1);
        Current = Current.Approaching(_target, dt);
        _smoothedLevel += (_level - _smoothedLevel) * Math.Min(1, dt * 12);
        var motion = ReduceMotion ? 0.3 : 1.0;
        _clock += dt * motion;
        _stateAge = Math.Min(10, _stateAge + dt);
        _pulsePhase += dt * Current.PulseRate * 2 * Math.PI * motion;
        var spin = (float)(dt * Current.Rotation * motion);
        _ax += 0.21f * spin;
        _ay += 0.33f * spin;
        _az += 0.12f * spin;
    }

    /// <summary>Applies a state at once and simulates <paramref name="seconds"/> of animation, for offscreen renders and tests.</summary>
    public void Snap(CoreVisualState state, double audio, double seconds)
    {
        _target = VisualStyle.Of(state);
        Current = _target;
        Shown = state;
        _stateAge = Math.Clamp(seconds, 0, 10);
        _level = audio;
        _smoothedLevel = audio;
        for (var t = 0.0; t < seconds; t += 1.0 / 60)
        {
            var dt = 1.0 / 60;
            _clock += dt;
            _pulsePhase += dt * Current.PulseRate * 2 * Math.PI;
            var spin = (float)(dt * Current.Rotation);
            _ax += 0.21f * spin;
            _ay += 0.33f * spin;
            _az += 0.12f * spin;
        }
    }

    /// <summary>The 16 floats the shader reads (same layout as the Metal <c>Uniforms</c>): a = time,width,height,brightness; b = rot xyz,pulse; c = flow,warm,alert,amber; d = level,scale,ringBoost,stateAge.</summary>
    public float[] Uniforms(float width, float height, float scale)
    {
        var pulse = (float)(Current.Pulse * (0.5 + (0.5 * Math.Sin(_pulsePhase))));
        return
        [
            (float)_clock, width, height, (float)Current.Brightness,
            _ax, _ay, _az, pulse,
            (float)Current.Flow, (float)Current.Warm, (float)Current.Alert, (float)Current.Amber,
            (float)_smoothedLevel, scale, ReduceMotion ? 0.8f : 1.0f, (float)(ReduceMotion ? 10 : _stateAge),
        ];
    }

    public int ParticleCount(double pixels, QualityTier tier, bool lowPower = false, bool thermal = false) =>
        Math.Min(
            ParticleSeeds.Capacity,
            (int)(ParticleBudget.Count(ParticleSeeds.Capacity, Current.Particles, pixels, lowPower, thermal, ReduceMotion) * ParticleBudget.TierShare(tier)));
}
