using Jarvis.Domain;
using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

public sealed partial class DashboardView : UserControl
{
    private DashboardSession? _session;

    public DashboardView()
    {
        InitializeComponent();
        Note.Text = "Nessun dato: dispositivo non associato al Core.";
    }

    public PresenceView CoreView => Core;

    public void Attach(DashboardSession? session, string? unavailableReason)
    {
        _session = session;
        if (session is null)
        {
            Note.Text = unavailableReason ?? "Panoramica non disponibile.";
        }
    }

    public async Task RefreshAsync()
    {
        if (_session is null)
        {
            return;
        }

        await _session.RefreshAsync();
        Render();
    }

    public void Render()
    {
        if (_session is not { } s)
        {
            return;
        }

        var tiles = s.Tiles;
        var half = (tiles.Count + 1) / 2;
        LeftTiles.ItemsSource = tiles.Take(half).ToList();
        RightTiles.ItemsSource = tiles.Skip(half).ToList();
        AllTiles.ItemsSource = tiles;
        Note.Text = s.Note;
    }
}
