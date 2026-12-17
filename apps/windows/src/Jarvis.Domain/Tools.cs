namespace Jarvis.Domain;

/// <summary>What the Core proposes for a tool call: the exact target, the effect (a diff for writes) and the digest an approval binds to.</summary>
public sealed record ToolProposal(string RunId, string Tool, string Target, string Risk, bool RequiresApproval, string State, string Diff, string ParamsDigest);

public sealed record ToolOutcome(string RunId, string State, string Output, bool Truncated, bool Redacted, bool PostconditionChecked, bool PostconditionOk, string Detail)
{
    public bool Succeeded => State == "SUCCEEDED";
}

public sealed record ToolRunInfo(string RunId, string Tool, string Target, string State, string Detail);

/// <summary>A tool the owner can start from the client. <see cref="Writes"/> tools always need an explicit confirmation.</summary>
public sealed record ToolDefinition(string Id, string Title, string Hint, bool Writes);

public static class ToolCatalog
{
    public static IReadOnlyList<ToolDefinition> All { get; } =
    [
        new("fs.list", "Elenca cartella", "Contenuto di una cartella", false),
        new("fs.tree", "Albero", "Cartelle e file sotto un percorso", false),
        new("fs.stat", "Info file", "Tipo, dimensione, data e impronta", false),
        new("fs.read", "Leggi file", "Contenuto di un file di testo", false),
        new("fs.search", "Cerca", "Testo nei nomi e nei file", false),
        new("fs.write", "Scrivi file", "Richiede la tua conferma sul cambiamento esatto", true),
    ];

    /// <summary>Italian word for the Core's risk level; an unknown level is shown as it came, never softened.</summary>
    public static string RiskLabel(string risk) => risk switch
    {
        "low" => "basso",
        "medium" => "medio",
        "high" => "alto",
        _ => risk,
    };
}

/// <summary>
/// The Core's <c>ToolService</c>. Every use is a durable run: Propose (validate, dry-run), Approve (bound to the exact arguments),
/// Execute (policy re-checked, applied, postcondition verified). The approval nonce never leaves the backend.
/// </summary>
public interface IToolBackend
{
    Task<ToolProposal> ProposeAsync(string tool, IReadOnlyList<(string Name, string Value)> args, CancellationToken ct);

    /// <summary>Approves the proposal and executes it in one step; for a proposal that needs no approval it only executes.</summary>
    Task<ToolOutcome> ExecuteAsync(ToolProposal proposal, bool approve, CancellationToken ct);

    Task CancelAsync(string runId, CancellationToken ct);

    Task<IReadOnlyList<ToolRunInfo>> ListRunsAsync(uint limit, CancellationToken ct);
}

/// <summary>
/// State of the tools page. A tool that changes something is never executed without <see cref="ConfirmAsync"/>, which the UI calls only
/// after the owner pressed the confirmation button in a modal that shows the target, the risk and the exact effect.
/// </summary>
public sealed class ToolSession(IToolBackend backend, ConnectionModel link, Func<DateTimeOffset>? clock = null)
{
    private readonly Func<DateTimeOffset> _now = clock ?? (() => DateTimeOffset.UtcNow);

    public ToolProposal? Proposal { get; private set; }

    public ToolOutcome? Outcome { get; private set; }

    public string? Note { get; private set; }

    public bool Busy { get; private set; }

    public IReadOnlyList<ToolRunInfo> Runs { get; private set; } = [];

    /// <summary>Asks the Core to validate and dry-run. A tool that needs no approval is NOT run here: the UI decides (reads run at once).</summary>
    public async Task<bool> ProposeAsync(string tool, IReadOnlyList<(string Name, string Value)> args, CancellationToken ct = default)
    {
        if (Busy)
        {
            return false;
        }

        Busy = true;
        Outcome = null;
        Note = null;
        Proposal = null;
        try
        {
            Proposal = await backend.ProposeAsync(tool, args, ct).ConfigureAwait(false);
            link.Confirmed(_now());
            return true;
        }
        catch (Exception e) when (Fail(e))
        {
            return false;
        }
        finally
        {
            Busy = false;
            await RefreshRunsAsync(ct).ConfigureAwait(false);
        }
    }

    /// <summary>Runs the pending proposal. Requires the owner's confirmation (the caller's responsibility) when <see cref="ToolProposal.RequiresApproval"/>.</summary>
    public async Task<bool> ConfirmAsync(CancellationToken ct = default)
    {
        if (Busy || Proposal is not { } p)
        {
            return false;
        }

        Busy = true;
        try
        {
            Outcome = await backend.ExecuteAsync(p, p.RequiresApproval, ct).ConfigureAwait(false);
            Proposal = null;
            Note = null;
            link.Confirmed(_now());
            return true;
        }
        catch (Exception e) when (Fail(e))
        {
            return false;
        }
        finally
        {
            Busy = false;
            await RefreshRunsAsync(ct).ConfigureAwait(false);
        }
    }

    /// <summary>The owner declined: the run is cancelled on the Core so the approval can never be used later.</summary>
    public async Task DiscardAsync(CancellationToken ct = default)
    {
        if (Proposal is not { } p)
        {
            return;
        }

        Proposal = null;
        Note = "Operazione annullata.";
        try
        {
            await backend.CancelAsync(p.RunId, ct).ConfigureAwait(false);
        }
        catch (Exception e) when (e is CoreUnavailableException or CoreRejectedException)
        {
            Note = "Operazione annullata qui, ma il Core non ha confermato l'annullamento: " + e.Message;
        }

        await RefreshRunsAsync(ct).ConfigureAwait(false);
    }

    /// <summary>The action log as the Core keeps it (real runs only).</summary>
    public async Task RefreshRunsAsync(CancellationToken ct = default)
    {
        try
        {
            Runs = await backend.ListRunsAsync(12, ct).ConfigureAwait(false);
        }
        catch (Exception e) when (e is CoreUnavailableException or CoreRejectedException)
        {
            // The log keeps what it had; the page says nothing new is known.
        }
    }

    private bool Fail(Exception e)
    {
        switch (e)
        {
            case CoreUnavailableException:
                link.Failed(_now());
                Note = "Il Core non è raggiungibile: nessuna operazione è stata eseguita.";
                return true;
            case CoreRejectedException r:
                Note = "Il Core ha rifiutato: " + r.Message;
                return true;
            default:
                return false;
        }
    }
}
