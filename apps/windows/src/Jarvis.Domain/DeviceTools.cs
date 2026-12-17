namespace Jarvis.Domain;

/// <summary>A task the Core dispatched to this device (ADR-035). The token is a secret: never logged, shown or stored.</summary>
public sealed record DeviceTaskInfo(string RunId, string Adapter, IReadOnlyList<(string Name, string Value)> Args, string Token, int TimeoutMs);

public enum DeviceOutcome
{
    Succeeded,
    Failed,
    Refused,
}

/// <summary>What the device tells the Core: the value before the change, the value read back after it, and a short reason when it did not work.</summary>
public sealed record DeviceTaskReport(DeviceOutcome Status, string Previous, string Observed, string Detail);

/// <summary>A local effect with its own read-back. It never trusts the caller: <see cref="DeviceTaskExecutor"/> validates first.</summary>
public interface IDeviceAdapter
{
    string Name { get; }

    /// <summary>Applies the change and returns the value before it and the value read back from the system afterwards.</summary>
    Task<(string Previous, string Observed)> RunAsync(IReadOnlyList<(string Name, string Value)> args, CancellationToken ct);
}

/// <summary>The device side of the Core's task queue.</summary>
public interface IDeviceTaskBackend
{
    /// <summary>Waits up to <paramref name="waitSeconds"/> for a task among <paramref name="adapters"/>; null when none came.</summary>
    Task<DeviceTaskInfo?> ClaimAsync(IReadOnlyList<string> adapters, int waitSeconds, CancellationToken ct);

    Task ReportAsync(DeviceTaskInfo task, DeviceTaskReport report, CancellationToken ct);
}

/// <summary>The allow-list, mirrored from the Core (REQ-TOOL-007). Both sides validate, so a bug on one side does not widen what the other accepts.</summary>
public static class DeviceToolCatalog
{
    private static readonly string[] Layouts = ["snap_left", "snap_right", "maximize", "minimize_all", "restore_all"];

    public static IReadOnlyList<string> Names { get; } = ["device.volume.get", "device.volume.set", "device.volume.mute", "device.window.layout"];

    /// <summary>Null when valid; otherwise a short reason. Every declared argument exactly once, nothing else, plain digits and fixed words only.</summary>
    public static string? Validate(string name, IReadOnlyList<(string Name, string Value)> args)
    {
        string[]? declared = name switch
        {
            "device.volume.get" => [],
            "device.volume.set" => ["level"],
            "device.volume.mute" => ["muted"],
            "device.window.layout" => ["layout"],
            _ => null,
        };
        if (declared is null)
        {
            return "unknown tool";
        }

        if (args.Count != declared.Length || args.Select(a => a.Name).Distinct(StringComparer.Ordinal).Count() != args.Count || args.Any(a => !declared.Contains(a.Name, StringComparer.Ordinal)))
        {
            return "arguments do not match the tool";
        }

        var value = args.Count == 0 ? string.Empty : args[0].Value;
        return name switch
        {
            "device.volume.set" => IsLevel(value) ? null : "level must be 0-100",
            "device.volume.mute" => value is "true" or "false" ? null : "muted must be true or false",
            "device.window.layout" => Layouts.Contains(value, StringComparer.Ordinal) ? null : "layout not allowed",
            _ => null,
        };
    }

    private static bool IsLevel(string v) =>
        v.Length is >= 1 and <= 3 && v.All(char.IsAsciiDigit) && (v == "0" || v[0] != '0') && int.Parse(v, System.Globalization.CultureInfo.InvariantCulture) <= 100;
}

/// <summary>Runs one task: validate again, find the adapter, apply a time limit, and turn every outcome into a report. Nothing here throws for a bad task.</summary>
public sealed class DeviceTaskExecutor(IEnumerable<IDeviceAdapter> adapters)
{
    private readonly Dictionary<string, IDeviceAdapter> byName = adapters.ToDictionary(a => a.Name, StringComparer.Ordinal);

    public IReadOnlyList<string> AdapterNames => [.. byName.Keys.Order(StringComparer.Ordinal)];

    public async Task<DeviceTaskReport> ExecuteAsync(DeviceTaskInfo task, CancellationToken ct)
    {
        if (DeviceToolCatalog.Validate(task.Adapter, task.Args) is { } why)
        {
            return new DeviceTaskReport(DeviceOutcome.Refused, string.Empty, string.Empty, why);
        }

        if (!byName.TryGetValue(task.Adapter, out var adapter))
        {
            return new DeviceTaskReport(DeviceOutcome.Refused, string.Empty, string.Empty, "no adapter for this tool on this device");
        }

        using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
        var timeout = TimeSpan.FromMilliseconds(Math.Clamp(task.TimeoutMs, 100, 10_000));
        try
        {
            // WaitAsync also covers an adapter that ignores its cancellation token: the task is reported as timed out, not awaited forever.
            var (previous, observed) = await adapter.RunAsync(task.Args, limit.Token).WaitAsync(timeout, ct).ConfigureAwait(false);
            return new DeviceTaskReport(DeviceOutcome.Succeeded, previous, observed, string.Empty);
        }
        catch (TimeoutException)
        {
            await limit.CancelAsync().ConfigureAwait(false);
            return new DeviceTaskReport(DeviceOutcome.Failed, string.Empty, string.Empty, "timeout");
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            // Only the type: a message could carry paths or other local detail.
            return new DeviceTaskReport(DeviceOutcome.Failed, string.Empty, string.Empty, ex.GetType().Name);
        }
    }
}

/// <summary>One claim, one run, one report. The caller repeats it; a failed report is not retried with the same token (it is single use).</summary>
public sealed class DeviceTaskLoop(IDeviceTaskBackend backend, DeviceTaskExecutor executor)
{
    /// <summary>True when a task was handled.</summary>
    public async Task<bool> RunOnceAsync(int waitSeconds, CancellationToken ct)
    {
        var task = await backend.ClaimAsync(executor.AdapterNames, waitSeconds, ct).ConfigureAwait(false);
        if (task is null)
        {
            return false;
        }

        var report = await executor.ExecuteAsync(task, ct).ConfigureAwait(false);
        await backend.ReportAsync(task, report, ct).ConfigureAwait(false);
        return true;
    }
}
