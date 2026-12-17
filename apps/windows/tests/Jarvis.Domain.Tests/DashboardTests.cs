using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

/// <summary>TEST DOUBLE ONLY: returns the facts it is given or fails like an unreachable or refusing Core.</summary>
internal sealed class FakeOverview(DashboardFacts facts) : IDashboardBackend
{
    public bool Down;
    public bool Reject;

    public Task<DashboardFacts> OverviewAsync(CancellationToken ct) =>
        Down ? throw new CoreUnavailableException("down") : Reject ? throw new CoreRejectedException("PermissionDenied") : Task.FromResult(facts);
}

public class DashboardTests
{
    private static readonly DateTimeOffset T0 = new(2026, 1, 1, 12, 0, 0, TimeSpan.Zero);

    private static DashboardFacts Facts(bool dbOk = true, bool configured = true, bool connectorOn = true, uint pending = 0, bool suspended = false) => new(
        new InferenceFacts(configured, "nim", "modello-x", connectorOn, 1234, 3, 1),
        [new ConnectorFacts("example.invalid", 443, true, ["chat"]), new ConnectorFacts("altro.invalid", 443, false, [])],
        pending, true, 5_000_000, new EngineFacts("0.7.1", 90_000, 4, dbOk, 120, 2, 3, 1, 4, 17, 9000, suspended));

    [Fact]
    public void Healthy_facts_produce_ok_tiles_with_a_written_status()
    {
        var t = DashboardTiles.From(Facts());
        Assert.Contains(t, x => x.Title == "Database" && x.Status == TileStatus.Ok && x.Value.Contains("4 ms"));
        Assert.Contains(t, x => x.Title == "Core" && x.Detail!.Contains("1 g 1 h"));
        Assert.Contains(t, x => x.Title == "Agenti" && x.Value == "2 approvati su 3");
        Assert.Contains(t, x => x.Title == "Connettori" && x.Value == "1 abilitati su 2" && x.Detail!.Contains("(disabilitato)"));
        Assert.All(t, x => Assert.False(string.IsNullOrEmpty(x.StatusLabel)));
    }

    [Fact]
    public void Evaluation_tile_never_invents_figures()
    {
        Assert.Equal("Non riportata dal Core", DashboardTiles.Evaluation(null).Value);
        var none = DashboardTiles.Evaluation(new EvaluationFacts(false, "nessun benchmark", "", "", 0, "", [], []));
        Assert.Equal("Nessun benchmark registrato", none.Value);
        var domains = new[]
        {
            new EvaluationDomainFacts("voice_interaction", true, null, 1.0, null, 1.0),
            new EvaluationDomainFacts("reasoning", false, null, null, null, null),
        };
        var ok = DashboardTiles.Evaluation(new EvaluationFacts(true, "", "jarvis-mixed", "1.0.0", 2, "Nessun fine-tuning.", domains, []));
        Assert.Equal(TileStatus.Neutral, ok.Status);
        Assert.Contains("1 domini con motore su 2", ok.Detail);
        Assert.Contains("base   ──────────", ok.Detail);
        Assert.Equal("██████████", DashboardTiles.Bar(1.0));
        Assert.Equal("█████░░░░░", DashboardTiles.Bar(0.5));
        Assert.Equal("░░░░░░░░░░", DashboardTiles.Bar(0.0));
        var bad = DashboardTiles.Evaluation(new EvaluationFacts(true, "", "jarvis-mixed", "1.0.0", 2, "", domains, ["voice_interaction · rules: 1.00 → 0.00"]));
        Assert.Equal(TileStatus.Attention, bad.Status);
    }

    [Fact]
    public void Failures_and_attention_are_surfaced_not_hidden()
    {
        var bad = DashboardTiles.From(Facts(dbOk: false, configured: false, pending: 2, suspended: true));
        Assert.Equal(TileStatus.Critical, bad.Single(x => x.Title == "Database").Status);
        Assert.Equal("Problema", bad.Single(x => x.Title == "Database").StatusLabel);
        Assert.Equal("Non configurato", bad.Single(x => x.Title == "Modello").Value);
        Assert.Equal(TileStatus.Attention, bad.Single(x => x.Title == "Approvazioni in attesa").Status);
        Assert.Equal(TileStatus.Attention, bad.Single(x => x.Title == "Core").Status);
        Assert.Equal(TileStatus.Attention, DashboardTiles.From(Facts(connectorOn: false)).Single(x => x.Title == "Modello").Status);
    }

    [Fact]
    public void An_unknown_database_size_is_said_to_be_unknown_not_zero()
    {
        var f = Facts() with { DatabaseSizeKnown = false, DatabaseSizeBytes = 0 };
        Assert.Equal("Dimensione non nota", DashboardTiles.From(f).Single(x => x.Title == "Database").Detail);
    }

    [Fact]
    public void Units_are_formatted_in_italian()
    {
        Assert.Equal("4,8 MB", DashboardTiles.Bytes(5_000_000));
        Assert.Equal("512 B", DashboardTiles.Bytes(512));
        Assert.Equal("2 min 5 s", DashboardTiles.Uptime(125));
        Assert.Equal("1 h 1 min", DashboardTiles.Uptime(3660));
    }

    [Fact]
    public async Task Facts_stay_visible_but_are_labelled_old_when_the_core_goes_away_and_nothing_is_invented()
    {
        var link = new ConnectionModel();
        var backend = new FakeOverview(Facts());
        var s = new DashboardSession(backend, link, () => T0);
        Assert.Empty(s.Tiles);
        Assert.Equal("Nessun dato: il Core non è raggiungibile.", s.Note);
        await s.RefreshAsync();
        Assert.Equal(LinkKind.Online, link.State);
        Assert.StartsWith("Aggiornato alle", s.Note);
        backend.Down = true;
        await s.RefreshAsync();
        Assert.Equal(LinkKind.Offline, link.State);
        Assert.StartsWith("Dati non aggiornati", s.Note);
        Assert.NotEmpty(s.Tiles);
    }

    [Fact]
    public async Task A_refusal_is_reported_and_is_not_an_outage()
    {
        var link = new ConnectionModel();
        var s = new DashboardSession(new FakeOverview(Facts()) { Reject = true }, link, () => T0);
        await s.RefreshAsync();
        Assert.Equal("Il Core ha rifiutato la richiesta: PermissionDenied", s.Note);
        Assert.Equal(LinkKind.Connecting, link.State);
        Assert.Empty(s.Tiles);
    }

    [Fact]
    public void Presence_follows_only_what_the_core_reported()
    {
        static DashboardFacts Idle(bool dbOk = true, uint pending = 0, uint inFlight = 0)
        {
            var f = Facts(dbOk: dbOk, pending: pending);
            return f with { Inference = f.Inference with { InFlight = inFlight } };
        }

        Assert.Equal(CoreVisualState.Offline, Presence.Derive(PresenceSignals.From(LinkKind.Offline, Idle())));
        Assert.Equal(CoreVisualState.Offline, Presence.Derive(PresenceSignals.From(LinkKind.Connecting, null)));
        Assert.Equal(CoreVisualState.Standby, Presence.Derive(PresenceSignals.From(LinkKind.Online, Idle())));
        Assert.Equal(CoreVisualState.Standby, Presence.Derive(PresenceSignals.From(LinkKind.Online, null)));
        Assert.Equal(CoreVisualState.Error, Presence.Derive(PresenceSignals.From(LinkKind.Online, Idle(dbOk: false))));
        Assert.Equal(CoreVisualState.AwaitingApproval, Presence.Derive(PresenceSignals.From(LinkKind.Online, Idle(pending: 1))));
        Assert.Equal(CoreVisualState.Thinking, Presence.Derive(PresenceSignals.From(LinkKind.Online, Idle(inFlight: 2))));
        Assert.Equal(CoreVisualState.Speaking, Presence.Derive(PresenceSignals.From(LinkKind.Online, Idle(), speechPlaying: true)));
        Assert.Equal(CoreVisualState.Listening, Presence.Derive(PresenceSignals.From(LinkKind.Online, Idle(), micCapturing: true)));
    }
}
