using Grpc.Net.Client;
using Jarvis.V1;

namespace Jarvis.Transport;

/// <summary>One conversation in the Core's history.</summary>
public sealed record ConversationInfo(string Id, string Title, DateTimeOffset? LastActivity, ulong TurnCount, bool Archived);

/// <summary>History and chat over the paired channel. The Core holds the history; this client keeps no authoritative copy.</summary>
public sealed class ConversationClient(GrpcChannel channel, string principalId)
{
    private readonly ConversationService.ConversationServiceClient _c = new(channel);

    private static DateTime Deadline() => DateTime.UtcNow.AddSeconds(10);

    /// <summary>Newest activity first; pass the last item's <c>LastActivity</c> as <paramref name="before"/> for the next page.</summary>
    public async Task<IReadOnlyList<ConversationInfo>> ListAsync(uint limit = 50, DateTimeOffset? before = null, bool includeArchived = false, CancellationToken ct = default)
    {
        var r = await _c.ListConversationsAsync(
            new ListConversationsRequest { PrincipalId = principalId, Limit = limit, IncludeArchived = includeArchived, Before = before?.ToString("O", System.Globalization.CultureInfo.InvariantCulture) ?? string.Empty },
            deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
        return [.. r.Conversations.Select(c => new ConversationInfo(
            c.ConversationId, c.Title,
            DateTimeOffset.TryParse(c.LastActivity, System.Globalization.CultureInfo.InvariantCulture, System.Globalization.DateTimeStyles.AssumeUniversal, out var t) ? t : null,
            c.TurnCount, c.Archived))];
    }

    public async Task<IReadOnlyList<Turn>> TurnsAsync(string conversationId, ulong afterSeq = 0, uint limit = 200, CancellationToken ct = default)
    {
        var r = await _c.ListAsync(
            new ListTurnsRequest { PrincipalId = principalId, ConversationId = conversationId, AfterSeq = afterSeq, Limit = limit },
            deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
        return [.. r.Turns];
    }

    public async Task<string> CreateAsync(string title, CancellationToken ct = default)
    {
        var r = await _c.CreateAsync(
            new CreateConversationRequest { PrincipalId = principalId, Title = title, Classification = "internal" },
            deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
        return r.ConversationId;
    }

    /// <summary>Sends one message. Retrying with the same <paramref name="clientTurnId"/> never creates a second user turn (the response says <c>Duplicate</c>).</summary>
    public async Task<AskResponse> AskAsync(string conversationId, string clientTurnId, string text, CancellationToken ct = default) =>
        await _c.AskAsync(
            new AskRequest { PrincipalId = principalId, ConversationId = conversationId, ClientTurnId = clientTurnId, Text = text },
            deadline: DateTime.UtcNow.AddSeconds(120), cancellationToken: ct).ConfigureAwait(false);

    /// <summary>Hides (or restores) a conversation; no turn is ever deleted.</summary>
    public async Task ArchiveAsync(string conversationId, bool archived, CancellationToken ct = default) =>
        await _c.ArchiveConversationAsync(
            new ArchiveConversationRequest { PrincipalId = principalId, ConversationId = conversationId, Archived = archived },
            deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);

    public async Task RenameAsync(string conversationId, string title, CancellationToken ct = default) =>
        await _c.RenameConversationAsync(
            new RenameConversationRequest { PrincipalId = principalId, ConversationId = conversationId, Title = title },
            deadline: Deadline(), cancellationToken: ct).ConfigureAwait(false);
}

/// <summary>One goal as the Core reports it.</summary>
public sealed record GoalSummary(string Id, string Description, string State, int RunsStarted, int BudgetRuns, long CriteriaMet, long CriteriaTotal);

/// <summary>Goals and the autonomy state, read-only: a paired device can look but never change them (ADR-029).</summary>
public sealed class GoalsReader(GrpcChannel channel, string principalId)
{
    private readonly AutomationService.AutomationServiceClient _c = new(channel);

    public async Task<IReadOnlyList<GoalSummary>> ListAsync(CancellationToken ct = default)
    {
        var r = await _c.ListGoalsAsync(new ListGoalsRequest { PrincipalId = principalId }, deadline: DateTime.UtcNow.AddSeconds(10), cancellationToken: ct).ConfigureAwait(false);
        return [.. r.Goals.Select(g => new GoalSummary(g.GoalId, g.Description, g.State, g.RunsStarted, g.BudgetRuns, g.CriteriaMet, g.CriteriaTotal))];
    }
}

/// <summary>One non-sensitive memory as the Core reports it.</summary>
public sealed record MemorySummary(string Id, string Type, string Scope, string Classification, string Content);

/// <summary>Memories, read-only. Sensitive memories never reach a paired device and nothing can be written from here (ADR-029).</summary>
public sealed class MemoryReader(GrpcChannel channel, string principalId)
{
    private readonly MemoryService.MemoryServiceClient _c = new(channel);

    public async Task<IReadOnlyList<MemorySummary>> ListAsync(uint limit = 50, CancellationToken ct = default)
    {
        var r = await _c.ListAsync(new MemoryListRequest { PrincipalId = principalId, Limit = limit }, deadline: DateTime.UtcNow.AddSeconds(10), cancellationToken: ct).ConfigureAwait(false);
        return [.. r.Records.Select(m => new MemorySummary(m.MemoryId, m.MemoryType, m.Scope, m.Classification, m.Content))];
    }
}
