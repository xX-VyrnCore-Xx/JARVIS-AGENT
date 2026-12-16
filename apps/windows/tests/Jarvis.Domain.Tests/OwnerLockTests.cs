using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

/// <summary>TEST DOUBLE ONLY: a verifier whose answers the test scripts.</summary>
internal sealed class ScriptedVerifier(VerifyOutcome availability, VerifyOutcome verify) : IOwnerVerifier
{
    public int Prompts;
    public string? LastMessage;
    public VerifyOutcome Verify { get; set; } = verify;

    public Task<VerifyResult> CheckAvailabilityAsync() => Task.FromResult(new VerifyResult(availability, availability == VerifyOutcome.Verified ? null : "Hello non configurato"));

    public Task<VerifyResult> VerifyAsync(string message, CancellationToken ct)
    {
        Prompts++;
        LastMessage = message;
        return Task.FromResult(new VerifyResult(Verify));
    }
}

public class OwnerLockTests
{
    private static DateTimeOffset _now = new(2026, 12, 16, 9, 0, 0, TimeSpan.Zero);

    private static OwnerLock Make(ScriptedVerifier v) => new(v, () => _now, TimeSpan.FromMinutes(5));

    [Fact]
    public async Task The_lock_cannot_be_switched_on_without_Hello_and_says_why()
    {
        var l = Make(new ScriptedVerifier(VerifyOutcome.Unavailable, VerifyOutcome.Verified));
        Assert.False(await l.EnableAsync());
        Assert.False(l.Enabled);
        Assert.Contains("Hello non configurato", l.Notice, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Switching_on_and_off_each_needs_a_verification_and_a_refused_one_changes_nothing()
    {
        var v = new ScriptedVerifier(VerifyOutcome.Verified, VerifyOutcome.Denied);
        var l = Make(v);
        Assert.False(await l.EnableAsync());
        Assert.False(l.Enabled);
        v.Verify = VerifyOutcome.Verified;
        Assert.True(await l.EnableAsync());
        Assert.True(l.Enabled);
        v.Verify = VerifyOutcome.Cancelled;
        Assert.False(await l.DisableAsync());
        Assert.True(l.Enabled);
        v.Verify = VerifyOutcome.Verified;
        Assert.True(await l.DisableAsync());
        Assert.False(l.Enabled);
        Assert.Equal(4, v.Prompts);
    }

    [Fact]
    public async Task Idle_time_locks_and_only_a_verification_unlocks()
    {
        _now = new(2026, 12, 16, 9, 0, 0, TimeSpan.Zero);
        var v = new ScriptedVerifier(VerifyOutcome.Verified, VerifyOutcome.Verified);
        var l = Make(v);
        await l.EnableAsync();
        _now = _now.AddMinutes(4);
        l.Tick();
        Assert.False(l.IsLocked);
        l.Touch();
        _now = _now.AddMinutes(4);
        l.Tick();
        Assert.False(l.IsLocked);
        _now = _now.AddMinutes(2);
        l.Tick();
        Assert.True(l.IsLocked);
        l.Touch(); // input while locked does not extend anything
        v.Verify = VerifyOutcome.Cancelled;
        Assert.False(await l.UnlockAsync());
        Assert.True(l.IsLocked);
        Assert.Equal("Sblocco annullato.", l.Notice);
        v.Verify = VerifyOutcome.Verified;
        Assert.True(await l.UnlockAsync());
        Assert.False(l.IsLocked);
    }

    [Fact]
    public async Task A_saved_choice_starts_locked_but_stays_off_when_Hello_has_gone_away()
    {
        var on = Make(new ScriptedVerifier(VerifyOutcome.Verified, VerifyOutcome.Verified));
        await on.RestoreAsync(true);
        Assert.True(on.Enabled);
        Assert.True(on.IsLocked);

        var gone = Make(new ScriptedVerifier(VerifyOutcome.Unavailable, VerifyOutcome.Verified));
        await gone.RestoreAsync(true);
        Assert.False(gone.Enabled);
        Assert.False(gone.IsLocked);
        Assert.StartsWith("Blocco dell'app spento", gone.Notice, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData(WorkerRole.Service, 0u, SessionConnectState.Active, true, false)]
    [InlineData(WorkerRole.InteractiveAgent, 0u, SessionConnectState.Active, true, false)]
    [InlineData(WorkerRole.Service, 2u, SessionConnectState.Active, true, false)]
    [InlineData(WorkerRole.InteractiveAgent, 2u, SessionConnectState.Disconnected, true, false)]
    [InlineData(WorkerRole.InteractiveAgent, 2u, SessionConnectState.Active, false, false)]
    [InlineData(WorkerRole.InteractiveAgent, 2u, SessionConnectState.Other, true, false)]
    [InlineData(WorkerRole.InteractiveAgent, 2u, SessionConnectState.Active, true, true)]
    [InlineData(WorkerRole.InteractiveAgent, 1u, SessionConnectState.Connected, true, true)]
    public void Desktop_automation_is_available_only_to_the_interactive_agent_on_an_unlocked_connected_desktop(WorkerRole role, uint session, SessionConnectState state, bool input, bool expected)
    {
        var a = WorkerAvailability.ForDesktopAutomation(role, new DesktopFacts(session, state, input));
        Assert.Equal(expected, a.Available);
        Assert.Equal(!expected, a.Reason is not null);
    }
}
