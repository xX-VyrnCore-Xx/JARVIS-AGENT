using Grpc.Core;
using Grpc.Net.Client;
using Jarvis.Domain;
using Jarvis.V1;

namespace Jarvis.App;

/// <summary>The device side of <c>DeviceToolService</c> over the paired channel. The capability token only travels from <see cref="ClaimAsync"/> to <see cref="ReportAsync"/>; it is never logged.</summary>
internal sealed class CoreDeviceTaskBackend(GrpcChannel channel, string deviceId) : IDeviceTaskBackend
{
    private DeviceToolService.DeviceToolServiceClient Client => new(channel);

    public async Task<DeviceTaskInfo?> ClaimAsync(IReadOnlyList<string> adapters, int waitSeconds, CancellationToken ct)
    {
        var request = new ClaimDeviceTaskRequest { DeviceId = deviceId, WaitSeconds = (uint)waitSeconds };
        request.Adapters.AddRange(adapters);
        var r = await Client.ClaimAsync(request, deadline: DateTime.UtcNow.AddSeconds(waitSeconds + 15), cancellationToken: ct).ConfigureAwait(false);
        if (!r.HasTask || r.Task is null)
        {
            return null;
        }

        var t = r.Task;
        return new DeviceTaskInfo(t.RunId, t.Adapter, [.. t.Args.Select(a => (a.Name, a.Value))], t.CapabilityToken, (int)Math.Min(t.TimeoutMs, int.MaxValue));
    }

    public async Task ReportAsync(DeviceTaskInfo task, DeviceTaskReport report, CancellationToken ct)
    {
        var request = new ReportDeviceTaskRequest
        {
            DeviceId = deviceId,
            RunId = task.RunId,
            CapabilityToken = task.Token,
            Status = report.Status switch
            {
                DeviceOutcome.Succeeded => Jarvis.V1.DeviceTaskStatus.Succeeded,
                DeviceOutcome.Refused => Jarvis.V1.DeviceTaskStatus.Refused,
                _ => Jarvis.V1.DeviceTaskStatus.Failed,
            },
            PreviousValue = report.Previous,
            ObservedValue = report.Observed,
            Detail = report.Detail,
        };
        _ = await Client.ReportAsync(request, deadline: DateTime.UtcNow.AddSeconds(15), cancellationToken: ct).ConfigureAwait(false);
    }
}

/// <summary>Background loop that asks the Core for work for this PC. A broken connection is waited out, never turned into an effect.</summary>
internal sealed class DeviceWorker : IDisposable
{
    private readonly CancellationTokenSource stop = new();
    private readonly Task running;

    public DeviceWorker(DeviceTaskLoop loop)
    {
        running = Task.Run(() => RunAsync(loop, stop.Token));
    }

    public void Dispose()
    {
        stop.Cancel();
        try
        {
            running.Wait(TimeSpan.FromSeconds(2));
        }
        catch (AggregateException)
        {
            // Stopping: nothing to report.
        }

        stop.Dispose();
    }

    private static async Task RunAsync(DeviceTaskLoop loop, CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            try
            {
                _ = await loop.RunOnceAsync(25, ct).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested)
            {
                return;
            }
            catch (Exception ex) when (ex is RpcException or HttpRequestException or IOException or OperationCanceledException)
            {
                await Task.Delay(TimeSpan.FromSeconds(10), ct).ConfigureAwait(false);
            }
        }
    }
}
