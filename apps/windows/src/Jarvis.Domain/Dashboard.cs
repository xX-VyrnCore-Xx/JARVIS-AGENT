using System.Globalization;

namespace Jarvis.Domain;

public sealed record InferenceFacts(bool Configured, string Provider, string ModelId, bool ConnectorEnabled, ulong RequestsTotal, ulong RequestsLastMinute, uint InFlight);

public sealed record ConnectorFacts(string Host, uint Port, bool Enabled, IReadOnlyList<string> Purposes);

public sealed record EngineFacts(
    string Version, ulong UptimeSecs, uint DatabasePingMs, bool DatabaseOk, ulong Memories, uint AgentsApproved, uint AgentsTotal,
    uint GoalsActive, uint GoalsTotal, ulong ToolRuns24h, ulong AuditRecords, bool AutonomySuspended);

/// <summary>The latest recorded dataset benchmark as the Core read it from disk. Figures it does not report stay <c>null</c>.</summary>
public sealed record EvaluationDomainFacts(string Domain, bool HasEngine, double? Baseline, double? Rules, double? Trained, double? TestRules);

public sealed record EvaluationFacts(
    bool Available, string Reason, string DatasetName, string DatasetVersion, uint EvaluationsRecorded, string FineTuning,
    IReadOnlyList<EvaluationDomainFacts> Domains, IReadOnlyList<string> Regressions);

/// <summary>What <c>SystemService.Overview</c> says. Nothing here is computed or defaulted by the client.</summary>
public sealed record DashboardFacts(
    InferenceFacts Inference, IReadOnlyList<ConnectorFacts> Connectors, uint PendingApprovals,
    bool DatabaseSizeKnown, ulong DatabaseSizeBytes, EngineFacts Engine, EvaluationFacts? Evaluation = null);

public interface IDashboardBackend
{
    Task<DashboardFacts> OverviewAsync(CancellationToken ct);
}

public enum TileStatus { Neutral, Ok, Attention, Critical }

/// <summary>One dashboard card. The status is always also written out (<see cref="StatusLabel"/>), never encoded by colour alone (REQ-DS accessibility).</summary>
public sealed record DashboardTile(string Title, string Value, string? Detail, TileStatus Status)
{
    public string StatusLabel => Status switch
    {
        TileStatus.Ok => "OK",
        TileStatus.Attention => "Attenzione",
        TileStatus.Critical => "Problema",
        _ => "Info",
    };
}

public static class DashboardTiles
{
    private static readonly CultureInfo It = CultureInfo.GetCultureInfo("it-IT");

    public static string Uptime(ulong secs)
    {
        var t = TimeSpan.FromSeconds(secs);
        return t.TotalDays >= 1 ? $"{(int)t.TotalDays} g {t.Hours} h"
            : t.TotalHours >= 1 ? $"{t.Hours} h {t.Minutes} min"
            : $"{t.Minutes} min {t.Seconds} s";
    }

    public static string Bytes(ulong b)
    {
        string[] units = ["B", "KB", "MB", "GB", "TB"];
        var v = (double)b;
        var i = 0;
        while (v >= 1024 && i < units.Length - 1)
        {
            v /= 1024;
            i++;
        }

        return string.Create(It, $"{(i == 0 ? v.ToString("0", It) : v.ToString("0.0", It))} {units[i]}");
    }

    public static IReadOnlyList<DashboardTile> From(DashboardFacts f)
    {
        ArgumentNullException.ThrowIfNull(f);
        var e = f.Engine;
        var i = f.Inference;
        var tiles = new List<DashboardTile>
        {
            new("Core", "Versione " + e.Version, "Attivo da " + Uptime(e.UptimeSecs) + (e.AutonomySuspended ? " · autonomia sospesa" : string.Empty),
                e.AutonomySuspended ? TileStatus.Attention : TileStatus.Ok),
            e.DatabaseOk
                ? new("Database", $"Raggiungibile, {e.DatabasePingMs} ms", f.DatabaseSizeKnown ? "Dimensione " + Bytes(f.DatabaseSizeBytes) : "Dimensione non nota", TileStatus.Ok)
                : new("Database", "Non raggiungibile", null, TileStatus.Critical),
            !i.Configured
                ? new("Modello", "Non configurato", null, TileStatus.Neutral)
                : new("Modello", i.Provider + " · " + i.ModelId,
                    $"{i.RequestsTotal.ToString(It)} richieste in totale, {i.RequestsLastMinute.ToString(It)} nell'ultimo minuto, {i.InFlight} in corso"
                        + (i.ConnectorEnabled ? string.Empty : " · connettore non abilitato"),
                    i.ConnectorEnabled ? TileStatus.Ok : TileStatus.Attention),
            new("Approvazioni in attesa", f.PendingApprovals.ToString(It), null, f.PendingApprovals > 0 ? TileStatus.Attention : TileStatus.Ok),
            new("Memorie", e.Memories.ToString(It), "Solo non sensibili sono leggibili da questo dispositivo", TileStatus.Neutral),
            new("Agenti", $"{e.AgentsApproved} approvati su {e.AgentsTotal}", null, TileStatus.Neutral),
            new("Obiettivi", $"{e.GoalsActive} attivi su {e.GoalsTotal}", null, TileStatus.Neutral),
            new("Strumenti, ultime 24 ore", e.ToolRuns24h.ToString(It) + " esecuzioni", null, TileStatus.Neutral),
            new("Registro di audit", e.AuditRecords.ToString(It) + " record", null, TileStatus.Neutral),
        };
        tiles.Add(f.Connectors.Count == 0
            ? new("Connettori", "Nessuno configurato", null, TileStatus.Neutral)
            : new("Connettori", $"{f.Connectors.Count(c => c.Enabled)} abilitati su {f.Connectors.Count}",
                string.Join(" · ", f.Connectors.Select(c => $"{c.Host}:{c.Port}" + (c.Enabled ? string.Empty : " (disabilitato)"))), TileStatus.Neutral));
        tiles.Add(Evaluation(f.Evaluation));
        return tiles;
    }

    /// <summary>Ten-cell text bar; a figure the Core did not report is a dashed line, never an empty (0 %) bar.</summary>
    public static string Bar(double? v) =>
        v is { } x ? new string('█', (int)Math.Round(Math.Clamp(x, 0, 1) * 10)).PadRight(10, '░') : "──────────";

    private static string Pct(double? v) => v is { } x ? string.Create(It, $"{x * 100:0} %") : "—";

    public static DashboardTile Evaluation(EvaluationFacts? e)
    {
        if (e is null)
        {
            return new("Valutazione dataset", "Non riportata dal Core", null, TileStatus.Neutral);
        }

        if (!e.Available)
        {
            return new("Valutazione dataset", "Nessun benchmark registrato", e.Reason, TileStatus.Neutral);
        }

        var engines = e.Domains.Count(d => d.HasEngine);
        var lines = e.Domains.Where(d => d.HasEngine).Select(d => $"{d.Domain}\n  base   {Bar(d.Baseline)} {Pct(d.Baseline)}\n  regole {Bar(d.Rules)} {Pct(d.Rules)}\n  test   {Bar(d.TestRules)} {Pct(d.TestRules)}");
        var detail = $"{engines} domini con motore su {e.Domains.Count}, {e.EvaluationsRecorded} valutazioni registrate. {e.FineTuning}\n" + string.Join("\n", lines);
        return e.Regressions.Count > 0
            ? new("Valutazione dataset", $"{e.DatasetName} {e.DatasetVersion} · {e.Regressions.Count} regressioni", detail + "\nRegressioni: " + string.Join("; ", e.Regressions), TileStatus.Attention)
            : new("Valutazione dataset", $"{e.DatasetName} {e.DatasetVersion} · nessuna regressione", detail, TileStatus.Neutral);
    }
}

/// <summary>Holds the last real answer. While the Core is unreachable the old facts stay visible but are labelled as old, never refreshed or invented.</summary>
public sealed class DashboardSession(IDashboardBackend backend, ConnectionModel link, Func<DateTimeOffset>? clock = null)
{
    private readonly Func<DateTimeOffset> _now = clock ?? (() => DateTimeOffset.UtcNow);

    public DashboardFacts? Facts { get; private set; }

    public DateTimeOffset? FetchedAt { get; private set; }

    public string? LastError { get; private set; }

    public IReadOnlyList<DashboardTile> Tiles => Facts is { } f ? DashboardTiles.From(f) : [];

    /// <summary>Explains the state in words: no data yet, data from an earlier moment, or a refusal.</summary>
    public string Note =>
        LastError is { } e ? "Il Core ha rifiutato la richiesta: " + e
        : Facts is null ? (link.State == LinkKind.Online ? "Nessun dato ricevuto." : "Nessun dato: il Core non è raggiungibile.")
        : link.State == LinkKind.Online ? "Aggiornato alle " + FetchedAt!.Value.ToLocalTime().ToString("HH:mm:ss", CultureInfo.InvariantCulture)
        : "Dati non aggiornati: ultimo aggiornamento alle " + FetchedAt!.Value.ToLocalTime().ToString("HH:mm:ss", CultureInfo.InvariantCulture);

    public async Task RefreshAsync(CancellationToken ct = default)
    {
        try
        {
            Facts = await backend.OverviewAsync(ct).ConfigureAwait(false);
            FetchedAt = _now();
            LastError = null;
            link.Confirmed(_now());
        }
        catch (CoreUnavailableException)
        {
            link.Failed(_now());
        }
        catch (CoreRejectedException e)
        {
            LastError = e.Message;
        }
    }
}
