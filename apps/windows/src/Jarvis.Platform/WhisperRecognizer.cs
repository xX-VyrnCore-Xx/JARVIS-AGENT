using Jarvis.Domain;
using Whisper.net;

namespace Jarvis.Platform;

/// <summary>Local Whisper (whisper.cpp through Whisper.net) over a model file the owner downloaded and that matches the registry hash. No audio leaves the PC. Without the model it says so (<see cref="SpeechUnavailableException"/>); it never returns a made-up transcript.</summary>
public sealed class WhisperRecognizer(string modelPath) : ISpeechRecognizer, IDisposable
{
    private readonly SemaphoreSlim _gate = new(1, 1);
    private WhisperFactory? _factory;

    public async Task<string> TranscribeAsync(float[] samples16k, string language, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(samples16k);
        if (!File.Exists(modelPath))
        {
            throw new SpeechUnavailableException("modello non installato (scaricalo dalle impostazioni vocali)");
        }

        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            _factory ??= Load();
            await using var processor = _factory.CreateBuilder().WithLanguage(language).Build();
            var parts = new List<string>();
            await foreach (var seg in processor.ProcessAsync(samples16k, ct).ConfigureAwait(false))
            {
                parts.Add(seg.Text);
            }

            return string.Join(' ', parts).Trim();
        }
        finally
        {
            _gate.Release();
        }
    }

    public void Dispose()
    {
        _factory?.Dispose();
        _gate.Dispose();
    }

    private WhisperFactory Load()
    {
        try
        {
            return WhisperFactory.FromPath(modelPath);
        }
        catch (Exception e) when (e is DllNotFoundException or InvalidOperationException or EntryPointNotFoundException or IOException)
        {
            throw new SpeechUnavailableException("impossibile caricare il motore Whisper: " + e.Message, e);
        }
    }
}
