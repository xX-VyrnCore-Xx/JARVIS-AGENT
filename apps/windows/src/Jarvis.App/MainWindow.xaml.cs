using Grpc.Net.Client;
using Jarvis.Domain;
using Jarvis.Platform;
using Jarvis.Transport;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;

namespace Jarvis.App;

public sealed partial class MainWindow : Window
{
    private readonly ConnectionModel _link = new();
    private readonly ShellModel _shell;
    private readonly DispatcherTimer _tick = new() { Interval = TimeSpan.FromSeconds(1) };
    private readonly DispatcherTimer _sync = new() { Interval = TimeSpan.FromSeconds(5) };
    private DeviceIdentity? _identity;
    private LocalCore? _localCore;
    private GrpcChannel? _channel;
    private ChatSession? _chat;
    private DashboardSession? _dashboard;
    private ToolSession? _tools;
    private DeviceWorker? _deviceWorker;
    private readonly OwnerLock _lock;
    private readonly string _lockMarker;
    private bool _updatingLock;
    private TrayIcon? _tray;
    private GlobalHotKey? _hotKey;
    private bool _quitting;

    /// <summary>First start without a pairing: asks for the Core's address and the one-time code instead of sending the owner to a command line.</summary>
    private async Task OfferPairingAsync(string identityDir)
    {
        if (Content is not FrameworkElement root)
        {
            return;
        }

        if (!root.IsLoaded)
        {
            var loaded = new TaskCompletionSource();
            root.Loaded += (_, _) => loaded.TrySetResult();
            await loaded.Task;
        }

        if (await PairDialog.ShowAsync(root.XamlRoot, identityDir))
        {
            Chat.Attach(null, "Collegato al Core. Chiudi e riapri JARVIS per usare chat, dashboard e strumenti.");
        }
    }

    public MainWindow()
    {
        InitializeComponent();
        _shell = new ShellModel(_link);
        var dataDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Jarvis");
        _lockMarker = Path.Combine(dataDir, "app-lock.on");
        _lock = new OwnerLock(new HelloVerifier(() => WinRT.Interop.WindowNative.GetWindowHandle(this)), () => DateTimeOffset.UtcNow, TimeSpan.FromMinutes(5));
        _ = RestoreLockAsync();
        foreach (var e in _shell.Entries)
        {
            var pill = new ToggleButton
            {
                Tag = e.Section,
                IsEnabled = e.Available,
                Height = 30,
                Padding = new Thickness(9, 0, 9, 0),
                CornerRadius = new CornerRadius(15),
                BorderThickness = new Thickness(1),
                Background = new SolidColorBrush(Colors.Transparent),
                Content = new StackPanel
                {
                    Orientation = Orientation.Horizontal,
                    Spacing = 6,
                    Children =
                    {
                        new SymbolIcon(IconOf(e.Section)) { RenderTransform = new ScaleTransform { ScaleX = 0.85, ScaleY = 0.85 } },
                        new TextBlock { Text = e.Title, FontSize = 12, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, Visibility = Visibility.Collapsed },
                    },
                },
            };
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(pill, e.Title);
            ToolTipService.SetToolTip(pill, e.UnavailableReason is { } reason ? $"{e.Title}: {reason}" : e.Title);
            pill.Click += (_, _) => Select(e.Section);
            _pills[e.Section] = pill;
            NavBar.Children.Add(pill);
        }

        Select(Section.Overview);
        _tick.Tick += (_, _) =>
        {
            var now = DateTime.Now;
            ClockText.Text = now.ToString("HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture);
            DateText.Text = now.ToString("ddd d MMM", System.Globalization.CultureInfo.GetCultureInfo("it-IT"));
            _lock.Tick();
            RenderLock();
            _link.Tick(DateTimeOffset.UtcNow);
            RefreshLink();
        };
        VersionText.Text = AppVersion();
        _tick.Start();
        RefreshLink();

        Dashboard.CoreView.SetSource(() => PresenceSignals.From(_link.State, _dashboard?.Facts, Chat.Voice?.Capturing ?? false, Chat.Voice?.Speaking ?? false));
        Dashboard.CoreView.SetLevelSource(() => Chat.Voice?.Level ?? 0);
        Dashboard.CoreView.Active = true;

        var dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Jarvis");
        var identityDir = Path.Combine(dir, "identity");
        var config = ConnectionConfig.Load(identityDir);
        _localCore = PinnedChannel.Tls13Supported ? LocalCore.TryCreate(dir) : null;
        if (_localCore is not null)
        {
            const string starting = "Avvio del Core locale…";
            Chat.Attach(null, starting);
            Dashboard.Attach(null, starting);
            Tools.Attach(null, starting);
            SettingsPage.Attach(null, "", starting);
            SettingsPage.LocalCore = _localCore;
            _ = StartLocalCoreAsync(_localCore, dir, identityDir);
        }
        else if (config is null || !PinnedChannel.Tls13Supported)
        {
            Chat.Attach(null, config is null
                ? "Dispositivo non associato al Core. Esegui: jarvis-device pair --host <ip> --port 7443 --fingerprint <sha256> --code <codice> --identity-dir \"" + identityDir + "\""
                : "Questo Windows non supporta TLS 1.3: serve Windows 11.");
            Dashboard.Attach(null, config is null ? "Nessun dato: dispositivo non associato al Core." : "Nessun dato: serve Windows 11 (TLS 1.3).");
            Tools.Attach(null, config is null ? "Dispositivo non associato al Core." : "Serve Windows 11 (TLS 1.3).");
            SettingsPage.Attach(null, "", config is null ? "Dispositivo non associato al Core." : "Serve Windows 11 (TLS 1.3).");
            if (config is null && PinnedChannel.Tls13Supported)
            {
                _ = OfferPairingAsync(identityDir);
            }
        }
        else
        {
            AttachConnected(config, dir, identityDir);
        }

        // Closing the window keeps JARVIS running (background listening) in the notification area; "Esci" really quits.
        AppWindow.Closing += (_, closing) =>
        {
            if (!_quitting)
            {
                closing.Cancel = true;
                AppWindow.Hide();
            }
        };
        // Shell integrations are optional: if one fails the window still opens, and the reason is written to crash.log.
        try
        {
            _hotKey = new GlobalHotKey(WinRT.Interop.WindowNative.GetWindowHandle(this), GlobalHotKey.Alt, GlobalHotKey.Space, FocusFromShortcut);
            if (!_hotKey.Registered)
            {
                ShortcutNote.Text = "Alt+Spazio non disponibile: già usata da un'altra app";
            }
        }
        catch (Exception ex)
        {
            CrashLog.Write("GlobalHotKey", ex);
        }

        try
        {
            _tray = new TrayIcon(WinRT.Interop.WindowNative.GetWindowHandle(this), "JARVIS", ShowFromTray, QuitFromTray);
        }
        catch (Exception ex)
        {
            CrashLog.Write("TrayIcon", ex);
        }

        Closed += (_, _) =>
        {
            _hotKey?.Dispose();
            _tray?.Dispose();
            _tick.Stop();
            _sync.Stop();
            _deviceWorker?.Dispose();
            _channel?.Dispose();
            _identity?.Dispose();
            _localCore?.Dispose();
            Chat.Shutdown();
            _chat?.Dispose();
        };
    }

    /// <summary>Connects every page to the Core described by <paramref name="config"/>.</summary>
    private void AttachConnected(ConnectionConfig config, string dir, string identityDir)
    {
        _identity = new IdentityStore(identityDir).LoadOrCreate("jarvis-windows");
        _channel = PinnedChannel.Create(config.Host, config.Port, config.ServerFingerprint, _identity);
        var dpapi = new DpapiProtector();
        var store = new JsonReplicaStore(Path.Combine(dir, "chat-cache.bin"), dpapi.Protect, dpapi.Unprotect);
        _chat = new ChatSession(new CoreChatBackend(new ConversationClient(_channel, config.PrincipalId)), _link, store);
        Chat.Attach(_chat, null, dir);
        _dashboard = new DashboardSession(new CoreDashboardBackend(new SystemReader(_channel, config.PrincipalId)), _link);
        Dashboard.Attach(_dashboard, null);
        _tools = new ToolSession(new CoreToolBackend(_channel, config.PrincipalId), _link);
        Tools.Attach(_tools, null);
        SettingsPage.Attach(_channel, config.PrincipalId, null);
        _deviceWorker = new DeviceWorker(new DeviceTaskLoop(
            new CoreDeviceTaskBackend(_channel, _identity.FingerprintHex),
            new DeviceTaskExecutor([new VolumeGetAdapter(), new VolumeSetAdapter(), new VolumeMuteAdapter(), new WindowLayoutAdapter()])));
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

    /// <summary>Starts this PC's own Core (ADR-049) in the background and connects the pages once it answers.</summary>
    private async Task StartLocalCoreAsync(LocalCore core, string dir, string identityDir)
    {
        try
        {
            var config = await Task.Run(() => core.StartAsync(identityDir));
            AttachConnected(config, dir, identityDir);
        }
        catch (Exception ex)
        {
            CrashLog.Write("LocalCore.StartAsync", ex);
            var why = "Core locale non avviato: " + ex.Message;
            Chat.Attach(null, why);
            Dashboard.Attach(null, why);
            Tools.Attach(null, why);
            SettingsPage.Attach(null, "", why);
        }
    }

    /// <summary>Brings the window back from the notification area (also used by a second launch).</summary>
    public void ShowFromTray()
    {
        AppWindow.Show();
        if (AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter presenter)
        {
            presenter.Restore();
        }

        Activate();
    }

    /// <summary>Alt+Space: window to the front, conversation open, cursor in the message box.</summary>
    private void FocusFromShortcut()
    {
        ShowFromTray();
        if (!_lock.IsLocked)
        {
            Select(Section.Conversations);
            Chat.FocusInput();
        }
    }

    /// <summary>Really quits: removes the tray icon, releases the Core channel and ends the process.</summary>
    public void QuitFromTray()
    {
        _quitting = true;
        Close();
        Application.Current.Exit();
    }

    private async Task RestoreLockAsync()
    {
        await _lock.RestoreAsync(File.Exists(_lockMarker));
        RenderLock();
    }

    private void RenderLock()
    {
        _updatingLock = true;
        LockToggle.IsOn = _lock.Enabled;
        _updatingLock = false;
        LockNotice.Text = _lock.Notice ?? string.Empty;
        UnlockNotice.Text = _lock.Notice ?? string.Empty;
        var locked = _lock.IsLocked;
        if (locked && LockOverlay.Visibility == Visibility.Collapsed)
        {
            // While locked nothing may be sent by voice either.
            _ = Chat.Voice?.SetWakeWordAsync(false);
        }

        LockOverlay.Visibility = locked ? Visibility.Visible : Visibility.Collapsed;
    }

    private async void OnLockToggled(object sender, RoutedEventArgs e)
    {
        if (_updatingLock)
        {
            return;
        }

        var ok = LockToggle.IsOn ? await _lock.EnableAsync() : await _lock.DisableAsync();
        if (ok)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_lockMarker)!);
            if (_lock.Enabled)
            {
                File.WriteAllText(_lockMarker, "on");
            }
            else if (File.Exists(_lockMarker))
            {
                File.Delete(_lockMarker);
            }
        }

        RenderLock();
    }

    private async void OnUnlock(object sender, RoutedEventArgs e)
    {
        await _lock.UnlockAsync();
        RenderLock();
    }

    private void OnActivity(object sender, Microsoft.UI.Xaml.Input.PointerRoutedEventArgs e) => _lock.Touch();

    private void OnActivityKey(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        _lock.Touch();
        if (e.Key == Windows.System.VirtualKey.Escape)
        {
            // Esc sends the window back to the background; services (listening, Core link) keep running.
            AppWindow.Hide();
            e.Handled = true;
        }
    }

    private async Task StartChatAsync()
    {
        await _chat!.StartAsync();
        Chat.Render();
        await Dashboard.RefreshAsync();
    }

    private void RefreshLink()
    {
        LinkText.Text = _shell.LinkText;
        StatusText.Text = _shell.LinkText;
        LinkDot.Fill = new SolidColorBrush(_shell.Link switch
        {
            LinkKind.Online => Windows.UI.Color.FromArgb(255, 0x3D, 0xD6, 0x8C),
            LinkKind.Offline => Windows.UI.Color.FromArgb(255, 0xFF, 0x5C, 0x5C),
            LinkKind.Stale => Windows.UI.Color.FromArgb(255, 0xF5, 0xB0, 0x3A),
            _ => Windows.UI.Color.FromArgb(255, 0x40, 0xC7, 0xF4),
        });
        StatusDot.Fill = LinkDot.Fill;
    }

    private readonly Dictionary<Section, ToggleButton> _pills = [];

    /// <summary>The release number when the build carries one ("v0.8.34"), nothing otherwise: no invented version.</summary>
    private static string AppVersion()
    {
        var v = System.Reflection.CustomAttributeExtensions.GetCustomAttribute<System.Reflection.AssemblyInformationalVersionAttribute>(typeof(MainWindow).Assembly)?.InformationalVersion;
        var clean = v?.Split('+')[0];
        return string.IsNullOrWhiteSpace(clean) || clean.StartsWith("1.0.0", StringComparison.Ordinal) ? "" : "v" + clean;
    }

    private static Symbol IconOf(Section s) => s switch
    {
        Section.Overview => Symbol.Home,
        Section.Conversations => Symbol.Message,
        Section.Workspace => Symbol.Folder,
        Section.Agents => Symbol.People,
        Section.Tasks => Symbol.Bullets,
        Section.Goals => Symbol.Flag,
        Section.Automations => Symbol.Sync,
        Section.Memory => Symbol.Library,
        Section.Knowledge => Symbol.Globe,
        Section.Tools => Symbol.Repair,
        Section.Integrations => Symbol.Link,
        Section.Intelligence => Symbol.Find,
        Section.Devices => Symbol.CellPhone,
        Section.Security => Symbol.Permissions,
        Section.System => Symbol.Admin,
        _ => Symbol.Setting,
    };

    /// <summary>The bar never runs under the wordmark: it gets the room left of the centred frame.</summary>
    private void OnHeaderSizeChanged(object sender, SizeChangedEventArgs e)
    {
        var side = (e.NewSize.Width - Wordmark.ActualWidth) / 2 - 40;
        NavScroll.MaxWidth = Math.Max(120, side);
    }

    /// <summary>Highlights the chosen section like macOS: tinted capsule with its name; the others show only the icon.</summary>
    private void Select(Section s)
    {
        if (!_shell.TrySelect(s))
        {
            return;
        }

        var accent = (SolidColorBrush)Application.Current.Resources["HudAccentBrush"];
        foreach (var (section, pill) in _pills)
        {
            var on = section == s;
            pill.IsChecked = on;
            pill.Background = new SolidColorBrush(on ? Windows.UI.Color.FromArgb(36, 0x40, 0xC7, 0xF4) : Colors.Transparent);
            pill.BorderBrush = on ? accent : new SolidColorBrush(Colors.Transparent);
            var row = (StackPanel)pill.Content;
            row.Children[1].Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        }

        PageTitle.Text = ItalianLabels.Of(s);
        Chat.Visibility = s == Section.Conversations ? Visibility.Visible : Visibility.Collapsed;
        Dashboard.Visibility = s == Section.Overview ? Visibility.Visible : Visibility.Collapsed;
        Dashboard.CoreView.Active = s == Section.Overview;
        Tools.Visibility = s == Section.Tools ? Visibility.Visible : Visibility.Collapsed;
        SettingsPage.Visibility = s == Section.Settings ? Visibility.Visible : Visibility.Collapsed;
        if (s == Section.Settings)
        {
            _ = SettingsPage.RefreshAsync();
        }

        if (s == Section.Tools)
        {
            _ = Tools.RefreshAsync();
        }

        PageTitle.Visibility = s is Section.Conversations or Section.Overview or Section.Tools or Section.Settings ? Visibility.Collapsed : Visibility.Visible;
    }
}
