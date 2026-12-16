using Jarvis.Domain;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

public sealed partial class MainWindow : Window
{
    private readonly ConnectionModel _link = new();
    private readonly ShellModel _shell;
    private readonly DispatcherTimer _tick = new() { Interval = TimeSpan.FromSeconds(1) };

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
        }
    }
}
