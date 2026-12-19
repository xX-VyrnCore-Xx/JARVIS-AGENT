using Jarvis.Domain;
using Jarvis.Platform;
using NAudio.Wave;

namespace Jarvis.Platform.Tests;

/// <summary>TEST DOUBLE ONLY: an output device that pulls samples like a sound card would, but plays nothing.</summary>
internal sealed class PullingDevice : IPlaybackDevice
{
    private readonly CancellationTokenSource _cts = new();
    private Task? _t;
    public long Pulled;

    public void Start(ISampleProvider provider)
    {
        _t = Task.Run(() =>
        {
            var buf = new float[AudioPlayer.OutputRate / 20];
            while (!_cts.IsCancellationRequested)
            {
                Pulled += provider.Read(buf, 0, buf.Length);
                Thread.Sleep(50);
            }
        });
    }

    public void Dispose()
    {
        _cts.Cancel();
        _t?.Wait(1000);
    }
}

/// <summary>Runs only where both an Italian and an English Windows voice are installed; otherwise it is reported as skipped, not passed.</summary>
public sealed class SapiVoicesFactAttribute : FactAttribute
{
    public SapiVoicesFactAttribute()
    {
        using var s = new SapiSpeech();
        var v = s.InstalledVoices;
        if (!v.Any(x => x.Contains("(it-", StringComparison.Ordinal)) || !v.Any(x => x.Contains("(en-", StringComparison.Ordinal)))
        {
            Skip = "needs an installed Italian and English Windows voice";
        }
    }
}

public class PlatformTests
{
    private static double Rms(float[] s) => Math.Sqrt(s.Sum(x => (double)x * x) / Math.Max(1, s.Length));

    [Fact]
    public void The_resampler_keeps_a_tone_and_the_length_ratio_across_chunk_boundaries()
    {
        var r = new Resampler(48_000, 16_000);
        var sine = Enumerable.Range(0, 48_000).Select(i => (float)Math.Sin(2 * Math.PI * 440 * i / 48_000)).ToArray();
        var outp = new List<float>();
        for (var i = 0; i < sine.Length; i += 1000)
        {
            outp.AddRange(r.Process(sine.AsSpan(i, Math.Min(1000, sine.Length - i))));
        }

        Assert.InRange(outp.Count, 15_990, 16_000);
        Assert.InRange(Rms([.. outp]), 0.6, 0.72); // a sine has RMS 0.707
        var crossings = 0;
        for (var i = 1; i < outp.Count; i++)
        {
            if (outp[i - 1] < 0 && outp[i] >= 0)
            {
                crossings++;
            }
        }

        Assert.InRange(crossings, 435, 445); // 440 Hz for one second
    }

    [SapiVoicesFact]
    public void Offline_speech_renders_italian_and_english_with_the_voice_it_really_used()
    {
        using var s = new SapiSpeech();
        var it = s.Render("Sono le dieci e mezza.", "it");
        Assert.True(it.Samples.Length > it.SampleRate / 2, "a sentence lasts more than half a second");
        Assert.True(Rms(it.Samples) > 0.01);
        Assert.Contains("it", s.InstalledVoices.Single(v => v.StartsWith(it.Voice, StringComparison.Ordinal)), StringComparison.OrdinalIgnoreCase);
        var en = s.Render("The meeting starts at ten.", "en");
        Assert.True(Rms(en.Samples) > 0.01);
        Assert.NotEqual(it.Voice, en.Voice);
        Assert.Throws<NoVoiceException>(() => s.Render("Hallo", "de"));
        Assert.Throws<ArgumentException>(() => s.Render("  ", "it"));
    }

    [Fact]
    public async Task The_player_reports_level_only_while_chunks_are_really_pulled_and_stops_on_barge_in()
    {
        using var device = new PullingDevice();
        using var player = new AudioPlayer(() => device);
        Assert.Equal(0, player.Level);
        Assert.False(player.Speaking);
        var tone = new float[AudioPlayer.OutputRate * 10];
        for (var i = 0; i < tone.Length; i++)
        {
            tone[i] = (float)(0.4 * Math.Sin(2 * Math.PI * 300 * i / AudioPlayer.OutputRate));
        }

        Assert.True(player.Enqueue(new SynthesizedAudio(tone, AudioPlayer.OutputRate, "test")));
        await Task.Delay(400);
        Assert.True(player.Speaking);
        Assert.InRange(player.Level, 0.2, 0.35);

        var heard = player.BargeIn();
        Assert.InRange(heard, 1, tone.Length - 1);
        Assert.Equal(0, player.Level);
        Assert.Equal(1, player.Generation);
        await Task.Delay(200);
        Assert.False(player.Speaking);
        Assert.Equal(0, player.Level);
    }

    [Fact]
    public async Task Playback_ends_by_itself_and_the_level_returns_to_zero()
    {
        using var device = new PullingDevice();
        using var player = new AudioPlayer(() => device);
        player.Enqueue(new SynthesizedAudio(Enumerable.Repeat(0.3f, AudioPlayer.OutputRate / 4).ToArray(), AudioPlayer.OutputRate, "t"));
        await Task.Delay(1000);
        Assert.False(player.Speaking);
        Assert.Equal(0, player.Level);
    }

    [Fact]
    public async Task Without_a_model_the_recognizer_says_so_instead_of_inventing_text()
    {
        using var r = new WhisperRecognizer(Path.Combine(Path.GetTempPath(), "does-not-exist-" + Guid.NewGuid().ToString("N") + ".bin"));
        var e = await Assert.ThrowsAsync<SpeechUnavailableException>(() => r.TranscribeAsync(new float[16000], "it", default));
        Assert.Contains("modello non installato", e.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void Microphone_privacy_state_maps_to_an_explicit_reason_when_blocked()
    {
        Assert.NotNull(MicrophoneAccessCheck.Explain(MicAccess.DeniedByUser));
        Assert.NotNull(MicrophoneAccessCheck.Explain(MicAccess.DeniedForDesktopApps));
        Assert.Null(MicrophoneAccessCheck.Explain(MicAccess.Allowed));
        Assert.True(Enum.IsDefined(MicrophoneAccessCheck.Check()));
    }

    [Fact]
    public async Task Real_microphone_capture_delivers_16k_frames_and_closes_when_asked_only_when_opted_in()
    {
        if (Environment.GetEnvironmentVariable("JARVIS_TEST_MIC") != "1")
        {
            return; // opt-in: opens the real microphone for two seconds; audio is measured in memory and discarded
        }

        using var mic = new WasapiMicrophone();
        var samples = 0;
        double peak = 0;
        mic.Frame += f =>
        {
            Interlocked.Add(ref samples, f.Length);
            peak = Math.Max(peak, f.Max(Math.Abs));
        };
        var start = await mic.StartAsync();
        Assert.True(start.Ok, start.Reason);
        await Task.Delay(2000);
        mic.Close();
        var after = samples;
        await Task.Delay(300);
        Assert.InRange(after, 28_000, 36_000); // ~2 s at 16 kHz
        Assert.Equal(after, samples); // nothing arrives after Close
        Console.WriteLine($"mic peak amplitude over 2 s: {peak:F4}");
    }
}

public class SessionAndHelloTests
{
    [Fact]
    public void The_desktop_probe_describes_this_interactive_session_and_allows_automation_only_for_the_agent()
    {
        var facts = DesktopSessionProbe.Read();
        Console.WriteLine($"session={facts.SessionId} state={facts.Connect} inputDesktop={facts.InputDesktopAccessible}");
        Assert.NotEqual(0u, facts.SessionId); // a test run from a user's desktop is never Session 0
        Assert.True(facts.Connect is SessionConnectState.Active or SessionConnectState.Connected);
        Assert.True(facts.InputDesktopAccessible);
        Assert.True(WorkerAvailability.ForDesktopAutomation(WorkerRole.InteractiveAgent, facts).Available);
        Assert.False(WorkerAvailability.ForDesktopAutomation(WorkerRole.Service, facts).Available);
    }

    [Fact]
    public async Task Windows_Hello_availability_is_reported_as_the_OS_states_it_without_showing_a_prompt()
    {
        var r = await new HelloVerifier(() => IntPtr.Zero).CheckAvailabilityAsync();
        Console.WriteLine($"hello: {r.Outcome} {r.Reason}");
        Assert.True(r.Outcome is VerifyOutcome.Verified or VerifyOutcome.Unavailable);
        Assert.Equal(r.Outcome == VerifyOutcome.Unavailable, r.Reason is not null);
    }

    [Fact]
    public void XttsSettingsNeedATokenAndARealPort()
    {
        Assert.NotNull(XttsSpeech.Parse("{\"token\":\"abc\",\"port\":9000}"));
        Assert.NotNull(XttsSpeech.Parse("{\"token\":\"abc\"}"));
        Assert.Null(XttsSpeech.Parse("{\"token\":\"\"}"));
        Assert.Null(XttsSpeech.Parse("{\"token\":\"abc\",\"port\":80}"));
        Assert.Null(XttsSpeech.Parse("not json"));
    }
}
