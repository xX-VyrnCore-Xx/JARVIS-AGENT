using Jarvis.Domain;
using Xunit;

namespace Jarvis.Domain.Tests;

public sealed class DeviceToolTests
{
    /// <summary>Test double: stands in for the operating system and is not a production adapter.</summary>
    private sealed class FakeAdapter(string name, Func<IReadOnlyList<(string Name, string Value)>, Task<(string, string)>> run) : IDeviceAdapter
    {
        public int Calls { get; private set; }

        public string Name => name;

        public Task<(string Previous, string Observed)> RunAsync(IReadOnlyList<(string Name, string Value)> args, CancellationToken ct)
        {
            Calls++;
            return run(args);
        }
    }

    private sealed class FakeBackend(DeviceTaskInfo? next) : IDeviceTaskBackend
    {
        public List<(DeviceTaskInfo Task, DeviceTaskReport Report)> Reports { get; } = [];

        public IReadOnlyList<string>? Asked { get; private set; }

        public Task<DeviceTaskInfo?> ClaimAsync(IReadOnlyList<string> adapters, int waitSeconds, CancellationToken ct)
        {
            Asked = adapters;
            return Task.FromResult(next);
        }

        public Task ReportAsync(DeviceTaskInfo task, DeviceTaskReport report, CancellationToken ct)
        {
            Reports.Add((task, report));
            return Task.CompletedTask;
        }
    }

    private static DeviceTaskInfo Job(string adapter, params (string, string)[] args) => new("run-1", adapter, args, "secret-token", 1000);

    [Fact]
    public void ValidationAcceptsOnlyTheAllowList()
    {
        Assert.Null(DeviceToolCatalog.Validate("device.volume.get", []));
        Assert.Null(DeviceToolCatalog.Validate("device.volume.set", [("level", "0")]));
        Assert.Null(DeviceToolCatalog.Validate("device.volume.set", [("level", "100")]));
        Assert.Null(DeviceToolCatalog.Validate("device.volume.mute", [("muted", "true")]));
        Assert.Null(DeviceToolCatalog.Validate("device.window.layout", [("layout", "snap_left")]));

        Assert.NotNull(DeviceToolCatalog.Validate("device.format.disk", []));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", [("level", "101")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", [("level", "-1")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", [("level", "05")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", [("level", " 5")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", [("level", "5"), ("level", "6")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", [("level", "5"), ("extra", "1")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.set", []));
        Assert.NotNull(DeviceToolCatalog.Validate("device.volume.mute", [("muted", "yes")]));
        Assert.NotNull(DeviceToolCatalog.Validate("device.window.layout", [("layout", "close")]));
    }

    [Fact]
    public async Task AnInvalidTaskIsRefusedAndTheAdapterNeverRuns()
    {
        var adapter = new FakeAdapter("device.volume.set", _ => Task.FromResult(("10", "200")));
        var report = await new DeviceTaskExecutor([adapter]).ExecuteAsync(Job("device.volume.set", ("level", "200")), CancellationToken.None);

        Assert.Equal(DeviceOutcome.Refused, report.Status);
        Assert.Equal(0, adapter.Calls);
    }

    [Fact]
    public async Task ATaskWithoutAnAdapterIsRefused()
    {
        var report = await new DeviceTaskExecutor([]).ExecuteAsync(Job("device.volume.get"), CancellationToken.None);

        Assert.Equal(DeviceOutcome.Refused, report.Status);
    }

    [Fact]
    public async Task ASuccessCarriesThePreviousAndTheReadBackValue()
    {
        var adapter = new FakeAdapter("device.volume.set", _ => Task.FromResult(("55", "40")));
        var report = await new DeviceTaskExecutor([adapter]).ExecuteAsync(Job("device.volume.set", ("level", "40")), CancellationToken.None);

        Assert.Equal(new DeviceTaskReport(DeviceOutcome.Succeeded, "55", "40", string.Empty), report);
    }

    [Fact]
    public async Task AnAdapterErrorBecomesAFailureWithOnlyTheTypeName()
    {
        var adapter = new FakeAdapter("device.volume.get", _ => throw new InvalidOperationException(@"C:\secret\path"));
        var report = await new DeviceTaskExecutor([adapter]).ExecuteAsync(Job("device.volume.get"), CancellationToken.None);

        Assert.Equal(DeviceOutcome.Failed, report.Status);
        Assert.Equal(nameof(InvalidOperationException), report.Detail);
        Assert.DoesNotContain("secret", report.Detail, StringComparison.Ordinal);
    }

    [Fact]
    public async Task AnAdapterThatNeverReturnsTimesOut()
    {
        var adapter = new FakeAdapter("device.volume.get", _ => new TaskCompletionSource<(string, string)>().Task);
        var started = Job("device.volume.get") with { TimeoutMs = 100 };
        var report = await new DeviceTaskExecutor([adapter]).ExecuteAsync(started, CancellationToken.None).WaitAsync(TimeSpan.FromSeconds(5));

        Assert.Equal(DeviceOutcome.Failed, report.Status);
        Assert.Equal("timeout", report.Detail);
    }

    [Fact]
    public async Task TheLoopClaimsOnlyWhatThisDeviceCanDoAndReportsOnce()
    {
        var adapter = new FakeAdapter("device.volume.get", _ => Task.FromResult(("", "37")));
        var backend = new FakeBackend(Job("device.volume.get"));
        var loop = new DeviceTaskLoop(backend, new DeviceTaskExecutor([adapter]));

        Assert.True(await loop.RunOnceAsync(0, CancellationToken.None));
        Assert.Equal("device.volume.get", Assert.Single(backend.Asked!));
        var (task, report) = Assert.Single(backend.Reports);
        Assert.Equal("run-1", task.RunId);
        Assert.Equal("37", report.Observed);
    }

    [Fact]
    public async Task TheLoopDoesNothingWhenThereIsNoTask()
    {
        var backend = new FakeBackend(null);
        var loop = new DeviceTaskLoop(backend, new DeviceTaskExecutor([]));

        Assert.False(await loop.RunOnceAsync(0, CancellationToken.None));
        Assert.Empty(backend.Reports);
    }
}
