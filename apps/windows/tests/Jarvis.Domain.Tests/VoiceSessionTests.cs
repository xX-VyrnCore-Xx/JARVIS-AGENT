using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

/// <summary>TEST DOUBLE ONLY: a microphone that plays a scripted list of frames when started.</summary>
internal sealed class ScriptedMic(Func<IEnumerable<float[]>> script, bool ok = true) : IMicrophone
{
    public int Starts;
    public int Stops;
    public bool Open;

    public event Action<float[]>? Frame;

    public Task<MicStart> StartAsync()
    {
        Starts++;
        if (!ok)
        {
            return Task.FromResult(new MicStart(false, "permesso negato"));
        }

        Open = true;
        _ = Task.Run(() =>
        {
            foreach (var f in script())
            {
                if (!Open)
                {
                    return;
                }

                Frame?.Invoke(f);
            }
        });
        return Task.FromResult(MicStart.Started);
    }

    public void Close()
    {
        if (Open)
        {
            Stops++;
        }

        Open = false;
    }
}

/// <summary>TEST DOUBLE ONLY: returns a canned transcript, or fails as an engine without a model does.</summary>
internal sealed class CannedStt(string text, bool unavailable = false) : ISpeechRecognizer
{
    public int Calls;
    public int LastSamples;

    public Task<string> TranscribeAsync(float[] samples16k, string language, CancellationToken ct)
    {
        Calls++;
        LastSamples = samples16k.Length;
        return unavailable ? throw new SpeechUnavailableException("modello non installato") : Task.FromResult(text);
    }
}

public class VoiceSessionTests
{
    private static float[] Frame(float amp) => [.. Enumerable.Repeat(amp, 1600)]; // 0.1 s at 16 kHz

    private static IEnumerable<float[]> Utterance()
    {
        for (var i = 0; i < 4; i++)
        {
            yield return Frame(0.001f); // room noise first
        }

        for (var i = 0; i < 8; i++)
        {
            yield return Frame(0.3f); // speech
        }

        for (var i = 0; i < 14; i++)
        {
            yield return Frame(0.001f); // trailing silence > 1.1 s
        }
    }

    [Fact]
    public async Task One_utterance_is_captured_recognized_and_handed_on_with_the_mic_closed_afterwards()
    {
        var mic = new ScriptedMic(Utterance);
        var stt = new CannedStt("che ore sono");
        string? got = null;
        var s = new VoiceSession(mic, stt, t =>
        {
            got = t;
            return Task.CompletedTask;
        });
        Assert.True(await s.ListenOnceAsync());
        Assert.Equal("che ore sono", got);
        Assert.Equal(1, stt.Calls);
        Assert.True(stt.LastSamples >= 12 * 1600);
        Assert.False(mic.Open);
        Assert.Equal(VoicePhase.Idle, s.Phase);
        Assert.Null(s.Status);
    }

    [Fact]
    public async Task A_denied_microphone_is_an_explicit_state_and_nothing_is_recognized()
    {
        var stt = new CannedStt("x");
        var s = new VoiceSession(new ScriptedMic(Utterance, ok: false), stt, _ => Task.CompletedTask);
        Assert.False(await s.ListenOnceAsync());
        Assert.Equal("Microfono non disponibile: permesso negato", s.Status);
        Assert.Equal(0, stt.Calls);
    }

    [Fact]
    public async Task Silence_gives_up_and_never_invents_a_transcript()
    {
        var mic = new ScriptedMic(() => Enumerable.Range(0, 90).Select(_ => Frame(0.001f)));
        var stt = new CannedStt("fantasma");
        var sent = false;
        var s = new VoiceSession(mic, stt, _ =>
        {
            sent = true;
            return Task.CompletedTask;
        });
        Assert.True(await s.ListenOnceAsync());
        Assert.False(sent);
        Assert.Equal(0, stt.Calls);
        Assert.Equal("Non ho sentito nulla.", s.Status);
    }

    [Fact]
    public async Task Without_a_model_the_owner_is_told_and_nothing_is_sent()
    {
        var sent = false;
        var s = new VoiceSession(new ScriptedMic(Utterance), new CannedStt("x", unavailable: true), _ =>
        {
            sent = true;
            return Task.CompletedTask;
        });
        await s.ListenOnceAsync();
        Assert.False(sent);
        Assert.Equal("Riconoscimento vocale non disponibile: modello non installato", s.Status);
    }

    [Fact]
    public async Task Wake_mode_drops_speech_without_the_name_and_sends_the_command_after_it()
    {
        var sent = new List<string>();
        var stt = new CannedStt("stasera si mangia tardi");
        var s = new VoiceSession(new ScriptedMic(Utterance), stt, t =>
        {
            sent.Add(t);
            return Task.CompletedTask;
        });
        s.SetWakeMode(true);
        await s.ListenOnceAsync();
        Assert.Empty(sent);

        var s2 = new VoiceSession(new ScriptedMic(Utterance), new CannedStt("Jarvis leggi le mail"), t =>
        {
            sent.Add(t);
            return Task.CompletedTask;
        });
        s2.SetWakeMode(true);
        await s2.ListenOnceAsync();
        Assert.Equal(["leggi le mail"], sent);
    }

    [Fact]
    public async Task A_bare_name_arms_the_next_utterance_as_the_command()
    {
        var sent = new List<string>();
        var answers = new Queue<string>(["Jarvis", "che tempo fa"]);
        var stt = new SequenceStt(answers);
        var s = new VoiceSession(new ScriptedMic(Utterance), stt, t =>
        {
            sent.Add(t);
            return Task.CompletedTask;
        });
        s.SetWakeMode(true);
        await s.ListenOnceAsync();
        Assert.True(s.AwaitingCommand);
        Assert.Equal("Dimmi…", s.Status);
        Assert.Empty(sent);
        await s.ListenOnceAsync();
        Assert.Equal(["che tempo fa"], sent);
    }

    [Fact]
    public async Task The_wake_loop_keeps_the_mic_closed_while_busy_and_stops_when_the_mic_fails()
    {
        var mic = new ScriptedMic(Utterance);
        var s = new VoiceSession(mic, new CannedStt("niente nome"), _ => Task.CompletedTask);
        s.SetWakeMode(true);
        using var cts = new CancellationTokenSource(TimeSpan.FromMilliseconds(900));
        try
        {
            await s.RunWakeLoopAsync(() => true, cts.Token); // ends by cancellation, either as an exception or by returning
        }
        catch (OperationCanceledException)
        {
        }

        Assert.Equal(0, mic.Starts);

        var bad = new ScriptedMic(Utterance, ok: false);
        var s2 = new VoiceSession(bad, new CannedStt("x"), _ => Task.CompletedTask);
        s2.SetWakeMode(true);
        await s2.RunWakeLoopAsync(() => false, CancellationToken.None);
        Assert.False(s2.WakeMode);
        Assert.Contains("permesso negato", s2.Status, StringComparison.Ordinal);
    }

    private sealed class SequenceStt(Queue<string> answers) : ISpeechRecognizer
    {
        public Task<string> TranscribeAsync(float[] samples16k, string language, CancellationToken ct) => Task.FromResult(answers.Dequeue());
    }
}
