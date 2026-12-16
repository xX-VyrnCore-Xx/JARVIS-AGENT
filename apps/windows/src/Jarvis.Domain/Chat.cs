using System.Text.Json;

namespace Jarvis.Domain;

public sealed record ConversationSummary(string Id, string Title, DateTimeOffset? LastActivity, ulong TurnCount, bool Archived);

public sealed record AskOutcome(Turn User, Turn Assistant, bool Duplicate);

/// <summary>The Core could not be reached (network, deadline, TLS). The message stays in the outbox and is retried.</summary>
public sealed class ChatUnavailableException(string message, Exception? inner = null) : Exception(message, inner);

/// <summary>The Core answered but refused the request (policy, unknown conversation). Retrying the same message will not help.</summary>
public sealed class ChatRejectedException(string message, Exception? inner = null) : Exception(message, inner);

/// <summary>What the chat needs from the Core. The real implementation is the paired gRPC channel; tests use a clearly marked fake.</summary>
public interface IChatBackend
{
    Task<IReadOnlyList<ConversationSummary>> ListConversationsAsync(CancellationToken ct);

    Task<string> CreateConversationAsync(string title, CancellationToken ct);

    Task<IReadOnlyList<Turn>> TurnsAsync(string conversationId, ulong afterSeq, uint limit, CancellationToken ct);

    Task<AskOutcome> AskAsync(string conversationId, string clientTurnId, string text, CancellationToken ct);
}

public sealed record ReplicaSnapshot(string? ConversationId, IReadOnlyList<Turn> Turns, IReadOnlyList<PendingMessage> Outbox);

public interface IReplicaStore
{
    ReplicaSnapshot? Load();

    void Save(ReplicaSnapshot snapshot);
}

/// <summary>Offline cache on disk. Content is passed through the supplied protector (DPAPI in the app) so history is not plaintext at rest; a missing or unreadable file is an empty cache, never an error.</summary>
public sealed class JsonReplicaStore(string path, Func<byte[], byte[]>? protect = null, Func<byte[], byte[]>? unprotect = null) : IReplicaStore
{
    public ReplicaSnapshot? Load()
    {
        try
        {
            if (!File.Exists(path))
            {
                return null;
            }

            var bytes = File.ReadAllBytes(path);
            return JsonSerializer.Deserialize<ReplicaSnapshot>(unprotect is null ? bytes : unprotect(bytes));
        }
        catch (Exception e) when (e is IOException or JsonException or System.Security.Cryptography.CryptographicException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    public void Save(ReplicaSnapshot snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        var dir = Path.GetDirectoryName(path);
        if (!string.IsNullOrEmpty(dir))
        {
            Directory.CreateDirectory(dir);
        }

        var plain = JsonSerializer.SerializeToUtf8Bytes(snapshot);
        var tmp = path + ".tmp";
        File.WriteAllBytes(tmp, protect is null ? plain : protect(plain));
        File.Move(tmp, path, overwrite: true);
    }
}

/// <summary>One owner's chat on one device. The Core holds the history; this keeps a cache and an outbox so typing never loses a message while offline.</summary>
public sealed class ChatSession(IChatBackend backend, ConnectionModel link, IReplicaStore store, Func<DateTimeOffset>? clock = null, Func<string>? makeId = null) : IDisposable
{
    private const uint PageSize = 200;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private readonly Func<DateTimeOffset> _now = clock ?? (() => DateTimeOffset.UtcNow);

    public void Dispose() => _gate.Dispose();

    public ConversationReplica Replica { get; } = new();

    public string? ConversationId { get; private set; }

    public IReadOnlyList<ConversationSummary> History { get; private set; } = [];

    /// <summary>Last refusal from the Core (not an outage); cleared by the next success or by <see cref="Discard"/>.</summary>
    public string? LastError { get; private set; }

    /// <summary>Shows the cached conversation immediately, before any network call.</summary>
    public void LoadCache()
    {
        if (store.Load() is not { } s)
        {
            return;
        }

        ConversationId = s.ConversationId;
        Replica.Merge(s.Turns);
        foreach (var m in s.Outbox)
        {
            Replica.Requeue(m);
        }
    }

    /// <summary>Adopts the newest non-archived conversation (or creates the first one), syncs turns and sends anything waiting.</summary>
    public async Task StartAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            await GuardAsync(async () =>
            {
                await LoadHistoryCoreAsync(ct).ConfigureAwait(false);
                if (ConversationId is null)
                {
                    ConversationId = History.FirstOrDefault(c => !c.Archived)?.Id
                        ?? await backend.CreateConversationAsync("Nuova conversazione", ct).ConfigureAwait(false);
                }

                await SyncCoreAsync(ct).ConfigureAwait(false);
                await FlushCoreAsync(ct).ConfigureAwait(false);
            }).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Queues a message and tries to send it. It is never dropped: if the Core is unreachable it stays in the outbox.</summary>
    public async Task<bool> SendAsync(string text, CancellationToken ct = default)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            return false;
        }

        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            Replica.Enqueue(text.Trim(), makeId);
            Persist();
            await GuardAsync(() => FlushCoreAsync(ct)).ConfigureAwait(false);
            return true;
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Retry after reconnecting (also the periodic refresh): sends the outbox, then pulls turns added elsewhere.</summary>
    public async Task RefreshAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            await GuardAsync(async () =>
            {
                await FlushCoreAsync(ct).ConfigureAwait(false);
                await SyncCoreAsync(ct).ConfigureAwait(false);
            }).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task RefreshHistoryAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            await GuardAsync(() => LoadHistoryCoreAsync(ct)).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Switches conversation. Refused while messages are unsent, because they belong to the current one.</summary>
    public async Task<bool> OpenAsync(string conversationId, CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (Replica.Outbox.Count > 0)
            {
                return false;
            }

            ConversationId = conversationId;
            Replica.ClearTurns();
            Persist();
            await GuardAsync(() => SyncCoreAsync(ct)).ConfigureAwait(false);
            return true;
        }
        finally
        {
            _gate.Release();
        }
    }

    public async Task<bool> NewConversationAsync(CancellationToken ct = default)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (Replica.Outbox.Count > 0)
            {
                return false;
            }

            var ok = false;
            await GuardAsync(async () =>
            {
                ConversationId = await backend.CreateConversationAsync("Nuova conversazione", ct).ConfigureAwait(false);
                Replica.ClearTurns();
                Persist();
                await LoadHistoryCoreAsync(ct).ConfigureAwait(false);
                ok = true;
            }).ConfigureAwait(false);
            return ok;
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Gives up on an unsent message (the owner's choice after a refusal).</summary>
    public void Discard(string clientTurnId)
    {
        Replica.Acknowledged(clientTurnId);
        LastError = null;
        Persist();
    }

    private async Task GuardAsync(Func<Task> action)
    {
        try
        {
            await action().ConfigureAwait(false);
        }
        catch (ChatUnavailableException)
        {
            link.Failed(_now());
        }
        catch (ChatRejectedException e)
        {
            LastError = e.Message;
        }
    }

    private async Task LoadHistoryCoreAsync(CancellationToken ct)
    {
        History = await backend.ListConversationsAsync(ct).ConfigureAwait(false);
        link.Confirmed(_now());
    }

    private async Task SyncCoreAsync(CancellationToken ct)
    {
        if (ConversationId is not { } id)
        {
            return;
        }

        await PullAsync(id, Replica.Cursor, ct).ConfigureAwait(false);
        if (Replica.HasGap)
        {
            Replica.ClearTurns();
            await PullAsync(id, 0, ct).ConfigureAwait(false);
        }

        link.Confirmed(_now());
        Persist();
    }

    private async Task PullAsync(string id, ulong after, CancellationToken ct)
    {
        while (true)
        {
            var page = await backend.TurnsAsync(id, after, PageSize, ct).ConfigureAwait(false);
            Replica.Merge(page);
            if (page.Count < PageSize)
            {
                return;
            }

            after = page.Max(t => t.Seq);
        }
    }

    private async Task FlushCoreAsync(CancellationToken ct)
    {
        if (ConversationId is null)
        {
            ConversationId = (await backend.ListConversationsAsync(ct).ConfigureAwait(false)).FirstOrDefault(c => !c.Archived)?.Id
                ?? await backend.CreateConversationAsync("Nuova conversazione", ct).ConfigureAwait(false);
        }

        foreach (var m in Replica.Outbox.ToList())
        {
            var r = await backend.AskAsync(ConversationId, m.ClientTurnId, m.Text, ct).ConfigureAwait(false);
            Replica.Merge([r.User, r.Assistant]);
            Replica.Acknowledged(m.ClientTurnId);
            LastError = null;
            link.Confirmed(_now());
            Persist();
        }
    }

    private void Persist() => store.Save(new ReplicaSnapshot(ConversationId, Replica.Turns, [.. Replica.Outbox]));
}
