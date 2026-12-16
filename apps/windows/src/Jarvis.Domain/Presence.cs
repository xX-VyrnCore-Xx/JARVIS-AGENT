namespace Jarvis.Domain;

public enum CorePhase { Initializing, Ready, SafeMode, Maintenance, Recovering, Suspended, ShuttingDown, Stopped, Unknown }

public enum CoreVisualState { Standby, Listening, Thinking, Speaking, Executing, AwaitingApproval, Degraded, Suspended, SecurityAlert, Error, Offline }

/// <summary>Everything the presence layer may look at; each field must come from a real signal, never from a script.</summary>
public sealed record PresenceInputs
{
    public LinkKind Link { get; init; } = LinkKind.Connecting;

    public CorePhase Phase { get; init; } = CorePhase.Unknown;

    public bool WorkloadActive { get; init; }

    public bool AnyDependencyFailed { get; init; }

    public bool AnyDependencyDegraded { get; init; }

    public bool SecurityAlert { get; init; }

    public bool MicCapturing { get; init; }

    public bool ModelRequestInFlight { get; init; }

    public bool SpeechPlaying { get; init; }

    public bool AwaitingApproval { get; init; }
}

public static class Presence
{
    /// <summary>Strict priority: an unreachable Core is Offline whatever else is claimed; failures outrank activity.</summary>
    public static CoreVisualState Derive(PresenceInputs i)
    {
        ArgumentNullException.ThrowIfNull(i);
        if (i.Link is LinkKind.Offline or LinkKind.Connecting)
        {
            return CoreVisualState.Offline;
        }

        if (i.SecurityAlert)
        {
            return CoreVisualState.SecurityAlert;
        }

        if (i.AnyDependencyFailed || i.Phase == CorePhase.Stopped)
        {
            return CoreVisualState.Error;
        }

        if (i.Phase == CorePhase.Suspended)
        {
            return CoreVisualState.Suspended;
        }

        if (i.AwaitingApproval)
        {
            return CoreVisualState.AwaitingApproval;
        }

        if (i.SpeechPlaying)
        {
            return CoreVisualState.Speaking;
        }

        if (i.MicCapturing)
        {
            return CoreVisualState.Listening;
        }

        if (i.ModelRequestInFlight)
        {
            return CoreVisualState.Thinking;
        }

        if (i.WorkloadActive)
        {
            return CoreVisualState.Executing;
        }

        if (i.AnyDependencyDegraded || i.Phase is CorePhase.SafeMode or CorePhase.Recovering)
        {
            return CoreVisualState.Degraded;
        }

        return CoreVisualState.Standby;
    }
}
