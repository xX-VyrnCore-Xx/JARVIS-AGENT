using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

public class DomainTests
{
    private static readonly DateTimeOffset T0 = new(2026, 1, 1, 0, 0, 0, TimeSpan.Zero);

    [Fact]
    public void Link_is_online_only_after_confirmation_and_goes_stale_then_offline()
    {
        var c = new ConnectionModel();
        Assert.Equal(LinkKind.Connecting, c.State);
        Assert.False(c.AllowsCommands);
        c.Confirmed(T0);
        Assert.True(c.AllowsCommands);
        c.Tick(T0.AddSeconds(9));
        Assert.Equal(LinkKind.Online, c.State);
        c.Tick(T0.AddSeconds(10));
        Assert.Equal(LinkKind.Stale, c.State);
        Assert.False(c.AllowsCommands);
        c.Tick(T0.AddSeconds(30));
        Assert.Equal(LinkKind.Offline, c.State);
        c.Confirmed(T0.AddSeconds(31));
        Assert.Equal(LinkKind.Online, c.State);
    }

    [Fact]
    public void Link_rejects_inconsistent_thresholds()
    {
        Assert.Throws<ArgumentException>(() => new ConnectionModel(TimeSpan.FromSeconds(30), TimeSpan.FromSeconds(10)));
    }

    [Fact]
    public void An_unreachable_core_is_offline_whatever_else_is_claimed()
    {
        var i = new PresenceInputs { Link = LinkKind.Offline, SpeechPlaying = true, SecurityAlert = true };
        Assert.Equal(CoreVisualState.Offline, Presence.Derive(i));
        Assert.Equal(CoreVisualState.Offline, Presence.Derive(new PresenceInputs()));
    }

    [Theory]
    [InlineData(true, false, false, false, false, CoreVisualState.SecurityAlert)]
    [InlineData(false, true, false, false, false, CoreVisualState.AwaitingApproval)]
    [InlineData(false, false, true, false, false, CoreVisualState.Speaking)]
    [InlineData(false, false, false, true, false, CoreVisualState.Listening)]
    [InlineData(false, false, false, false, true, CoreVisualState.Thinking)]
    [InlineData(false, false, false, false, false, CoreVisualState.Standby)]
    public void Presence_follows_the_signal_priority(bool alert, bool approval, bool speaking, bool mic, bool model, CoreVisualState expected)
    {
        var i = new PresenceInputs
        {
            Link = LinkKind.Online,
            Phase = CorePhase.Ready,
            SecurityAlert = alert,
            AwaitingApproval = approval,
            SpeechPlaying = speaking,
            MicCapturing = mic,
            ModelRequestInFlight = model,
        };
        Assert.Equal(expected, Presence.Derive(i));
    }

    [Fact]
    public void Failures_outrank_activity_and_degradation_is_shown_when_idle()
    {
        var busy = new PresenceInputs { Link = LinkKind.Online, WorkloadActive = true, AnyDependencyFailed = true };
        Assert.Equal(CoreVisualState.Error, Presence.Derive(busy));
        var safe = new PresenceInputs { Link = LinkKind.Online, Phase = CorePhase.SafeMode };
        Assert.Equal(CoreVisualState.Degraded, Presence.Derive(safe));
    }

    [Fact]
    public void Replica_merge_is_idempotent_ordered_and_detects_gaps()
    {
        var r = new ConversationReplica();
        Turn T(ulong s) => new($"t{s}", s, "user", "x", "done");
        r.Merge([T(3), T(1)]);
        Assert.True(r.HasGap);
        r.Merge([T(2), T(2), T(1)]);
        Assert.False(r.HasGap);
        Assert.Equal([1UL, 2UL, 3UL], r.Turns.Select(t => t.Seq));
        Assert.Equal(3UL, r.Cursor);
    }

    [Fact]
    public void Outbox_keeps_a_stable_id_until_acknowledged()
    {
        var r = new ConversationReplica();
        var m = r.Enqueue("ciao", () => "id-1");
        Assert.Equal("id-1", m.ClientTurnId);
        Assert.Single(r.Outbox);
        r.Acknowledged("id-1");
        Assert.Empty(r.Outbox);
    }

    [Fact]
    public void Endpointer_finishes_after_trailing_silence_and_gives_up_without_speech()
    {
        var e = new Endpointer();
        EndpointDecision d = default;
        for (var i = 0; i < 4; i++)
        {
            d = e.Feed(0.001, 0.1);
        }

        for (var i = 0; i < 10; i++)
        {
            d = e.Feed(0.2, 0.1);
        }

        Assert.Equal(EndpointDecision.Listening, d);
        for (var i = 0; i < 12; i++)
        {
            d = e.Feed(0.001, 0.1);
        }

        Assert.Equal(EndpointDecision.Finished, d);

        var quiet = new Endpointer();
        for (var i = 0; i < 90; i++)
        {
            d = quiet.Feed(0.001, 0.1);
        }

        Assert.Equal(EndpointDecision.GaveUp, d);
    }

    [Fact]
    public void A_noisy_room_does_not_count_as_speech()
    {
        var e = new Endpointer();
        EndpointDecision d = default;
        for (var i = 0; i < 100; i++)
        {
            d = e.Feed(0.05, 0.1);
        }

        Assert.False(e.HeardSpeech);
        Assert.NotEqual(EndpointDecision.Finished, d);
    }

    [Theory]
    [InlineData("[BLANK_AUDIO]")]
    [InlineData("  (music) [noise] ")]
    [InlineData("...")]
    public void Transcript_drops_non_speech(string raw) => Assert.Null(Transcript.Clean(raw));

    [Fact]
    public void Transcript_keeps_what_was_said()
    {
        Assert.Equal("che ore sono", Transcript.Clean(" [BLANK_AUDIO] che   ore (pausa) sono "));
    }

    [Fact]
    public void Barge_in_drops_stale_speech_and_reports_what_was_heard()
    {
        var g = new PlaybackGate();
        Assert.True(g.Enqueue(new(0, 100, 0.5)));
        Assert.True(g.Enqueue(new(0, 100, 0.5)));
        Assert.NotNull(g.PlayNext());
        Assert.True(g.Speaking);
        Assert.Equal(100, g.BargeIn());
        Assert.False(g.Speaking);
        Assert.False(g.Enqueue(new(0, 100, 0.5)));
        Assert.Equal(1, g.Refused);
        Assert.Equal(0, g.Queued);
        Assert.True(g.Enqueue(new(1, 50, 0.2)));
    }

    [Fact]
    public void Muted_playback_shows_no_speaking_and_consumes_nothing()
    {
        var g = new PlaybackGate();
        g.Enqueue(new(0, 10, 0.9));
        g.SetMuted(true);
        Assert.Null(g.PlayNext());
        Assert.False(g.Speaking);
        Assert.Equal(0, g.Amplitude);
        Assert.Equal(1, g.Queued);
    }

    [Fact]
    public void Unimplemented_sections_say_so_instead_of_showing_data()
    {
        Assert.True(Capabilities.Of(Section.Overview).Available);
        var a = Capabilities.Of(Section.Goals);
        Assert.False(a.Available);
        Assert.False(string.IsNullOrWhiteSpace(a.Reason));
    }
}
