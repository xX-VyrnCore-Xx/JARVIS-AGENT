using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

/// <summary>TEST DOUBLE ONLY: records what the session asked of the Core and can fail like an unreachable or refusing Core.</summary>
internal sealed class FakeTools : IToolBackend
{
    public readonly List<string> Calls = [];
    public bool WriteTool;
    public bool Down;
    public bool Reject;

    public Task<ToolProposal> ProposeAsync(string tool, IReadOnlyList<(string Name, string Value)> args, CancellationToken ct)
    {
        Calls.Add("propose:" + tool);
        return Down ? throw new CoreUnavailableException("down")
            : Reject ? throw new CoreRejectedException("PermissionDenied")
            : Task.FromResult(new ToolProposal("run-1", tool, "note/todo.txt", WriteTool ? "medium" : "low", WriteTool, WriteTool ? "WAITING_APPROVAL" : "READY", WriteTool ? "+ ciao" : string.Empty, "abc123"));
    }

    public Task<ToolOutcome> ExecuteAsync(ToolProposal proposal, bool approve, CancellationToken ct)
    {
        Calls.Add("execute:" + proposal.RunId + ":approve=" + approve);
        return Down ? throw new CoreUnavailableException("down")
            : Task.FromResult(new ToolOutcome(proposal.RunId, "SUCCEEDED", "ok", false, false, true, true, string.Empty));
    }

    public Task CancelAsync(string runId, CancellationToken ct)
    {
        Calls.Add("cancel:" + runId);
        return Task.CompletedTask;
    }

    public Task<IReadOnlyList<ToolRunInfo>> ListRunsAsync(uint limit, CancellationToken ct) =>
        Task.FromResult<IReadOnlyList<ToolRunInfo>>([new ToolRunInfo("run-1", "fs.write", "note/todo.txt", "SUCCEEDED", string.Empty)]);
}

public class ToolSessionTests
{
    private static readonly (string, string)[] Args = [("path", "note/todo.txt")];

    [Fact]
    public async Task A_proposal_alone_never_executes_anything()
    {
        var fake = new FakeTools { WriteTool = true };
        var s = new ToolSession(fake, new ConnectionModel());
        Assert.True(await s.ProposeAsync("fs.write", Args));
        Assert.True(s.Proposal!.RequiresApproval);
        Assert.Equal(["propose:fs.write"], fake.Calls);
        Assert.Null(s.Outcome);
    }

    [Fact]
    public async Task Confirming_a_write_executes_it_with_approval_and_clears_the_proposal()
    {
        var fake = new FakeTools { WriteTool = true };
        var s = new ToolSession(fake, new ConnectionModel());
        await s.ProposeAsync("fs.write", Args);
        Assert.True(await s.ConfirmAsync());
        Assert.Contains("execute:run-1:approve=True", fake.Calls);
        Assert.True(s.Outcome!.Succeeded);
        Assert.Null(s.Proposal);
        Assert.NotEmpty(s.Runs);
    }

    [Fact]
    public async Task A_read_runs_without_asking_for_an_approval()
    {
        var fake = new FakeTools();
        var s = new ToolSession(fake, new ConnectionModel());
        await s.ProposeAsync("fs.list", Args);
        await s.ConfirmAsync();
        Assert.Contains("execute:run-1:approve=False", fake.Calls);
    }

    [Fact]
    public async Task Declining_cancels_the_run_on_the_core_and_executes_nothing()
    {
        var fake = new FakeTools { WriteTool = true };
        var s = new ToolSession(fake, new ConnectionModel());
        await s.ProposeAsync("fs.write", Args);
        await s.DiscardAsync();
        Assert.Contains("cancel:run-1", fake.Calls);
        Assert.DoesNotContain(fake.Calls, c => c.StartsWith("execute", StringComparison.Ordinal));
        Assert.Null(s.Proposal);
        Assert.Equal("Operazione annullata.", s.Note);
    }

    [Fact]
    public async Task Confirming_without_a_proposal_does_nothing()
    {
        var fake = new FakeTools();
        var s = new ToolSession(fake, new ConnectionModel());
        Assert.False(await s.ConfirmAsync());
        Assert.Empty(fake.Calls);
    }

    [Fact]
    public async Task A_refusal_and_an_outage_are_reported_in_words_without_a_proposal()
    {
        var s = new ToolSession(new FakeTools { Reject = true }, new ConnectionModel());
        Assert.False(await s.ProposeAsync("fs.read", Args));
        Assert.Contains("rifiutato", s.Note);
        Assert.Null(s.Proposal);

        var down = new ToolSession(new FakeTools { Down = true }, new ConnectionModel());
        Assert.False(await down.ProposeAsync("fs.read", Args));
        Assert.Contains("non è raggiungibile", down.Note);
    }

    [Fact]
    public void The_catalog_marks_only_the_write_tool_as_needing_confirmation_and_never_softens_an_unknown_risk()
    {
        Assert.Equal(["fs.write"], ToolCatalog.All.Where(t => t.Writes).Select(t => t.Id));
        Assert.Equal("alto", ToolCatalog.RiskLabel("high"));
        Assert.Equal("critical", ToolCatalog.RiskLabel("critical"));
    }
}
