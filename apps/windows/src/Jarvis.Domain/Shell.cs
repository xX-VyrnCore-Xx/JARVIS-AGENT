namespace Jarvis.Domain;

/// <summary>Italian UI strings for the shell (the owner's language); kept out of XAML so they are testable.</summary>
public static class ItalianLabels
{
    public static string Of(Section s) => s switch
    {
        Section.Overview => "Panoramica",
        Section.Conversations => "Conversazioni",
        Section.Workspace => "Spazio di lavoro",
        Section.Agents => "Agenti",
        Section.Tasks => "Attività",
        Section.Goals => "Obiettivi",
        Section.Automations => "Automazioni",
        Section.Memory => "Memoria",
        Section.Knowledge => "Conoscenza",
        Section.Tools => "Strumenti",
        Section.Integrations => "Integrazioni",
        Section.Intelligence => "Intelligenza",
        Section.Devices => "Dispositivi",
        Section.Security => "Sicurezza",
        Section.System => "Sistema",
        Section.Settings => "Impostazioni",
        _ => s.ToString(),
    };

    public static string Of(CoreVisualState s) => s switch
    {
        CoreVisualState.Standby => "A riposo",
        CoreVisualState.Listening => "In ascolto",
        CoreVisualState.Thinking => "Sta elaborando",
        CoreVisualState.Speaking => "Sta parlando",
        CoreVisualState.Executing => "Sta eseguendo",
        CoreVisualState.AwaitingApproval => "In attesa di approvazione",
        CoreVisualState.Degraded => "Funzionamento ridotto",
        CoreVisualState.Suspended => "Sospeso",
        CoreVisualState.SecurityAlert => "Allarme sicurezza",
        CoreVisualState.Error => "Errore",
        _ => "Non collegato",
    };

    public static string Of(LinkKind k) => k switch
    {
        LinkKind.Connecting => "Connessione in corso",
        LinkKind.Online => "Collegato al Core",
        LinkKind.Stale => "Risposta del Core in ritardo",
        LinkKind.Offline => "Core non raggiungibile",
        _ => k.ToString(),
    };
}

public sealed record NavigationEntry(Section Section, string Title, bool Available, string? UnavailableReason);

/// <summary>UI-independent state of the application shell: navigation list, selection and the link banner. No data is invented: unavailable sections say why.</summary>
public sealed class ShellModel
{
    private readonly ConnectionModel _link;

    public ShellModel(ConnectionModel link)
    {
        _link = link ?? throw new ArgumentNullException(nameof(link));
        Entries = Enum.GetValues<Section>()
            .Select(s =>
            {
                var a = Capabilities.Of(s);
                return new NavigationEntry(s, ItalianLabels.Of(s), a.Available, a.Reason);
            })
            .ToList();
    }

    public IReadOnlyList<NavigationEntry> Entries { get; }

    public Section Selected { get; private set; } = Section.Overview;

    public LinkKind Link => _link.State;

    /// <summary>Text for the connection banner; never claims Online without a confirmed answer.</summary>
    public string LinkText => ItalianLabels.Of(_link.State);

    public bool CommandsEnabled => _link.AllowsCommands;

    /// <summary>Selects a section; an unavailable one is refused so the UI cannot show a page that has no real content.</summary>
    public bool TrySelect(Section s)
    {
        if (!Capabilities.Of(s).Available)
        {
            return false;
        }

        Selected = s;
        return true;
    }
}
