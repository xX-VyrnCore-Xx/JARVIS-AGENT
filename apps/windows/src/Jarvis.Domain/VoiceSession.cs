namespace Jarvis.Domain;

/// <summary>Why a microphone could not start; the UI shows the reason, never a silent failure (REQ-WIN-003).</summary>
public sealed record MicStart(bool Ok, string? Reason = null)
{
    public static MicStart Started { get; } = new(true);
}

/// <summary>16 kHz mono float frames from the microphone. Frames exist only in memory.</summary>
public interface IMicrophone
{
    event Action<float[]>? Frame;

    Task<MicStart> StartAsync();

    void Close();
}

/// <summary>The recognizer cannot run (no model installed, runtime missing). Never replaced by an invented transcript.</summary>
public sealed class SpeechUnavailableException(string message, Exception? inner = null) : Exception(message, inner);

public interface ISpeechRecognizer
{
    /// <summary>Local recognition of one utterance (16 kHz mono float). Throws <see cref="SpeechUnavailableException"/> when it cannot run.</summary>
    Task<string> TranscribeAsync(float[] samples16k, string language, CancellationToken ct);
}

public enum VoicePhase { Idle, Listening, Recognizing }

/// <summary>One spoken request at a time: capture until the endpointer says it ended, recognize locally, hand the text on. In wake-word mode only sentences that start with the name are used; the microphone is closed while the caller says it is busy or JARVIS speaks.</summary>
public sealed class VoiceSession(IMicrophone mic, ISpeechRecognizer recognizer, Func<string, Task> onText, string language = "it")
{
    public const int SampleRate = 16_000;

    private readonly WakeController _wake = new();

    public VoicePhase Phase { get; private set; } = VoicePhase.Idle;

    /// <summary>What to tell the owner, or null. Always derived from what actually happened.</summary>
    public string? Status { get; private set; }

    public bool WakeMode { get; private set; }

    public bool AwaitingCommand => _wake.AwaitingCommand;

    public event Action? Changed;

    public void SetWakeMode(bool on)
    {
        WakeMode = on;
        _wake.Reset();
        Status = on ? "In attesa: di' «JARVIS»" : null;
        Changed?.Invoke();
    }

    /// <summary>Listens for one utterance and processes it. Returns false when the microphone could not start.</summary>
    public async Task<bool> ListenOnceAsync(CancellationToken ct = default)
    {
        var tcs = new TaskCompletionSource<(EndpointDecision D, float[] S)>(TaskCreationOptions.RunContinuationsAsynchronously);
        var end = new Endpointer();
        var samples = new List<float>();
        void OnFrame(float[] f)
        {
            if (tcs.Task.IsCompleted)
            {
                return;
            }

            double sum = 0;
            foreach (var x in f)
            {
                sum += (double)x * x;
            }

            var rms = f.Length == 0 ? 0 : Math.Sqrt(sum / f.Length);
            samples.AddRange(f);
            var d = end.Feed(rms, f.Length / (double)SampleRate);
            if (d != EndpointDecision.Listening)
            {
                tcs.TrySetResult((d, [.. samples]));
            }
        }

        mic.Frame += OnFrame;
        try
        {
            var start = await mic.StartAsync().ConfigureAwait(false);
            if (!start.Ok)
            {
                Status = "Microfono non disponibile: " + (start.Reason ?? "motivo sconosciuto");
                Phase = VoicePhase.Idle;
                Changed?.Invoke();
                return false;
            }

            Phase = VoicePhase.Listening;
            Status = WakeMode ? (_wake.AwaitingCommand ? "Ti ascolto…" : "In attesa: di' «JARVIS»") : "Ti ascolto…";
            Changed?.Invoke();
            using var reg = ct.Register(() => tcs.TrySetCanceled(ct));
            var (decision, audio) = await tcs.Task.ConfigureAwait(false);
            mic.Close();
            if (decision == EndpointDecision.GaveUp)
            {
                Phase = VoicePhase.Idle;
                Status = WakeMode ? (_wake.AwaitingCommand ? null : "In attesa: di' «JARVIS»") : "Non ho sentito nulla.";
                _wake.Reset();
                Changed?.Invoke();
                return true;
            }

            Phase = VoicePhase.Recognizing;
            Status = WakeMode ? Status : "Riconosco…";
            Changed?.Invoke();
            await ProcessAsync(audio, ct).ConfigureAwait(false);
            return true;
        }
        finally
        {
            mic.Frame -= OnFrame;
            mic.Close();
            Phase = VoicePhase.Idle;
            Changed?.Invoke();
        }
    }

    /// <summary>Always-listening loop. <paramref name="busy"/> is true while JARVIS speaks or a reply is pending: the microphone stays closed then, so it never hears itself.</summary>
    public async Task RunWakeLoopAsync(Func<bool> busy, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(busy);
        while (WakeMode && !ct.IsCancellationRequested)
        {
            if (busy())
            {
                await Task.Delay(300, ct).ConfigureAwait(false);
                continue;
            }

            if (!await ListenOnceAsync(ct).ConfigureAwait(false))
            {
                var why = Status;
                SetWakeMode(false);
                Status = "Parola di attivazione spenta: " + why;
                Changed?.Invoke();
                return;
            }
        }
    }

    private async Task ProcessAsync(float[] audio, CancellationToken ct)
    {
        string raw;
        try
        {
            raw = await recognizer.TranscribeAsync(audio, language, ct).ConfigureAwait(false);
        }
        catch (SpeechUnavailableException e)
        {
            Status = "Riconoscimento vocale non disponibile: " + e.Message;
            return;
        }

        var text = Transcript.Clean(raw);
        if (text is null)
        {
            Status = WakeMode ? "In attesa: di' «JARVIS»" : "Non ho capito: riprova o scrivi.";
            return;
        }

        if (!WakeMode)
        {
            Status = null;
            await onText(text).ConfigureAwait(false);
            return;
        }

        var d = _wake.OnTranscript(text);
        switch (d.Action)
        {
            case WakeAction.Send:
                Status = null;
                await onText(d.Text!).ConfigureAwait(false);
                break;
            case WakeAction.ArmNext:
                Status = "Dimmi…";
                break;
            default:
                Status = "In attesa: di' «JARVIS»";
                break;
        }
    }
}
