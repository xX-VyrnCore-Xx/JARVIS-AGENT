using System.Globalization;
using System.Text.Json;

namespace Jarvis.Domain;

/// <summary>Where this PC keeps its own Core and its private PostgreSQL (ADR-049). The installer ships both under the install folder; everything the owner creates lives under the data folder.</summary>
public sealed record LocalCorePaths(string InstallDir, string DataDir)
{
    /// <summary>The port of the Core's mutually authenticated listener on this PC (loopback only); the app pairs with it like with any Core.</summary>
    public const int RemotePort = 7444;

    /// <summary>The principal of the owner on this PC's Core.</summary>
    public const string OwnerPrincipal = "owner-windows";

    /// <summary>The principal the other Core pairs as to exchange memory (it may do nothing else).</summary>
    public const string SyncPrincipal = "sync-peer";

    public string CoreExe => Path.Combine(InstallDir, "core", "jarvis-core.exe");

    public string PgBin => Path.Combine(InstallDir, "postgres", "bin");

    public string PgData => Path.Combine(DataDir, "pgdata");

    public string PgState => Path.Combine(DataDir, "pgstate");

    public string Keyring => Path.Combine(DataDir, "keys", "keyring");

    public string CoreIdentity => Path.Combine(DataDir, "core-identity");

    public string SyncIdentity => Path.Combine(DataDir, "sync-identity");

    public string Workspace => Path.Combine(DataDir, "workspace");

    public string EndpointFile => Path.Combine(DataDir, "owner-endpoint.json");

    public string SyncFile => Path.Combine(DataDir, "sync.json");

    /// <summary>The web search key (ADR-050): a file in the user's profile, read by the Core itself, never on a command line.</summary>
    public string WebSearchKey => Path.Combine(DataDir, "secrets", "websearch.key");

    /// <summary>Whether this installation carries a Core and a database (a developer run from the build folder does not).</summary>
    public bool IsInstalled => File.Exists(CoreExe) && File.Exists(Path.Combine(PgBin, "initdb.exe"));
}

/// <summary>What <c>jarvis-core pg-start</c> prints: the loopback port of the private database and the owner-only file with its password.</summary>
public sealed record PgEndpoint(int Port, string PasswordFile)
{
    public static PgEndpoint? Parse(string json)
    {
        try
        {
            using var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            if (root.TryGetProperty("port", out var port) && port.TryGetInt32(out var p) && p is > 0 and < 65536
                && root.TryGetProperty("password_file", out var file) && file.GetString() is { Length: > 0 } f)
            {
                return new PgEndpoint(p, f);
            }
        }
        catch (JsonException)
        {
        }

        return null;
    }
}

/// <summary>What the Core publishes when it is ready: the loopback port of the owner's listener and the bearer token for it (an owner-only file; it changes at every start).</summary>
public sealed record OwnerEndpoint(int Port, string Token)
{
    public static OwnerEndpoint? Parse(string json)
    {
        try
        {
            using var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            if (root.TryGetProperty("port", out var port) && port.TryGetInt32(out var p) && p is > 0 and < 65536
                && root.TryGetProperty("token", out var token) && token.GetString() is { Length: >= 32 } t)
            {
                return new OwnerEndpoint(p, t);
            }
        }
        catch (JsonException)
        {
        }

        return null;
    }
}

/// <summary>The other Core this one exchanges memory with: <c>ip:port@fingerprint</c> as shown by the Mac app.</summary>
public static class SyncPeerRules
{
    /// <summary>Returns an Italian message, or null when <paramref name="peer"/> is well formed.</summary>
    public static string? Validate(string peer)
    {
        ArgumentNullException.ThrowIfNull(peer);
        var parts = peer.Trim().Split('@');
        if (parts.Length != 2 || parts[1].Length != 64 || !parts[1].All(Uri.IsHexDigit))
        {
            return "Scrivi l'altro Core come indirizzo:porta@impronta, con l'impronta di 64 caratteri esadecimali.";
        }

        var hostPort = parts[0].Split(':');
        if (hostPort.Length != 2 || !System.Net.IPAddress.TryParse(hostPort[0], out _)
            || !int.TryParse(hostPort[1], NumberStyles.None, CultureInfo.InvariantCulture, out var port) || port is < 1 or > 65535)
        {
            return "L'indirizzo deve essere un IP seguito da :porta (per esempio 100.64.0.1:7443).";
        }

        return null;
    }
}

/// <summary>The command lines for the Core and its database. Pure, so they can be checked without starting anything.</summary>
public static class LocalCoreArgs
{
    public static string[] InitKeys(LocalCorePaths p)
    {
        ArgumentNullException.ThrowIfNull(p);
        return ["init-keys", p.Keyring];
    }

    public static string[] WrapKeys(LocalCorePaths p)
    {
        ArgumentNullException.ThrowIfNull(p);
        return ["wrap-keys", p.Keyring];
    }

    public static string[] EnsureIdentity(LocalCorePaths p)
    {
        ArgumentNullException.ThrowIfNull(p);
        return ["ensure-identity", p.CoreIdentity];
    }

    public static string[] PgStart(LocalCorePaths p)
    {
        ArgumentNullException.ThrowIfNull(p);
        return ["pg-start", "--pg-bin", p.PgBin, "--data-dir", p.PgData, "--state-dir", p.PgState];
    }

    public static string[] PgStop(LocalCorePaths p)
    {
        ArgumentNullException.ThrowIfNull(p);
        return ["pg-stop", "--pg-bin", p.PgBin, "--data-dir", p.PgData];
    }

    public static string[] SyncPair(LocalCorePaths p, string peer, string code)
    {
        ArgumentNullException.ThrowIfNull(p);
        return ["sync-pair", "--peer", peer.Trim(), "--identity-dir", p.SyncIdentity, "--code", code.Trim(), "--principal", LocalCorePaths.SyncPrincipal];
    }

    /// <summary>The arguments of the running Core. Nothing secret is on the command line: the database password and the keyring are files the Core reads itself.</summary>
    public static string[] Serve(LocalCorePaths p, PgEndpoint pg, string? syncPeer, bool webSearch = false)
    {
        ArgumentNullException.ThrowIfNull(p);
        ArgumentNullException.ThrowIfNull(pg);
        List<string> args =
        [
            "--owner-endpoint-file", p.EndpointFile,
            "--pg-host", "127.0.0.1",
            "--pg-port", pg.Port.ToString(CultureInfo.InvariantCulture),
            "--pg-password-file", pg.PasswordFile,
            "--pg-user", "jarvis",
            "--key-file", p.Keyring,
            "--owner-principal", LocalCorePaths.OwnerPrincipal,
            "--workspace-root", p.Workspace,
            "--remote-listen", "127.0.0.1:" + LocalCorePaths.RemotePort.ToString(CultureInfo.InvariantCulture),
            "--identity-dir", p.CoreIdentity,
            "--sync-serve-principal", LocalCorePaths.SyncPrincipal,
        ];
        if (!string.IsNullOrWhiteSpace(syncPeer))
        {
            args.AddRange(["--sync-peer", syncPeer.Trim(), "--sync-identity-dir", p.SyncIdentity, "--sync-peer-principal", LocalCorePaths.SyncPrincipal]);
        }

        if (webSearch)
        {
            args.AddRange(["--web-search-key-file", p.WebSearchKey, "--web-search-accept-notice"]);
        }

        return [.. args];
    }
}
