using System.Security.Authentication;
using Grpc.Core;
using Jarvis.Domain;
using Jarvis.Transport;

namespace Jarvis.App;

/// <summary>The real <see cref="IDashboardBackend"/>: <c>SystemService.Overview</c> over the paired channel. It maps fields one to one; a field the Core leaves out stays out.</summary>
internal sealed class CoreDashboardBackend(SystemReader reader) : IDashboardBackend
{
    public async Task<DashboardFacts> OverviewAsync(CancellationToken ct)
    {
        try
        {
            var r = await reader.RawOverviewAsync(ct).ConfigureAwait(false);
            var i = r.Inference ?? new Jarvis.V1.InferenceStatus();
            var e = r.Engine ?? new Jarvis.V1.EngineStatus();
            var evaluation = await EvaluationAsync(ct).ConfigureAwait(false);
            return new DashboardFacts(
                new InferenceFacts(i.Configured, i.Provider, i.ModelId, i.ConnectorEnabled, i.RequestsTotal, i.RequestsLastMinute, i.InFlight),
                [.. r.Connectors.Select(c => new ConnectorFacts(c.Host, c.Port, c.Enabled, [.. c.Purposes]))],
                r.PendingApprovals, r.DatabaseSizeKnown, r.DatabaseSizeBytes,
                new EngineFacts(e.Version, e.UptimeSecs, e.DatabasePingMs, e.DatabaseOk, e.Memories, e.AgentsApproved, e.AgentsTotal,
                    e.GoalsActive, e.GoalsTotal, e.ToolRuns24H, e.AuditRecords, e.AutonomySuspended),
                evaluation);
        }
        catch (RpcException ex) when (ex.StatusCode is StatusCode.Unavailable or StatusCode.DeadlineExceeded or StatusCode.Cancelled)
        {
            throw new CoreUnavailableException(ex.Status.Detail, ex);
        }
        catch (RpcException ex)
        {
            throw new CoreRejectedException($"{ex.StatusCode}: {ex.Status.Detail}", ex);
        }
        catch (PinException ex)
        {
            throw new CoreRejectedException("Il certificato del Core non corrisponde all'impronta associata: " + ex.Message, ex);
        }
        catch (Exception ex) when (ex is HttpRequestException or IOException or AuthenticationException)
        {
            throw new CoreUnavailableException(ex.Message, ex);
        }
    }

    /// <summary>The benchmark is optional: an older Core without the service, or a refusal, leaves it absent instead of failing the overview.</summary>
    private async Task<EvaluationFacts?> EvaluationAsync(CancellationToken ct)
    {
        try
        {
            var r = await reader.LatestEvaluationAsync(ct).ConfigureAwait(false);
            return new EvaluationFacts(
                r.Available, r.Reason, r.DatasetName, r.DatasetVersion, r.EvaluationsRecorded, r.FineTuning,
                [.. r.Domains.Select(d => new EvaluationDomainFacts(
                    d.Domain, d.Status != "NO_ENGINE",
                    d.HasBaseline ? d.Baseline : null, d.HasRules ? d.Rules : null, d.HasTrained ? d.Trained : null,
                    d.HasTestRules ? d.TestRules : null))],
                [.. r.Regressions.Select(g => $"{g.Domain} · {g.Predictor}: {g.Before:0.00} → {g.After:0.00}")]);
        }
        catch (RpcException)
        {
            return null;
        }
    }
}
