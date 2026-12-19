namespace Jarvis.Domain;

/// <summary>A setting this client asks the Core's host (the Mac) to change (ADR-048). Nothing is applied until the owner approves it there.</summary>
public sealed record SettingsChange(string Kind, string Workspace = "", string Token = "", string TelegramIds = "", string GithubUser = "", bool Enabled = false);

/// <summary>Checks a request before it leaves this machine, with the same rules the Core applies again on arrival. Returns an Italian message, or null when valid.</summary>
public static class SettingsRules
{
    public const int MaxToken = 512;

    public static string? Validate(SettingsChange c)
    {
        ArgumentNullException.ThrowIfNull(c);
        switch (c.Kind)
        {
            case "workspace":
                var p = c.Workspace.Trim();
                if (p.Length == 0 || p.Length > 1024 || p.Any(char.IsControl))
                {
                    return "Scrivi il percorso della cartella sul Mac (per esempio /Users/nome/Progetti).";
                }

                if (!p.StartsWith('/') || p == "/" || p.Split('/').Contains(".."))
                {
                    return "Il percorso deve essere assoluto, senza «..» e non la radice.";
                }

                return null;
            case "telegram":
                if (c.Enabled)
                {
                    var ids = c.TelegramIds.Split([',', ' '], StringSplitOptions.RemoveEmptyEntries);
                    if (ids.Length == 0 || !ids.All(i => long.TryParse(i, out var n) && n > 0))
                    {
                        return "Inserisci uno o più ID Telegram numerici, separati da virgola.";
                    }
                }

                return TokenProblem(c.Token);
            case "github":
                if (c.Enabled)
                {
                    var u = c.GithubUser.Trim();
                    if (u.Length is 0 or > 39 || !u.All(ch => ch is (>= 'a' and <= 'z') or (>= 'A' and <= 'Z') or (>= '0' and <= '9') or '-'))
                    {
                        return "Inserisci il nome utente GitHub (lettere, numeri e trattini).";
                    }
                }

                return TokenProblem(c.Token);
            case "weather":
                return null;
            default:
                return "Impostazione sconosciuta.";
        }
    }

    private static string? TokenProblem(string token) =>
        token.Length > MaxToken || token.Any(char.IsControl) ? "Il token non è valido." : null;
}
