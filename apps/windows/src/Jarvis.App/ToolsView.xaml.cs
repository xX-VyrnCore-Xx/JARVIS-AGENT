using Jarvis.Domain;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

public sealed partial class ToolsView : UserControl
{
    private ToolSession? _session;

    public ToolsView()
    {
        InitializeComponent();
        foreach (var t in ToolCatalog.All)
        {
            ToolPicker.Items.Add(new ComboBoxItem { Content = t.Title, Tag = t });
        }

        ToolPicker.SelectedIndex = 0;
    }

    public void Attach(ToolSession? session, string? unavailableReason)
    {
        _session = session;
        // ADR-029: a paired device is read-only. The Core refuses Propose/Approve/Execute/Cancel on the remote listener,
        // so this page only shows the run log; changes are requested on the Core host.
        RunButton.IsEnabled = false;
        Note.Text = session is null
            ? unavailableReason ?? "Strumenti non disponibili."
            : "Da questo PC puoi consultare il registro delle esecuzioni. Le modifiche si richiedono sul computer che ospita il Core: qui il Core le rifiuta per progetto.";
    }

    public async Task RefreshAsync()
    {
        if (_session is null)
        {
            return;
        }

        await _session.RefreshRunsAsync();
        RenderHistory();
    }

    private ToolDefinition Current => (ToolDefinition)((ComboBoxItem)ToolPicker.SelectedItem).Tag;

    private void OnToolChanged(object sender, SelectionChangedEventArgs e)
    {
        var t = Current;
        Hint.Text = t.Hint;
        QueryBox.Visibility = t.Id == "fs.search" ? Visibility.Visible : Visibility.Collapsed;
        ContentBox.Visibility = t.Writes ? Visibility.Visible : Visibility.Collapsed;
        ExpectedBox.Visibility = t.Writes ? Visibility.Visible : Visibility.Collapsed;
        RunButton.Content = t.Writes ? "Prepara la modifica" : "Esegui";
    }

    private async void OnRun(object sender, RoutedEventArgs e)
    {
        if (_session is not { } s)
        {
            return;
        }

        var tool = Current;
        var args = new List<(string, string)> { ("path", PathBox.Text.Trim()) };
        if (tool.Id == "fs.search")
        {
            args.Add(("query", QueryBox.Text));
        }

        if (tool.Writes)
        {
            args.Add(("content", ContentBox.Text));
            args.Add(("expected", ExpectedBox.Text.Trim()));
        }

        RunButton.IsEnabled = false;
        try
        {
            if (await s.ProposeAsync(tool.Id, args) && s.Proposal is { } p)
            {
                if (!p.RequiresApproval)
                {
                    await s.ConfirmAsync();
                }
                else if (await AskAsync(p))
                {
                    await s.ConfirmAsync();
                }
                else
                {
                    await s.DiscardAsync();
                }
            }
        }
        finally
        {
            RunButton.IsEnabled = true;
            Render();
        }
    }

    /// <summary>The confirmation modal: exact target, risk and effect; "Annulla" is the default so Enter or Esc never approves.</summary>
    private async Task<bool> AskAsync(ToolProposal p)
    {
        var body = new StackPanel { Spacing = 8, MaxWidth = 640 };
        body.Children.Add(new TextBlock { Text = "Rischio: " + ToolCatalog.RiskLabel(p.Risk), FontWeight = Microsoft.UI.Text.FontWeights.SemiBold });
        body.Children.Add(new TextBlock { Text = "Bersaglio: " + p.Target, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
        body.Children.Add(new TextBlock { Text = "Cambiamento esatto:", Opacity = 0.8 });
        body.Children.Add(new ScrollViewer
        {
            MaxHeight = 280,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
            Content = new TextBlock
            {
                Text = string.IsNullOrEmpty(p.Diff) ? "(il Core non ha fornito un'anteprima)" : p.Diff,
                FontFamily = new Microsoft.UI.Xaml.Media.FontFamily("Cascadia Mono, Consolas"),
                IsTextSelectionEnabled = true,
            },
        });
        body.Children.Add(new TextBlock { Text = "Impronta " + (p.ParamsDigest.Length > 12 ? p.ParamsDigest[..12] : p.ParamsDigest), Opacity = 0.6, FontSize = 11 });
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = "Confermare questa operazione?",
            Content = body,
            PrimaryButtonText = "Conferma ed esegui",
            CloseButtonText = "Annulla",
            DefaultButton = ContentDialogButton.Close,
        };
        return await dialog.ShowAsync() == ContentDialogResult.Primary;
    }

    private void Render()
    {
        if (_session is not { } s)
        {
            return;
        }

        Note.Text = s.Note ?? string.Empty;
        if (s.Outcome is { } o)
        {
            OutcomePanel.Visibility = Visibility.Visible;
            OutcomeTitle.Text = o.Succeeded ? "Completato" : "Non completato: " + o.State;
            OutcomeDetail.Text = (o.Detail + (o.Truncated ? " Risultato troncato: restringi il percorso o la ricerca." : string.Empty)).Trim();
            OutputBox.Text = o.Output;
        }
        else
        {
            OutcomePanel.Visibility = Visibility.Collapsed;
        }

        RenderHistory();
    }

    private void RenderHistory()
    {
        History.Items.Clear();
        if (_session is null || _session.Runs.Count == 0)
        {
            History.Items.Add("Nessuna ancora.");
            return;
        }

        foreach (var r in _session.Runs)
        {
            History.Items.Add($"{r.Tool} · {r.Target} · {r.State.ToLowerInvariant().Replace('_', ' ')}");
        }
    }
}
