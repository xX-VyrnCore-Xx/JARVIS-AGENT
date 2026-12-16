using Grpc.Net.Client;
using Jarvis.Domain;
using Jarvis.Transport;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

public sealed partial class MainWindow : Window
{
    private readonly ConnectionModel _link = new();
    private readonly ShellModel _shell;
    private readonly DispatcherTimer _tick = new() { Interval = TimeSpan.FromSeconds(1) };
    private readonly DispatcherTimer _sync = new() { Interval = TimeSpan.FromSeconds(5) };
    private readonly DeviceIdentity? _identity;
    private readonly GrpcChannel? _channel;
    private readonly ChatSession? _chat;
    private readonly DashboardSession? _dashboard;

    public MainWindow()
    {
        InitializeComponent();
        _shell = new ShellModel(_link);
        foreach (var e in _shell.Entries)
        {
            var item = new NavigationViewItem { Content = e.Title, Tag = e.Section, IsEnabled = e.Available };
            if (e.UnavailableReason is { } reason)
            {
                ToolTipService.SetToolTip(item, reason);
            }

            Nav.MenuItems.Add(item);
        }

        Nav.SelectedItem = Nav.MenuItems[0];
        _tick.Tick += (_, _) =>
        {
            _link.Tick(DateTimeOffset.UtcNow);
            RefreshLink();
        };
        _tick.Start();
        RefreshLink();

        Dashboard.CoreView.SetSource(() => PresenceSignals.From(_link.State, _dashboard?.Facts, Chat.Voice?.Capturing ?? false, Chat.Voice?.Speaking ?? false));
        Dashboard.CoreView.SetLevelSource(() => Chat.Voice?.Level ?? 0);
        Dashboard.CoreView.Active = true;

        var dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Jarvis");
        var identityDir = Path.Combine(dir, "identity");
        var config = ConnectionConfig.Load(identityDir);
        if (config is null || !PinnedChannel.Tls13Supported)
        {
            Chat.Attach(null, config is null
                ? "Dispositivo non associato al Core. Esegui: jarvis-device pair --host <ip> --port 7443 --fingerprint <sha256> --code <codice> --identity-dir \"" + identityDir + "\""
                : "Questo Windows non supporta TLS 1.3: serve Windows 11.");
            Dashboard.Attach(null, config is null ? "Nessun dato: dispositivo non associato al Core." : "Nessun dato: serve Windows 11 (TLS 1.3).");
        }
        else
        {
            _identity = new IdentityStore(identityDir).LoadOrCreate("jarvis-windows");
            _channel = PinnedChannel.Create(config.Host, config.Port, config.ServerFingerprint, _identity);
            var dpapi = new DpapiProtector();
            var store = new JsonReplicaStore(Path.Combine(dir, "chat-cache.bin"), dpapi.Protect, dpapi.Unprotect);
            _chat = new ChatSession(new CoreChatBackend(new ConversationClient(_channel, config.PrincipalId)), _link, store);
            Chat.Attach(_chat, null, dir);
            _dashboard = new DashboardSession(new CoreDashboardBackend(new SystemReader(_channel)), _link);
            Dashboard.Attach(_dashboard, null);
            _ = StartChatAsync();
            _sync.Tick += async (_, _) =>
            {
                await _chat.RefreshAsync();
                await _chat.RefreshHistoryAsync();
                Chat.Render();
                await Dashboard.RefreshAsync();
            };
            _sync.Start();
        }

        Closed += (_, _) =>
        {
            _tick.Stop();
            _sync.Stop();
            _channel?.Dispose();
            _identity?.Dispose();
            Chat.Shutdown();
            _chat?.Dispose();
        };
    }

    private async Task StartChatAsync()
    {
        await _chat!.StartAsync();
        Chat.Render();
        await Dashboard.RefreshAsync();
    }

    private void RefreshLink()
    {
        LinkBar.Message = _shell.LinkText;
        LinkBar.Severity = _shell.Link switch
        {
            LinkKind.Online => InfoBarSeverity.Success,
            LinkKind.Offline => InfoBarSeverity.Error,
            LinkKind.Stale => InfoBarSeverity.Warning,
            _ => InfoBarSeverity.Informational,
        };
    }

    private void OnSelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (args.SelectedItem is NavigationViewItem { Tag: Section s } && _shell.TrySelect(s))
        {
            PageTitle.Text = ItalianLabels.Of(s);
            Chat.Visibility = s == Section.Conversations ? Visibility.Visible : Visibility.Collapsed;
            Dashboard.Visibility = s == Section.Overview ? Visibility.Visible : Visibility.Collapsed;
            Dashboard.CoreView.Active = s == Section.Overview;
            PageTitle.Visibility = s is Section.Conversations or Section.Overview ? Visibility.Collapsed : Visibility.Visible;
        }
    }
}
