using Grpc.Net.Client;
using Jarvis.V1;

namespace Jarvis.Transport;

/// <summary>Dashboard facts, read-only (policy <c>system.read</c>, default-deny on the Core). The Core reports absent facts as absent; callers must not turn them into zeros.</summary>
public sealed class SystemReader(GrpcChannel channel)
{
    private readonly SystemService.SystemServiceClient _c = new(channel);

    public async Task<OverviewResponse> OverviewAsync(CancellationToken ct = default) =>
        await _c.OverviewAsync(new OverviewRequest(), deadline: DateTime.UtcNow.AddSeconds(10), cancellationToken: ct).ConfigureAwait(false);
}
