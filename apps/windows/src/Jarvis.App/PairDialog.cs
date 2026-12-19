using System.Globalization;
using Jarvis.Transport;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

/// <summary>Pairs this PC with the Core on the owner's Mac (reached over Tailscale) without the command line. The one-time code and the Core's fingerprint are shown by the Mac app; nothing secret is stored here beyond what <c>jarvis-device pair</c> already stores.</summary>
internal static class PairDialog
{
    /// <summary>Shows the dialog; returns true when the device was paired and the connection saved.</summary>
    public static async Task<bool> ShowAsync(XamlRoot root, string identityDir)
    {
        var host = new TextBox { Header = "Indirizzo del Core (IP Tailscale del Mac, 100.x.x.x)", PlaceholderText = "100.64.0.1" };
        var port = new TextBox { Header = "Porta", Text = "7443" };
        var fingerprint = new TextBox { Header = "Impronta del Core (SHA-256)", PlaceholderText = "mostrata nelle Impostazioni dell'app sul Mac" };
        var code = new TextBox { Header = "Codice di associazione (valido 5 minuti, una sola volta)" };
        var note = new TextBlock { TextWrapping = TextWrapping.Wrap };
        var panel = new StackPanel { Spacing = 8, MinWidth = 420 };
        foreach (var element in new UIElement[] { host, port, fingerprint, code, note })
        {
            panel.Children.Add(element);
        }

        var dialog = new ContentDialog
        {
            XamlRoot = root,
            Title = "Collega questo PC al Core",
            Content = panel,
            PrimaryButtonText = "Collega",
            CloseButtonText = "Più tardi",
            DefaultButton = ContentDialogButton.Primary,
        };
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            try
            {
                if (!int.TryParse(port.Text, NumberStyles.None, CultureInfo.InvariantCulture, out var p) || p is < 1 or > 65535 || host.Text.Trim().Length == 0 || fingerprint.Text.Trim().Length == 0 || code.Text.Trim().Length == 0)
                {
                    note.Text = "Compila tutti i campi: indirizzo, porta, impronta e codice.";
                    args.Cancel = true;
                    return;
                }

                var pin = PinnedChannel.NormalizeFingerprint(fingerprint.Text);
                using var device = new IdentityStore(identityDir).LoadOrCreate("jarvis-windows");
                var principal = await Pairing.PairAsync(host.Text.Trim(), p, pin, device, code.Text.Trim());
                new ConnectionConfig(host.Text.Trim(), p, pin, principal).Save(identityDir);
            }
            catch (Exception e) when (e is Grpc.Core.RpcException or ArgumentException or FormatException or IOException or InvalidOperationException or UnauthorizedAccessException or HttpRequestException)
            {
                note.Text = "Associazione non riuscita: controlla indirizzo, impronta e codice (il codice vale una volta sola) e che Tailscale sia attivo.";
                args.Cancel = true;
            }
            finally
            {
                deferral.Complete();
            }
        };
        return await dialog.ShowAsync() == ContentDialogResult.Primary;
    }
}
