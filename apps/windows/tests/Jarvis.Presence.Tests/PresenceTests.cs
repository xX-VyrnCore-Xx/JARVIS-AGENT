using Jarvis.Domain;
using Jarvis.Presence;

namespace Jarvis.Presence.Tests;

public class PresenceTests
{
    [Fact]
    public void Every_state_has_a_distinct_style_and_offline_is_the_dimmest()
    {
        var styles = Enum.GetValues<CoreVisualState>().Select(VisualStyle.Of).ToList();
        Assert.Equal(styles.Count, styles.Distinct().Count());
        Assert.Equal(VisualStyle.Of(CoreVisualState.Offline).Brightness, styles.Min(s => s.Brightness));
        Assert.Equal(1, VisualStyle.Of(CoreVisualState.AwaitingApproval).Amber);
        Assert.Equal(1, VisualStyle.Of(CoreVisualState.SecurityAlert).Alert);
    }

    [Fact]
    public void Approaching_converges_without_overshoot_and_is_frame_rate_independent()
    {
        var from = VisualStyle.Of(CoreVisualState.Offline);
        var to = VisualStyle.Of(CoreVisualState.Thinking);
        var a = from;
        for (var i = 0; i < 60; i++)
        {
            a = a.Approaching(to, 1.0 / 60);
            Assert.InRange(a.Brightness, from.Brightness, to.Brightness);
        }

        var b = from;
        for (var i = 0; i < 120; i++)
        {
            b = b.Approaching(to, 1.0 / 120);
        }

        Assert.Equal(a.Rotation, b.Rotation, 6);
        Assert.InRange(to.Brightness - a.Brightness, 0, 0.2);
    }

    [Fact]
    public void Particle_budget_respects_floor_state_surface_and_power()
    {
        Assert.Equal(12_000, ParticleBudget.Count(12_000, 1, 4_000_000, false, false, false));
        Assert.Equal(64, ParticleBudget.Count(12_000, 0, 1, true, true, true));
        Assert.True(ParticleBudget.Count(12_000, 1, 4_000_000, true, false, false) < ParticleBudget.Count(12_000, 1, 4_000_000, false, false, false));
        Assert.True(ParticleBudget.Count(12_000, 1, 100_000, false, false, false) < 12_000);
    }

    [Fact]
    public void The_pacer_drops_quickly_recovers_slowly_and_never_exceeds_the_ceiling()
    {
        var p = new FramePacer();
        for (var i = 0; i < 8; i++)
        {
            p.Record(40, QualityTier.Full);
        }

        Assert.Equal(QualityTier.Standard, p.Tier);
        for (var i = 0; i < 239; i++)
        {
            p.Record(5, QualityTier.Full);
        }

        Assert.Equal(QualityTier.Standard, p.Tier);
        p.Record(5, QualityTier.Full);
        Assert.Equal(QualityTier.Full, p.Tier);
        p.Record(5, QualityTier.Reduced);
        Assert.Equal(QualityTier.Reduced, p.Tier);
        Assert.Equal(QualityTier.Minimal, FramePacer.Ceiling(false, false, false, gpuAvailable: false));
        Assert.Equal(QualityTier.Reduced, FramePacer.Ceiling(true, false, false, true));
    }

    [Fact]
    public void Particle_seeds_are_deterministic_and_inside_the_designed_ranges()
    {
        var a = ParticleSeeds.Generate();
        var b = ParticleSeeds.Generate();
        Assert.Equal(a, b);
        Assert.Equal(ParticleSeeds.Capacity * 4, a.Length);
        for (var i = 0; i < ParticleSeeds.Capacity; i++)
        {
            Assert.InRange(a[i * 4], 0.62f, 1.65f);
            Assert.InRange(a[(i * 4) + 1], 0f, 1f);
            Assert.InRange(a[(i * 4) + 2], 0f, 6.2831855f);
        }
    }

    [Fact]
    public void A_state_change_restarts_the_wave_and_reduced_motion_disables_it_in_the_uniforms()
    {
        var an = new PresenceAnimator();
        an.Step(1);
        an.SetState(CoreVisualState.Thinking);
        Assert.Equal(0, an.Uniforms(100, 100, 1)[15]);
        an.Step(0.5); // a long frame is clamped to 0.1 s so the animation never jumps
        Assert.Equal(0.1f, an.Uniforms(100, 100, 1)[15], 3);
        an.SetState(CoreVisualState.Thinking);
        Assert.Equal(0.1f, an.Uniforms(100, 100, 1)[15], 3);
        an.ReduceMotion = true;
        Assert.Equal(10f, an.Uniforms(100, 100, 1)[15]);
    }

    [Fact]
    public void Audio_level_only_shows_while_set_and_is_clamped_and_smoothed()
    {
        var an = new PresenceAnimator();
        an.SetAudioLevel(5);
        an.Step(0.05);
        var u = an.Uniforms(10, 10, 1);
        Assert.InRange(u[12], 0.01f, 1f);
        an.SetAudioLevel(0);
        for (var i = 0; i < 120; i++)
        {
            an.Step(1.0 / 60);
        }

        Assert.True(an.Uniforms(10, 10, 1)[12] < 0.01f);
    }

    [Fact]
    public void Snap_applies_the_state_at_once_for_offscreen_renders()
    {
        var an = new PresenceAnimator();
        an.Snap(CoreVisualState.Speaking, 0.6, 2);
        Assert.Equal(VisualStyle.Of(CoreVisualState.Speaking), an.Current);
        Assert.Equal(0.6f, an.Uniforms(10, 10, 1)[12], 3);
        Assert.Equal(2f, an.Uniforms(10, 10, 1)[15], 3);
        Assert.True(an.ParticleCount(1_000_000, QualityTier.Minimal) < an.ParticleCount(1_000_000, QualityTier.Full));
    }
}
