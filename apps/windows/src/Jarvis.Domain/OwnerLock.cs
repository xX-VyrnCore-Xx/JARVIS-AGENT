namespace Jarvis.Domain;

public enum VerifyOutcome { Verified, Denied, Cancelled, Unavailable }

/// <summary>Result of asking the owner to prove presence (Windows Hello). <see cref="Reason"/> is shown as is.</summary>
public sealed record VerifyResult(VerifyOutcome Outcome, string? Reason = null);

public interface IOwnerVerifier
{
    /// <summary>Whether a verification could be shown at all (Hello set up, device present).</summary>
    Task<VerifyResult> CheckAvailabilityAsync();

    Task<VerifyResult> VerifyAsync(string message, CancellationToken ct);
}

/// <summary>Optional lock of the app window: after an idle period the content is hidden until the owner verifies. It can only be switched on when verification is really available, and never claims to be on otherwise (REQ-WIN-004). It protects the screen, not the Core: wake and unlock never authorize privileged actions.</summary>
public sealed class OwnerLock(IOwnerVerifier verifier, Func<DateTimeOffset> clock, TimeSpan idleLimit)
{
    private DateTimeOffset _lastActivity = clock();

    public bool Enabled { get; private set; }

    public bool IsLocked { get; private set; }

    public string? Notice { get; private set; }

    /// <summary>Restores a saved choice at start: starts locked when it was on and verification is still possible; if not, it stays off and says why.</summary>
    public async Task RestoreAsync(bool wasEnabled)
    {
        if (!wasEnabled)
        {
            return;
        }

        var avail = await verifier.CheckAvailabilityAsync().ConfigureAwait(false);
        if (avail.Outcome != VerifyOutcome.Verified)
        {
            Notice = "Blocco dell'app spento: " + (avail.Reason ?? "Windows Hello non disponibile");
            return;
        }

        Enabled = true;
        IsLocked = true;
    }

    public async Task<bool> EnableAsync(CancellationToken ct = default)
    {
        var avail = await verifier.CheckAvailabilityAsync().ConfigureAwait(false);
        if (avail.Outcome != VerifyOutcome.Verified)
        {
            Notice = "Impossibile attivare il blocco: " + (avail.Reason ?? "Windows Hello non disponibile");
            return false;
        }

        var r = await verifier.VerifyAsync("Attiva il blocco di JARVIS", ct).ConfigureAwait(false);
        if (r.Outcome != VerifyOutcome.Verified)
        {
            Notice = "Blocco non attivato: " + (r.Reason ?? "verifica non riuscita");
            return false;
        }

        Enabled = true;
        Notice = null;
        Touch();
        return true;
    }

    /// <summary>Turning protection off needs the same proof as turning it on.</summary>
    public async Task<bool> DisableAsync(CancellationToken ct = default)
    {
        if (!Enabled)
        {
            return true;
        }

        var r = await verifier.VerifyAsync("Disattiva il blocco di JARVIS", ct).ConfigureAwait(false);
        if (r.Outcome != VerifyOutcome.Verified)
        {
            Notice = "Blocco non disattivato: " + (r.Reason ?? "verifica non riuscita");
            return false;
        }

        Enabled = false;
        IsLocked = false;
        Notice = null;
        return true;
    }

    public async Task<bool> UnlockAsync(CancellationToken ct = default)
    {
        if (!IsLocked)
        {
            return true;
        }

        var r = await verifier.VerifyAsync("Sblocca JARVIS", ct).ConfigureAwait(false);
        if (r.Outcome != VerifyOutcome.Verified)
        {
            Notice = r.Outcome == VerifyOutcome.Cancelled ? "Sblocco annullato." : "Sblocco non riuscito: " + (r.Reason ?? "verifica rifiutata");
            return false;
        }

        IsLocked = false;
        Notice = null;
        Touch();
        return true;
    }

    /// <summary>Call on owner input. Ignored while locked.</summary>
    public void Touch()
    {
        if (!IsLocked)
        {
            _lastActivity = clock();
        }
    }

    public void Lock()
    {
        if (Enabled)
        {
            IsLocked = true;
        }
    }

    /// <summary>Locks when the owner has been idle too long.</summary>
    public void Tick()
    {
        if (Enabled && !IsLocked && clock() - _lastActivity >= idleLimit)
        {
            IsLocked = true;
        }
    }
}

public enum WorkerRole { Service, InteractiveAgent }

public enum SessionConnectState { Active, Connected, Disconnected, Other }

/// <summary>Facts about where a worker runs, read from the OS.</summary>
public sealed record DesktopFacts(uint SessionId, SessionConnectState Connect, bool InputDesktopAccessible);

public sealed record WorkerAvailability(bool Available, string? Reason)
{
    /// <summary>GUI automation and screen capture are only for the interactive agent in an unlocked, connected user session. The Windows service (Session 0) never does them (REQ-WIN-005).</summary>
    public static WorkerAvailability ForDesktopAutomation(WorkerRole role, DesktopFacts facts)
    {
        ArgumentNullException.ThrowIfNull(facts);
        if (role == WorkerRole.Service || facts.SessionId == 0)
        {
            return new(false, "Sessione di servizio (Session 0): nessuna automazione dell'interfaccia.");
        }

        if (facts.Connect is SessionConnectState.Disconnected)
        {
            return new(false, "Sessione utente disconnessa.");
        }

        if (!facts.InputDesktopAccessible)
        {
            return new(false, "Desktop bloccato o schermata sicura attiva.");
        }

        return facts.Connect is SessionConnectState.Active or SessionConnectState.Connected ? new(true, null) : new(false, "Sessione utente non attiva.");
    }
}
