namespace Jarvis.Domain;

/// <summary>What the user is told about the Core link. Online only follows a confirmed, fresh Ready answer (REQ-UX-004).</summary>
public enum LinkKind { Connecting, Online, Stale, Offline }

/// <summary>Pure state machine for the Core link; time is injected so it is deterministic under test. Mirrors the macOS ConnectionModel.</summary>
public sealed class ConnectionModel
{
    private DateTimeOffset? _lastConfirmed;

    public ConnectionModel(TimeSpan? staleAfter = null, TimeSpan? offlineAfter = null)
    {
        StaleAfter = staleAfter ?? TimeSpan.FromSeconds(10);
        OfflineAfter = offlineAfter ?? TimeSpan.FromSeconds(30);
        if (StaleAfter <= TimeSpan.Zero || OfflineAfter <= StaleAfter)
        {
            throw new ArgumentException("0 < staleAfter < offlineAfter is required");
        }
    }

    public TimeSpan StaleAfter { get; }

    public TimeSpan OfflineAfter { get; }

    public LinkKind State { get; private set; } = LinkKind.Connecting;

    public DateTimeOffset? Since { get; private set; }

    /// <summary>Whether the UI may enable actions that change state. Offline and stale views are read-only.</summary>
    public bool AllowsCommands => State == LinkKind.Online;

    public void Confirmed(DateTimeOffset now)
    {
        _lastConfirmed = now;
        State = LinkKind.Online;
        Since = now;
    }

    public void Failed(DateTimeOffset now)
    {
        if (State == LinkKind.Offline)
        {
            return;
        }

        State = LinkKind.Offline;
        Since = now;
    }

    public void Tick(DateTimeOffset now)
    {
        if (_lastConfirmed is not { } last || State == LinkKind.Offline)
        {
            return;
        }

        var age = now - last;
        if (age >= OfflineAfter)
        {
            State = LinkKind.Offline;
            Since = last + OfflineAfter;
        }
        else if (age >= StaleAfter && State != LinkKind.Stale)
        {
            State = LinkKind.Stale;
            Since = last + StaleAfter;
        }
    }
}
