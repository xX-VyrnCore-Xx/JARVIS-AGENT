using System.Text.Json;
using Grpc.Core;
using Grpc.Net.Client;
using Jarvis.Domain;
using Jarvis.V1;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

/// <summary>Impostazioni (ADR-048). The Core lives on the Mac, so a change to it is a request the owner approves there; nothing here is applied by this PC. The XTTS card is local to this PC.</summary>
public sealed class SettingsView : UserControl
{
    private readonly TextBlock _snapshot = new() { TextWrapping = TextWrapping.Wrap };
    private readonly TextBlock _status = new() { TextWrapping = TextWrapping.Wrap };
    private readonly TextBox _workspace = new() { PlaceholderText = "/Users/nome/Progetti (sul Mac)" };
    private readonly PasswordBox _tgToken = new() { PlaceholderText = "Token del bot (vuoto = tieni quello salvato)" };
    private readonly TextBox _tgIds = new() { PlaceholderText = "ID Telegram numerici, separati da virgola" };
    private readonly PasswordBox _ghToken = new() { PlaceholderText = "Token GitHub (vuoto = tieni quello salvato)" };
    private readonly TextBox _ghUser = new() { PlaceholderText = "Nome utente GitHub" };
    private readonly TextBox _xttsPort = new() { PlaceholderText = "Porta (default 8765)" };
    private readonly PasswordBox _xttsToken = new() { PlaceholderText = "Token del server XTTS" };
    private readonly TextBlock _xttsStatus = new() { TextWrapping = TextWrapping.Wrap };
    private readonly TextBox _syncPeer = new() { PlaceholderText = "Indirizzo del Mac: 100.x.y.z:7443@impronta-sha256" };
    private readonly TextBox _syncCode = new() { PlaceholderText = "Codice mostrato sul Mac (Impostazioni → Dispositivi remoti)" };
    private readonly PasswordBox _webKey = new() { PlaceholderText = "Chiave API Tavily (vuoto = tieni quella salvata)" };
    private readonly TextBlock _webStatus = new() { TextWrapping = TextWrapping.Wrap };
    private readonly TextBlock _syncStatus = new() { TextWrapping = TextWrapping.Wrap };
    private SettingsService.SettingsServiceClient? _client;
    private string _principal = "";

    public SettingsView()
    {
        var root = new StackPanel { Spacing = 14, MaxWidth = 760, HorizontalAlignment = HorizontalAlignment.Left };
        root.Children.Add(Heading("Impostazioni del Core"));
        root.Children.Add(Note("Il Core gira sul Mac: da qui invii una richiesta e la approvi sul Mac, in Impostazioni → Dispositivi remoti. Nessuna modifica parte da sola e i token non tornano mai indietro."));
        root.Children.Add(_snapshot);

        root.Children.Add(Heading("Cartella di lavoro"));
        root.Children.Add(_workspace);
        root.Children.Add(Row(Btn("Richiedi cambio workspace", () => Send(new SettingsChange("workspace", Workspace: _workspace.Text)))));

        root.Children.Add(Heading("Telegram"));
        root.Children.Add(_tgToken);
        root.Children.Add(_tgIds);
        root.Children.Add(Row(
            Btn("Attiva il bot", () => Send(new SettingsChange("telegram", Token: _tgToken.Password, TelegramIds: _tgIds.Text, Enabled: true))),
            Btn("Metti in pausa", () => Send(new SettingsChange("telegram", Enabled: false)))));

        root.Children.Add(Heading("GitHub"));
        root.Children.Add(_ghToken);
        root.Children.Add(_ghUser);
        root.Children.Add(Row(
            Btn("Collega GitHub", () => Send(new SettingsChange("github", Token: _ghToken.Password, GithubUser: _ghUser.Text, Enabled: true))),
            Btn("Metti in pausa", () => Send(new SettingsChange("github", Enabled: false)))));

        root.Children.Add(Heading("Meteo"));
        root.Children.Add(Row(
            Btn("Attiva il meteo", () => Send(new SettingsChange("weather", Enabled: true))),
            Btn("Disattiva", () => Send(new SettingsChange("weather", Enabled: false)))));
        root.Children.Add(_status);

        root.Children.Add(Heading("Ricerca web"));
        root.Children.Add(Note("Usa Tavily (account con piano gratuito). La chiave resta in un file nel tuo profilo Windows e viaggia solo verso il servizio; escono solo la frase cercata e il tuo indirizzo IP, ogni richiesta è nell'audit. I risultati sono testo di terzi, non verificato. Riapri JARVIS dopo aver salvato."));
        root.Children.Add(_webKey);
        root.Children.Add(Row(Btn("Attiva la ricerca web", SaveWebKey), Btn("Disattiva e cancella la chiave", RemoveWebKey)));
        root.Children.Add(_webStatus);

        root.Children.Add(Heading("Sincronizzazione con il Mac"));
        root.Children.Add(Note("Questo PC ha un Core suo: funziona anche senza il Mac. Se colleghi il Mac, i due Core si scambiano solo memoria e personalizzazione quando entrambi sono raggiungibili (segreti, token e approvazioni non viaggiano mai). Sul Mac premi \"Codice per sincronizzare il Core Windows\", poi incolla qui indirizzo e codice. Riapri JARVIS dopo il collegamento."));
        root.Children.Add(_syncPeer);
        root.Children.Add(_syncCode);
        root.Children.Add(Row(Btn("Collega al Mac", LinkMacAsync)));
        root.Children.Add(_syncStatus);

        root.Children.Add(Heading("Voce XTTS v2 (su questo PC)"));
        root.Children.Add(Note("Facoltativa. Avvia il server in services/xtts con un token e una registrazione di riferimento scelta da te (resta su questo PC, mai nel repository). Qui salvi porta e token; se il server non risponde si usa la voce di Windows. Riapri JARVIS dopo aver salvato."));
        root.Children.Add(_xttsPort);
        root.Children.Add(_xttsToken);
        root.Children.Add(Row(Btn("Salva", SaveXtts), Btn("Rimuovi", RemoveXtts)));
        root.Children.Add(_xttsStatus);

        Content = new ScrollViewer { Content = root, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Padding = new Thickness(0, 0, 16, 16) };
        ShowXtts();
    }

    private void SaveWebKey()
    {
        if (LocalCore is null)
        {
            _webStatus.Text = "Questa installazione non include il Core locale: la ricerca web non è disponibile.";
            return;
        }

        try
        {
            if (_webKey.Password.Length == 0 && LocalCore.HasWebSearchKey)
            {
                _webStatus.Text = "Chiave già salvata: riapri JARVIS per usarla.";
                return;
            }

            LocalCore.SaveWebSearchKey(_webKey.Password);
            _webKey.Password = "";
            _webStatus.Text = "Chiave salvata. Riapri JARVIS: la ricerca web sarà attiva e potrai chiedere \"cerca sul web …\".";
        }
        catch (Exception e) when (e is ArgumentException or IOException or UnauthorizedAccessException)
        {
            _webStatus.Text = "Non riesco a salvare la chiave: " + e.Message;
        }
    }

    private void RemoveWebKey()
    {
        try
        {
            LocalCore?.RemoveWebSearchKey();
            _webStatus.Text = "Chiave cancellata. Riapri JARVIS per disattivare la ricerca.";
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            _webStatus.Text = "Non riesco a cancellare la chiave: " + e.Message;
        }
    }

    private async Task LinkMacAsync()
    {
        if (LocalCore is null)
        {
            _syncStatus.Text = "Questa installazione non include il Core locale: la sincronizzazione non è disponibile.";
            return;
        }

        if (SyncPeerRules.Validate(_syncPeer.Text) is { } problem)
        {
            _syncStatus.Text = problem;
            return;
        }

        _syncStatus.Text = "Collegamento in corso…";
        try
        {
            await Task.Run(() => LocalCore.LinkMacAsync(_syncPeer.Text, _syncCode.Text.Trim()));
            _syncCode.Text = "";
            _syncStatus.Text = "Collegato. Riapri JARVIS: da quel momento i due Core si sincronizzano da soli quando si vedono.";
        }
        catch (Exception e) when (e is InvalidOperationException or IOException or ArgumentException)
        {
            _syncStatus.Text = "Collegamento non riuscito: " + e.Message;
        }
    }

    private static string XttsFile => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Jarvis", "xtts.json");

    /// <summary>This PC's own Core, when the installation carries one (sync with the Mac is configured through it).</summary>
    internal LocalCore? LocalCore { get; set; }

    public void Attach(GrpcChannel? channel, string principalId, string? unavailable)
    {
        _principal = principalId;
        _client = channel is null ? null : new SettingsService.SettingsServiceClient(channel);
        _snapshot.Text = unavailable ?? "";
        if (unavailable is null)
        {
            _ = RefreshAsync();
        }
    }

    public async Task RefreshAsync()
    {
        if (_client is null)
        {
            return;
        }

        try
        {
            var s = await _client.GetAsync(new SettingsGetRequest { PrincipalId = _principal }, deadline: DateTime.UtcNow.AddSeconds(15));
            _snapshot.Text = s.Published
                ? $"Workspace: {s.Workspace}\nTelegram: {(s.TelegramActive ? "attivo" : "non attivo")} · token {(s.TelegramHasToken ? "salvato" : "assente")}\n"
                    + $"GitHub: {(s.GithubActive ? "attivo (" + s.GithubUser + ")" : "non attivo")} · token {(s.GithubHasToken ? "salvato" : "assente")}\n"
                    + $"Meteo: {(s.WeatherEnabled ? "attivo" : "non attivo")}\nRichieste in attesa sul Mac: {s.PendingRequests}"
                : $"Il Mac non ha ancora pubblicato le impostazioni (apri l'app JARVIS sul Mac). Richieste in attesa: {s.PendingRequests}.";
        }
        catch (RpcException e)
        {
            _snapshot.Text = Describe(e);
        }
    }

    private async Task Send(SettingsChange c)
    {
        if (SettingsRules.Validate(c) is { } problem)
        {
            _status.Text = problem;
            return;
        }

        if (_client is null)
        {
            _status.Text = "Dispositivo non collegato al Core.";
            return;
        }

        try
        {
            var r = await _client.RequestAsync(new SettingsChangeRequest
            {
                PrincipalId = _principal,
                Kind = c.Kind,
                Workspace = c.Workspace.Trim(),
                Token = c.Token,
                TelegramIds = c.TelegramIds.Trim(),
                GithubUser = c.GithubUser.Trim(),
                Enabled = c.Enabled,
            }, deadline: DateTime.UtcNow.AddSeconds(15));
            _tgToken.Password = "";
            _ghToken.Password = "";
            _status.Text = r.Status == "pending_owner_approval"
                ? "Richiesta inviata: approvala sul Mac (Impostazioni → Dispositivi remoti)."
                : "Risposta inattesa dal Core.";
            await RefreshAsync();
        }
        catch (RpcException e)
        {
            _status.Text = Describe(e);
        }
    }

    private static string Describe(RpcException e) => e.StatusCode switch
    {
        StatusCode.FailedPrecondition => "Il Mac non gestisce le impostazioni da remoto (aggiorna l'app JARVIS sul Mac).",
        StatusCode.PermissionDenied => "Questo dispositivo non è autorizzato a chiedere modifiche.",
        StatusCode.ResourceExhausted => "Ci sono già troppe richieste in attesa sul Mac: approvale o rifiutale prima.",
        StatusCode.InvalidArgument => "Il Core ha rifiutato la richiesta: controlla i campi.",
        StatusCode.Unimplemented => "Il Core sul Mac è una versione precedente: aggiornalo.",
        _ => "Core non raggiungibile.",
    };

    private void SaveXtts()
    {
        var port = string.IsNullOrWhiteSpace(_xttsPort.Text) ? 8765 : int.TryParse(_xttsPort.Text.Trim(), out var p) ? p : 0;
        if (port is < 1024 or > 65535 || string.IsNullOrWhiteSpace(_xttsToken.Password))
        {
            _xttsStatus.Text = "Servono una porta tra 1024 e 65535 e il token del server.";
            return;
        }

        Directory.CreateDirectory(Path.GetDirectoryName(XttsFile)!);
        File.WriteAllText(XttsFile, JsonSerializer.Serialize(new { token = _xttsToken.Password.Trim(), port }));
        _xttsToken.Password = "";
        _xttsStatus.Text = "Salvato. Riapri JARVIS: se il server non risponde userà la voce di Windows.";
    }

    private void RemoveXtts()
    {
        if (File.Exists(XttsFile))
        {
            File.Delete(XttsFile);
        }

        ShowXtts();
        _xttsStatus.Text = "Configurazione XTTS rimossa.";
    }

    private void ShowXtts() => _xttsStatus.Text = File.Exists(XttsFile) ? "XTTS configurato su questo PC." : "XTTS non configurato.";

    private static TextBlock Heading(string text) => new() { Text = text, FontSize = 16, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, Margin = new Thickness(0, 8, 0, 0) };

    private static TextBlock Note(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap, Opacity = 0.75, FontSize = 12 };

    private static StackPanel Row(params Button[] buttons)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var b in buttons)
        {
            row.Children.Add(b);
        }

        return row;
    }

    private static Button Btn(string text, Action run)
    {
        var b = new Button { Content = text };
        b.Click += (_, _) => run();
        return b;
    }

    private static Button Btn(string text, Func<Task> run)
    {
        var b = new Button { Content = text };
        b.Click += async (_, _) => await run();
        return b;
    }
}
