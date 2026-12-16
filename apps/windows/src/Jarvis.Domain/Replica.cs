namespace Jarvis.Domain;

public sealed record Turn(string Id, ulong Seq, string Role, string Content, string Status);

/// <summary>A typed message the Core has not acknowledged. Its id is created once and reused for every retry, so a reconnect cannot create a second turn.</summary>
public sealed record PendingMessage(string ClientTurnId, string Text);

/// <summary>Local read-only copy of one conversation (offline cache) plus the outbox of unsent messages.</summary>
public sealed class ConversationReplica
{
    private readonly SortedDictionary<ulong, Turn> _turns = [];
    private readonly List<PendingMessage> _outbox = [];

    public IReadOnlyList<Turn> Turns => [.. _turns.Values];

    public IReadOnlyList<PendingMessage> Outbox => _outbox;

    public ulong Cursor => _turns.Count == 0 ? 0 : _turns.Keys.Max();

    public PendingMessage Enqueue(string text, Func<string>? makeId = null)
    {
        var m = new PendingMessage((makeId ?? (() => Guid.NewGuid().ToString()))(), text);
        _outbox.Add(m);
        return m;
    }

    /// <summary>Idempotent: replays, overlaps and out-of-order pages leave exactly one copy of each seq, ordered.</summary>
    public void Merge(IEnumerable<Turn> incoming)
    {
        ArgumentNullException.ThrowIfNull(incoming);
        foreach (var t in incoming)
        {
            _turns[t.Seq] = t;
        }
    }

    /// <summary>Puts a previously persisted unsent message back, keeping its original id so a retry stays idempotent.</summary>
    public void Requeue(PendingMessage message)
    {
        ArgumentNullException.ThrowIfNull(message);
        if (_outbox.TrueForAll(m => m.ClientTurnId != message.ClientTurnId))
        {
            _outbox.Add(message);
        }
    }

    /// <summary>Forgets the cached turns (the outbox is kept separately by the caller).</summary>
    public void ClearTurns() => _turns.Clear();

    public void Acknowledged(string clientTurnId) => _outbox.RemoveAll(m => m.ClientTurnId == clientTurnId);

    /// <summary>True when turns are missing (a gap needs a resync from the cursor).</summary>
    public bool HasGap
    {
        get
        {
            ulong expected = 1;
            foreach (var seq in _turns.Keys)
            {
                if (seq != expected)
                {
                    return true;
                }

                expected++;
            }

            return false;
        }
    }
}
