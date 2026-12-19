using System.Text.Json;
using Jarvis.Domain;
using Jarvis.Platform;
using Microsoft.UI.Dispatching;

namespace Jarvis.App;

/// <summary>Owner-chosen voice settings, kept next to the other local state.</summary>
public sealed record VoiceSettings(bool WakeWord, bool SpeakReplies, string? ModelId)
{
    public static VoiceSettings Load(string path)
    {
        try
        {
            return JsonSerializer.Deserialize<VoiceSettings>(File.ReadAllText(path)) ?? new(false, false, null);
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException)
        {
            return new(false, false, null);
        }
    }

    public void Save(string path)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, JsonSerializer.Serialize(this));
    }
}

/// <summary>Wires the real microphone, local recognizer, offline speech and WASAPI output to <see cref="VoiceSession"/>. Everything it reports comes from what these components actually did.</summary>
public sealed class VoiceController : IDisposable
{
    private readonly DispatcherQueue _ui;
    private readonly string _settingsPath;
    private readonly Func<string, Task> _send;
    private readonly WasapiMicrophone _mic = new();
    private readonly AudioPlayer _player = new();
    private readonly SapiSpeech _speech = new();
    private readonly XttsSpeech? _xtts = XttsSpeech.Load(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Jarvis"));
    private readonly CancellationTokenSource _life = new();
    private WhisperRecognizer? _stt;
    private VoiceSession? _session;
    private bool _busyReply;
    private int _speakGeneration;

    public VoiceController(DispatcherQueue ui, string dataDir, Func<string, Task> send)
    {
        _ui = ui;
        _send = send;
        ModelsDir = Path.Combine(dataDir, "models");
        _settingsPath = Path.Combine(dataDir, "voice.json");
        Settings = VoiceSettings.Load(_settingsPath);
    }

    public string ModelsDir { get; }

    public VoiceSettings Settings { get; private set; }

    public event Action? Changed;

    public bool Capturing => _session?.Phase == VoicePhase.Listening;

    public bool Speaking => _player.Speaking;

    public double Level => _player.Level;

    public string? Status => _session?.Status ?? _note;

    public bool WakeMode => _session?.WakeMode ?? false;

    private string? _note;

    /// <summary>The model file for the current choice, only when it is installed and its hash was verified.</summary>
    public async Task<bool> UseInstalledModelAsync(string? id)
    {
        var model = id is null ? null : SpeechModelRegistry.Find(id);
        if (model is null || !await ModelDownloader.IsInstalledAsync(ModelsDir, model).ConfigureAwait(true))
        {
            return false;
        }

        _stt?.Dispose();
        _stt = new WhisperRecognizer(ModelDownloader.PathFor(ModelsDir, model));
        Settings = Settings with { ModelId = model.Id };
        Settings.Save(_settingsPath);
        Rebuild();
        return true;
    }

    public void SetSpeakReplies(bool on)
    {
        Settings = Settings with { SpeakReplies = on };
        Settings.Save(_settingsPath);
        if (!on)
        {
            _player.BargeIn();
        }

        Raise();
    }

    /// <summary>One request by voice (the owner pressed the button).</summary>
    public async Task ListenOnceAsync()
    {
        _player.BargeIn();
        if (!EnsureSession())
        {
            return;
        }

        await _session!.ListenOnceAsync(_life.Token).ConfigureAwait(true);
        Raise();
    }

    public async Task SetWakeWordAsync(bool on)
    {
        if (!EnsureSession())
        {
            Settings = Settings with { WakeWord = false };
            Raise();
            return;
        }

        _session!.SetWakeMode(on);
        Settings = Settings with { WakeWord = on, SpeakReplies = on || Settings.SpeakReplies };
        Settings.Save(_settingsPath);
        Raise();
        if (on)
        {
            try
            {
                await _session.RunWakeLoopAsync(() => _player.Speaking || _busyReply, _life.Token).ConfigureAwait(true);
            }
            catch (OperationCanceledException)
            {
            }

            if (!_session.WakeMode)
            {
                Settings = Settings with { WakeWord = false };
                Settings.Save(_settingsPath);
            }

            Raise();
        }
    }

    /// <summary>Reads a reply aloud: Italian unless clearly English; the first sentence starts playing while the rest is still being synthesized.</summary>
    public async Task SpeakAsync(string text)
    {
        if (!Settings.SpeakReplies || string.IsNullOrWhiteSpace(text))
        {
            return;
        }

        var generation = Interlocked.Increment(ref _speakGeneration);
        var language = LocalSpeech.LanguageOf(text);
        try
        {
            foreach (var sentence in LocalSpeech.Sentences(text))
            {
                if (generation != _speakGeneration)
                {
                    return;
                }

                var audio = (_xtts is null ? null : await _xtts.RenderAsync(sentence, language).ConfigureAwait(true))
                    ?? await Task.Run(() => _speech.Render(sentence, language)).ConfigureAwait(true);
                if (generation != _speakGeneration)
                {
                    return;
                }

                if (!_player.Enqueue(audio))
                {
                    _note = "Uscita audio non disponibile.";
                    break;
                }
            }
        }
        catch (NoVoiceException e)
        {
            _note = "Voce non disponibile: " + e.Message;
        }

        Raise();
    }

    public void BeginReply() => _busyReply = true;

    public void EndReply() => _busyReply = false;

    public void StopSpeaking()
    {
        Interlocked.Increment(ref _speakGeneration);
        _player.BargeIn();
        Raise();
    }

    public void Dispose()
    {
        _life.Cancel();
        _mic.Dispose();
        _player.Dispose();
        _speech.Dispose();
        _stt?.Dispose();
        _life.Dispose();
    }

    private bool EnsureSession()
    {
        if (_session is not null)
        {
            return true;
        }

        _note = null;
        Rebuild();
        return true;
    }

    private void Rebuild()
    {
        var path = Settings.ModelId is { } id && SpeechModelRegistry.Find(id) is { } m ? ModelDownloader.PathFor(ModelsDir, m) : Path.Combine(ModelsDir, "no-model.bin");
        _stt ??= new WhisperRecognizer(path);
        var wake = _session?.WakeMode ?? false;
        _session = new VoiceSession(_mic, _stt, OnText);
        _session.Changed += Raise;
        if (wake)
        {
            _session.SetWakeMode(true);
        }
    }

    private async Task OnText(string text)
    {
        var done = new TaskCompletionSource();
        if (!_ui.TryEnqueue(async () =>
        {
            try
            {
                await _send(text);
            }
            finally
            {
                done.TrySetResult();
            }
        }))
        {
            done.TrySetResult();
        }

        await done.Task.ConfigureAwait(false);
    }

    private void Raise() => _ui.TryEnqueue(() => Changed?.Invoke());
}
