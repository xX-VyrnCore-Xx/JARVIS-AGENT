using Jarvis.Domain;
using Jarvis.Platform;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace Jarvis.App;

public sealed partial class ChatView : UserControl
{
    private ChatSession? _session;
    private bool _updatingHistory;
    private bool _updatingVoice;
    private CancellationTokenSource? _download;
    private readonly HttpClient _http = new();

    public VoiceController? Voice { get; private set; }

    public ChatView()
    {
        InitializeComponent();
        SetEnabled(false);
    }

    /// <summary>Attaches the session (null when the device is not paired: the view then explains why and sends nothing).</summary>
    public void Attach(ChatSession? session, string? unavailableReason, string? dataDir = null)
    {
        _session = session;
        if (session is null || dataDir is null)
        {
            Notice.Text = unavailableReason ?? "Chat non disponibile.";
            Notice.Visibility = Visibility.Visible;
            SetEnabled(false);
            return;
        }

        session.LoadCache();
        SetEnabled(true);
        Render();
        Voice = new VoiceController(Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread(), dataDir, SendTextAsync);
        Voice.Changed += RenderVoice;
        FillModels();
        RenderVoice();
    }

    /// <summary>Shut down the audio devices (window closing).</summary>
    public void Shutdown()
    {
        _download?.Cancel();
        Voice?.Dispose();
        _http.Dispose();
    }

    /// <summary>Puts the keyboard cursor in the message box (used by the global shortcut).</summary>
    public void FocusInput() => Input.Focus(Microsoft.UI.Xaml.FocusState.Programmatic);

    public void Render()
    {
        if (_session is not { } s)
        {
            return;
        }

        TurnsList.ItemsSource = s.Replica.Turns
            .Select(t => (t.Role == "user" ? "Tu: " : "JARVIS: ") + t.Content + (t.Status == "final" ? string.Empty : " (non disponibile)"))
            .Concat(s.Replica.Outbox.Select(m => "Tu: " + m.Text + " (non ancora inviato)"))
            .ToList();
        if (TurnsList.Items.Count > 0)
        {
            TurnsList.ScrollIntoView(TurnsList.Items[^1]);
        }

        _updatingHistory = true;
        HistoryList.ItemsSource = s.History.Select(c => string.IsNullOrWhiteSpace(c.Title) ? c.Id : c.Title).ToList();
        HistoryList.SelectedIndex = s.History.ToList().FindIndex(c => c.Id == s.ConversationId);
        _updatingHistory = false;

        Notice.Text = s.LastError is { } e ? "Rifiutato dal Core: " + e : string.Empty;
        Notice.Visibility = s.LastError is null ? Visibility.Collapsed : Visibility.Visible;
    }

    private void SetEnabled(bool on)
    {
        Input.IsEnabled = on;
        SendButton.IsEnabled = on;
        NewButton.IsEnabled = on;
        HistoryList.IsEnabled = on;
    }

    private async void OnSend(object sender, RoutedEventArgs e)
    {
        if (_session is null || string.IsNullOrWhiteSpace(Input.Text))
        {
            return;
        }

        var text = Input.Text;
        Input.Text = string.Empty;
        await SendTextAsync(text);
    }

    /// <summary>Sends a request (typed or spoken) and, if the owner asked for it, reads the new reply aloud.</summary>
    private async Task SendTextAsync(string text)
    {
        if (_session is null)
        {
            return;
        }

        var before = _session.Replica.Turns.Select(t => t.Seq).DefaultIfEmpty().Max();
        Voice?.BeginReply();
        try
        {
            var send = _session.SendAsync(text);
            Render();
            await send;
            Render();
            var reply = _session.Replica.Turns.LastOrDefault(t => t.Role != "user" && t.Seq > before && t.Status == "final");
            if (reply is not null && Voice is not null)
            {
                await Voice.SpeakAsync(reply.Content);
            }
        }
        finally
        {
            Voice?.EndReply();
        }
    }

    private void RenderVoice()
    {
        if (Voice is not { } v)
        {
            return;
        }

        _updatingVoice = true;
        WakeToggle.IsOn = v.WakeMode;
        SpeakToggle.IsOn = v.Settings.SpeakReplies;
        _updatingVoice = false;
        TalkButton.Content = v.Capturing ? "Ti ascolto…" : "Parla";
        TalkButton.IsEnabled = !v.Capturing && !v.WakeMode;
        VoiceStatus.Text = v.Status ?? (v.Speaking ? "JARVIS sta parlando." : string.Empty);
    }

    private async void OnTalk(object sender, RoutedEventArgs e)
    {
        if (Voice is not null)
        {
            await Voice.ListenOnceAsync();
            RenderVoice();
        }
    }

    private async void OnWakeToggled(object sender, RoutedEventArgs e)
    {
        if (_updatingVoice || Voice is null)
        {
            return;
        }

        await Voice.SetWakeWordAsync(WakeToggle.IsOn);
        RenderVoice();
    }

    private void OnSpeakToggled(object sender, RoutedEventArgs e)
    {
        if (!_updatingVoice)
        {
            Voice?.SetSpeakReplies(SpeakToggle.IsOn);
        }
    }

    private async void FillModels()
    {
        ModelBox.ItemsSource = SpeechModelRegistry.Entries.Select(m => $"{m.Title} · {m.SizeBytes / 1_000_000} MB").ToList();
        var index = Math.Max(0, SpeechModelRegistry.Entries.ToList().FindIndex(m => m.Id == Voice!.Settings.ModelId));
        ModelBox.SelectedIndex = index;
        await RefreshModelInfoAsync();
    }

    private SpeechModel? SelectedModel => ModelBox.SelectedIndex >= 0 ? SpeechModelRegistry.Entries[ModelBox.SelectedIndex] : null;

    private async Task RefreshModelInfoAsync()
    {
        if (SelectedModel is not { } m || Voice is null)
        {
            return;
        }

        var installed = await ModelDownloader.IsInstalledAsync(Voice.ModelsDir, m);
        ModelInfo.Text = installed
            ? "Installato e verificato (SHA-256 corrispondente)."
            : $"Non installato. {m.Notes} Licenza {m.License}.";
        DownloadButton.Content = installed ? "Usa questo modello" : "Scarica…";
        if (installed && Voice.Settings.ModelId != m.Id)
        {
            await Voice.UseInstalledModelAsync(m.Id);
        }
    }

    private async void OnModelSelected(object sender, SelectionChangedEventArgs e) => await RefreshModelInfoAsync();

    private async void OnDownload(object sender, RoutedEventArgs e)
    {
        if (SelectedModel is not { } m || Voice is null)
        {
            return;
        }

        if (await ModelDownloader.IsInstalledAsync(Voice.ModelsDir, m))
        {
            await Voice.UseInstalledModelAsync(m.Id);
            await RefreshModelInfoAsync();
            return;
        }

        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = "Scaricare il modello?",
            Content = $"{m.Title}\n{m.SizeBytes / 1_000_000} MB da {new Uri(m.Url).Host}\nLicenza {m.License} · revisione {m.Revision[..8]}\nSHA-256 {m.Sha256[..16]}… verificato prima dell'uso.\n\nIl download parte solo se confermi.",
            PrimaryButtonText = "Scarica",
            CloseButtonText = "Annulla",
            DefaultButton = ContentDialogButton.Close,
        };
        if (await dialog.ShowAsync() != ContentDialogResult.Primary)
        {
            return;
        }

        _download = new CancellationTokenSource();
        DownloadButton.IsEnabled = false;
        DownloadBar.Visibility = Visibility.Visible;
        DownloadBar.Value = 0;
        try
        {
            var progress = new Progress<DownloadProgress>(p => DownloadBar.Value = p.Total == 0 ? 0 : (double)p.Received / p.Total);
            await new ModelDownloader(_http).DownloadAsync(m, new OwnerConfirmation(m.Id, m.SizeBytes, m.Sha256), Voice.ModelsDir, progress, _download.Token);
            await Voice.UseInstalledModelAsync(m.Id);
            ModelInfo.Text = "Scaricato e verificato.";
        }
        catch (Exception ex) when (ex is HttpRequestException or IOException or ModelIntegrityException or OperationCanceledException)
        {
            ModelInfo.Text = "Download non riuscito: " + ex.Message;
        }
        finally
        {
            DownloadBar.Visibility = Visibility.Collapsed;
            DownloadButton.IsEnabled = true;
            await RefreshModelInfoAsync();
        }
    }

    private void OnInputKeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            OnSend(sender, e);
            e.Handled = true;
        }
    }

    private async void OnNew(object sender, RoutedEventArgs e)
    {
        if (_session is not null && await _session.NewConversationAsync())
        {
            Render();
        }
        else if (_session is not null)
        {
            Notice.Text = "Ci sono messaggi non inviati: aspetta che il Core sia raggiungibile.";
            Notice.Visibility = Visibility.Visible;
        }
    }

    private async void OnHistorySelected(object sender, SelectionChangedEventArgs e)
    {
        if (_updatingHistory || _session is null || HistoryList.SelectedIndex < 0 || HistoryList.SelectedIndex >= _session.History.Count)
        {
            return;
        }

        var id = _session.History[HistoryList.SelectedIndex].Id;
        if (id != _session.ConversationId)
        {
            await _session.OpenAsync(id);
            Render();
        }
    }
}
