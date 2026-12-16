using Jarvis.Domain;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace Jarvis.App;

public sealed partial class ChatView : UserControl
{
    private ChatSession? _session;
    private bool _updatingHistory;

    public ChatView()
    {
        InitializeComponent();
        SetEnabled(false);
    }

    /// <summary>Attaches the session (null when the device is not paired: the view then explains why and sends nothing).</summary>
    public void Attach(ChatSession? session, string? unavailableReason)
    {
        _session = session;
        if (session is null)
        {
            Notice.Text = unavailableReason ?? "Chat non disponibile.";
            Notice.Visibility = Visibility.Visible;
            SetEnabled(false);
            return;
        }

        session.LoadCache();
        SetEnabled(true);
        Render();
    }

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
        var send = _session.SendAsync(text);
        Render();
        await send;
        Render();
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
