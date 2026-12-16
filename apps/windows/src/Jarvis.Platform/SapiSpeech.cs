using System.Speech.Synthesis;
using Jarvis.Domain;
using NAudio.Wave;

namespace Jarvis.Platform;

public sealed class NoVoiceException(string language) : Exception($"nessuna voce installata per la lingua «{language}»");

/// <summary>Mono float samples of one synthesized sentence and the voice that produced them.</summary>
public sealed record SynthesizedAudio(float[] Samples, int SampleRate, string Voice);

/// <summary>Offline Windows (SAPI) speech: the emergency fallback of the speech chain. Voices are whatever is installed (here Italian and US English); the voice used is always reported, never claimed to be anything else. English prefers a British voice when one is installed.</summary>
public sealed class SapiSpeech : IDisposable
{
    private readonly SpeechSynthesizer _synth = new();

    // The culture-less overload lists every installed voice, which is what both members need.
#pragma warning disable CA1304
    private List<(string Name, System.Globalization.CultureInfo Culture)> Voices => [.. _synth.GetInstalledVoices()
        .Where(v => v.Enabled && v.VoiceInfo?.Name is not null && v.VoiceInfo.Culture is not null)
        .Select(v => (v.VoiceInfo!.Name!, v.VoiceInfo.Culture!))];
#pragma warning restore CA1304

    public IReadOnlyList<string> InstalledVoices => [.. Voices.Select(v => $"{v.Name} ({v.Culture})")];

    /// <summary>Synthesizes without playing anything. Language is "it" or "en".</summary>
    public SynthesizedAudio Render(string text, string language)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(text);
        var voices = Voices.Where(v => v.Culture.TwoLetterISOLanguageName == language).ToList();
        var voice = (language == "en" ? voices.OrderByDescending(v => v.Culture.Name == "en-GB" ? 1 : 0).ThenBy(v => v.Name) : voices.OrderBy(v => v.Name)).ToList();
        if (voice.Count == 0)
        {
            throw new NoVoiceException(language);
        }

        _synth.SelectVoice(voice[0].Name);
        using var ms = new MemoryStream();
        _synth.SetOutputToWaveStream(ms);
        _synth.Speak(text);
        _synth.SetOutputToNull();
        ms.Position = 0;
        using var reader = new WaveFileReader(ms);
        var provider = reader.ToSampleProvider();
        var samples = new List<float>();
        var buf = new float[4096];
        int n;
        while ((n = provider.Read(buf, 0, buf.Length)) > 0)
        {
            for (var i = 0; i < n; i += reader.WaveFormat.Channels)
            {
                float sum = 0;
                for (var c = 0; c < reader.WaveFormat.Channels; c++)
                {
                    sum += buf[i + c];
                }

                samples.Add(sum / reader.WaveFormat.Channels);
            }
        }

        return new SynthesizedAudio([.. samples], reader.WaveFormat.SampleRate, voice[0].Name);
    }

    public void Dispose() => _synth.Dispose();
}
