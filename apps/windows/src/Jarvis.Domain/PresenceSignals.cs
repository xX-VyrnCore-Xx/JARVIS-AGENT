namespace Jarvis.Domain;

/// <summary>Builds the presence inputs only from signals the Core really reported. Fields with no real source on this client yet (microphone, speech playback, security alert, Core phase) stay at their neutral value: the core never "thinks" or "speaks" without evidence.</summary>
public static class PresenceSignals
{
    public static PresenceInputs From(LinkKind link, DashboardFacts? facts, bool micCapturing = false, bool speechPlaying = false)
    {
        var inputs = new PresenceInputs { Link = link, MicCapturing = micCapturing, SpeechPlaying = speechPlaying };
        if (facts is null)
        {
            return inputs;
        }

        return inputs with
        {
            AnyDependencyFailed = !facts.Engine.DatabaseOk,
            AwaitingApproval = facts.PendingApprovals > 0,
            ModelRequestInFlight = facts.Inference.InFlight > 0,
        };
    }
}
