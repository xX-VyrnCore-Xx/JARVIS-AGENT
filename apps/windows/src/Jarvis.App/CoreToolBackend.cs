using System.Security.Authentication;
using Grpc.Core;
using Grpc.Net.Client;
using Jarvis.Domain;
using Jarvis.Transport;
using Jarvis.V1;

namespace Jarvis.App;

/// <summary>The real <see cref="IToolBackend"/>: <c>ToolService</c> over the paired channel. The approval nonce lives only inside <see cref="ExecuteAsync"/>.</summary>
internal sealed class CoreToolBackend(GrpcChannel channel, string principalId) : IToolBackend
{
    private static DateTime Deadline() => DateTime.UtcNow.AddSeconds(20);

    private ToolService.ToolServiceClient Client => new(channel);

    public async Task<ToolProposal> ProposeAsync(string tool, IReadOnlyList<(string Name, string Value)> args, CancellationToken ct)
    {
        try
        {
            var request = new ProposeRequest { PrincipalId = principalId, Tool = tool };
            foreach (var (name, value) in args)
            {
                request.Args.Add(new ToolArg { Name = name, Value = value });
            }

            var r = await Client.ProposeAsync(request, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
            return new ToolProposal(r.RunId, r.Tool, r.Target, r.Risk, r.RequiresApproval, r.State, r.Diff, r.ParamsDigest);
        }
        catch (Exception ex) when (Translate(ex) is { } translated)
        {
            throw translated;
        }
    }

    public async Task<ToolOutcome> ExecuteAsync(ToolProposal proposal, bool approve, CancellationToken ct)
    {
        try
        {
            var execute = new ExecuteRequest { PrincipalId = principalId, RunId = proposal.RunId };
            if (approve)
            {
                var a = await Client.ApproveAsync(new ApproveRequest { PrincipalId = principalId, RunId = proposal.RunId }, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
                execute.ApprovalId = a.ApprovalId;
                execute.Nonce = a.Nonce;
            }

            var r = await Client.ExecuteAsync(execute, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
            return new ToolOutcome(r.RunId, r.State, r.Output, r.OutputTruncated, r.OutputRedacted, r.PostconditionChecked, r.PostconditionOk, r.Detail);
        }
        catch (Exception ex) when (Translate(ex) is { } translated)
        {
            throw translated;
        }
    }

    public async Task CancelAsync(string runId, CancellationToken ct)
    {
        try
        {
            _ = await Client.CancelAsync(new CancelRunRequest { PrincipalId = principalId, RunId = runId }, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
        }
        catch (Exception ex) when (Translate(ex) is { } translated)
        {
            throw translated;
        }
    }

    public async Task<IReadOnlyList<ToolRunInfo>> ListRunsAsync(uint limit, CancellationToken ct)
    {
        try
        {
            var r = await Client.ListRunsAsync(new ListRunsRequest { PrincipalId = principalId, Limit = limit }, deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
            return [.. r.Runs.Select(x => new ToolRunInfo(x.RunId, x.Tool, x.Target, x.State, x.Detail))];
        }
        catch (Exception ex) when (Translate(ex) is { } translated)
        {
            throw translated;
        }
    }

    private static Exception? Translate(Exception ex) => ex switch
    {
        RpcException { StatusCode: StatusCode.Unavailable or StatusCode.DeadlineExceeded or StatusCode.Cancelled } r => new CoreUnavailableException(r.Status.Detail, r),
        RpcException r => new CoreRejectedException($"{r.StatusCode}: {r.Status.Detail}", r),
        PinException p => new CoreRejectedException("Il certificato del Core non corrisponde all'impronta associata: " + p.Message, p),
        HttpRequestException or IOException or AuthenticationException => new CoreUnavailableException(ex.Message, ex),
        _ => null,
    };
}
