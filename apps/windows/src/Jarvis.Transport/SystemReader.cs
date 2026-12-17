using Grpc.Net.Client;
using Jarvis.V1;

namespace Jarvis.Transport;

/// <summary>Read-only facts about the Core (policy <c>system.read</c>) and the connected accounts (<c>connector.read</c> on the Core). Nothing here can change the Core.</summary>
public sealed record CoreOverview(string Version, ulong UptimeSecs, bool DatabaseOk, ulong Memories, uint GoalsActive, uint PendingApprovals, bool InferenceConfigured, string Model);

/// <summary>One connected account as the Core reports it; never carries a token.</summary>
public sealed record ConnectorState(string Provider, string State, IReadOnlyList<string> GrantedScopes, string Detail);

public sealed class SystemReader(GrpcChannel channel, string principalId)
{
    private static DateTime Deadline() => DateTime.UtcNow.AddSeconds(10);

    public async Task<CoreOverview> OverviewAsync(CancellationToken ct = default)
    {
        var r = await new SystemService.SystemServiceClient(channel).OverviewAsync(new OverviewRequest(), deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
        var e = r.Engine ?? new EngineStatus();
        return new CoreOverview(e.Version, e.UptimeSecs, e.DatabaseOk, e.Memories, e.GoalsActive, r.PendingApprovals, r.Inference?.Configured ?? false, r.Inference?.ModelId ?? string.Empty);
    }

    /// <summary>The full overview message (inference, engine, workload, approvals) for the dashboard. Absent facts stay absent; callers must not turn them into zeros.</summary>
    public async Task<OverviewResponse> RawOverviewAsync(CancellationToken ct = default) =>
        await new SystemService.SystemServiceClient(channel).OverviewAsync(new OverviewRequest(), deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);

    /// <summary>The latest recorded benchmark summary (policy <c>system.read</c>). Read-only.</summary>
    public async Task<EvaluationLatestResponse> LatestEvaluationAsync(CancellationToken ct = default) =>
        await new EvaluationService.EvaluationServiceClient(channel)
            .LatestAsync(new EvaluationLatestRequest { PrincipalId = principalId }, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);

    public async Task<IReadOnlyList<ConnectorState>> ConnectorsAsync(CancellationToken ct = default)
    {
        var r = await new ConnectorService.ConnectorServiceClient(channel)
            .StatusAsync(new ConnectorStatusRequest { PrincipalId = principalId }, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
        return [.. r.Connectors.Select(c => new ConnectorState(c.Provider, c.State, [.. c.GrantedScopes], c.Detail))];
    }
}
