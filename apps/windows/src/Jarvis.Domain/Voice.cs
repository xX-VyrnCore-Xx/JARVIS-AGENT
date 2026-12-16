using System.Text.RegularExpressions;

namespace Jarvis.Domain;

public enum EndpointDecision { Listening, Finished, GaveUp, TooLong }

/// <summary>Decides when a spoken request has ended (REQ-VOICE-102). Pure: it sees only loudness and duration of audio slices.</summary>
public sealed class Endpointer(double speechThreshold = 0.02, double trailingSilence = 1.1, double waitForSpeech = 8, double maxLength = 30)
{
    private double _silence;
    private double? _noiseFloor;

    public bool HeardSpeech { get; private set; }

    public double Elapsed { get; private set; }

    /// <summary>The room's own noise, measured on the first slices, raises the bar so a fan is not taken for speech.</summary>
    public EndpointDecision Feed(double rms, double seconds)
    {
        Elapsed += seconds;
        if (Elapsed <= 0.3)
        {
            _noiseFloor = Math.Max(_noiseFloor ?? 0, rms);
        }

        var bar = Math.Max(speechThreshold, (_noiseFloor ?? 0) * 3);
        if (rms >= bar)
        {
            HeardSpeech = true;
            _silence = 0;
        }
        else if (HeardSpeech)
        {
            _silence += seconds;
        }

        if (Elapsed >= maxLength)
        {
            return EndpointDecision.TooLong;
        }

        if (HeardSpeech && _silence >= trailingSilence)
        {
            return EndpointDecision.Finished;
        }

        if (!HeardSpeech && Elapsed >= waitForSpeech)
        {
            return EndpointDecision.GaveUp;
        }

        return EndpointDecision.Listening;
    }
}

public static partial class Transcript
{
    [GeneratedRegex(@"\[[^\]]*\]|\([^)]*\)")]
    private static partial Regex Markers();

    /// <summary>Removes bracketed non-speech markers (Whisper's [BLANK_AUDIO]); null when nothing a person said remains.</summary>
    public static string? Clean(string raw)
    {
        ArgumentNullException.ThrowIfNull(raw);
        var t = string.Join(' ', Markers().Replace(raw, " ").Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        return t.Any(char.IsLetter) ? t : null;
    }
}

/// <summary>Audio chunks belong to a generation; a barge-in starts a new one and stale chunks are refused, so old speech never plays (REQ-VOC-003).</summary>
public sealed class PlaybackGate
{
    public sealed record Chunk(int Generation, int Samples, double Rms);

    private readonly Queue<Chunk> _queue = new();

    public int Generation { get; private set; }

    public bool Playing { get; private set; }

    public bool Muted { get; private set; }

    public double Amplitude { get; private set; }

    public int PlayedSamples { get; private set; }

    public int Refused { get; private set; }

    public int Queued => _queue.Count;

    /// <summary>True only while something is audibly playing.</summary>
    public bool Speaking => Playing && !Muted;

    public void SetMuted(bool muted)
    {
        Muted = muted;
        if (muted)
        {
            Amplitude = 0;
        }
    }

    public bool Enqueue(Chunk c)
    {
        ArgumentNullException.ThrowIfNull(c);
        if (c.Generation != Generation)
        {
            Refused++;
            return false;
        }

        _queue.Enqueue(c);
        return true;
    }

    public Chunk? PlayNext()
    {
        if (Muted || _queue.Count == 0)
        {
            Playing = false;
            Amplitude = 0;
            return null;
        }

        var c = _queue.Dequeue();
        Playing = true;
        Amplitude = Math.Clamp(c.Rms, 0, 1);
        PlayedSamples += c.Samples;
        return c;
    }

    public void Finish()
    {
        Playing = false;
        Amplitude = 0;
    }

    /// <summary>Stops at once, drops the queue, invalidates the old generation; returns the samples actually played.</summary>
    public int BargeIn()
    {
        var heard = PlayedSamples;
        Generation++;
        _queue.Clear();
        Playing = false;
        Amplitude = 0;
        PlayedSamples = 0;
        return heard;
    }
}
