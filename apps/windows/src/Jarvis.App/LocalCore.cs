using System.Diagnostics;
using System.Text.Json;
using Grpc.Core;
using Grpc.Net.Client;
using Jarvis.Domain;
using Jarvis.Transport;
using Jarvis.V1;

namespace Jarvis.App;

/// <summary>
/// This PC's own Core (ADR-049): starts the private PostgreSQL and the Core that the installer ships, pairs the app with it the first
/// time, and stops both on exit. Nothing here needs the Mac: when the Mac Core is reachable the two exchange memory in the background.
/// </summary>
internal sealed class LocalCore : IDisposable
{
    private readonly LocalCorePaths _paths;
    private Process? _core;

    private LocalCore(LocalCorePaths paths)
    {
        _paths = paths;
    }

    /// <summary>A manager when this installation carries a Core and a database, null otherwise (a developer build pairs with a remote Core as before).</summary>
    public static LocalCore? TryCreate(string dataDir)
    {
        var paths = new LocalCorePaths(AppContext.BaseDirectory, dataDir);
        return paths.IsInstalled ? new LocalCore(paths) : null;
    }

    public LocalCorePaths Paths => _paths;

    /// <summary>Starts everything that is not running and returns the connection of the app to this PC's Core.</summary>
    public async Task<ConnectionConfig> StartAsync(string identityDir, CancellationToken ct = default)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(_paths.Keyring)!);
        Directory.CreateDirectory(_paths.Workspace);

        if (!File.Exists(_paths.Keyring))
        {
            await RunAsync(LocalCoreArgs.InitKeys(_paths), ct);
            try
            {
                // Seals the keyring under a key that only this Windows user can open (DPAPI).
                await RunAsync(LocalCoreArgs.WrapKeys(_paths), ct);
            }
            catch (InvalidOperationException ex)
            {
                CrashLog.Write("wrap-keys (the keyring stays owner-only but not sealed)", ex);
            }
        }

        var fingerprint = (await RunAsync(LocalCoreArgs.EnsureIdentity(_paths), ct)).Trim();
        var pg = PgEndpoint.Parse(await RunAsync(LocalCoreArgs.PgStart(_paths), ct))
            ?? throw new InvalidOperationException("il database privato non ha restituito porta e password");

        if (_core is null || _core.HasExited)
        {
            File.Delete(_paths.EndpointFile);
            var syncPeer = ReadSyncPeer();
            var info = new ProcessStartInfo(_paths.CoreExe) { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = _paths.DataDir };
            foreach (var a in LocalCoreArgs.Serve(_paths, pg, syncPeer, File.Exists(_paths.WebSearchKey)))
            {
                info.ArgumentList.Add(a);
            }

            _core = Process.Start(info) ?? throw new InvalidOperationException("il Core non è partito");
        }

        var endpoint = await WaitForEndpointAsync(ct);
        var existing = ConnectionConfig.Load(identityDir);
        if (existing is { Host: "127.0.0.1" } local && local.Port == LocalCorePaths.RemotePort && string.Equals(local.ServerFingerprint, fingerprint, StringComparison.OrdinalIgnoreCase))
        {
            return local;
        }

        // First run on this PC (or the Core's identity changed): pair the app with the local Core with a one-time code.
        using var device = new IdentityStore(identityDir).LoadOrCreate("jarvis-windows");
        var code = await CreatePairingCodeAsync(endpoint, ct);
        var principal = await Pairing.PairAsync("127.0.0.1", LocalCorePaths.RemotePort, fingerprint, device, code, ct);
        var config = new ConnectionConfig("127.0.0.1", LocalCorePaths.RemotePort, fingerprint, principal);
        config.Save(identityDir);
        return config;
    }

    /// <summary>Pairs this PC's Core with the Mac Core for memory sync. <paramref name="peer"/> is address:port@fingerprint, the code is the one the Mac app shows.</summary>
    public async Task LinkMacAsync(string peer, string code, CancellationToken ct = default)
    {
        var problem = SyncPeerRules.Validate(peer);
        if (problem is not null)
        {
            throw new ArgumentException(problem);
        }

        await RunAsync(LocalCoreArgs.SyncPair(_paths, peer, code), ct);
        Directory.CreateDirectory(_paths.DataDir);
        File.WriteAllText(_paths.SyncFile, JsonSerializer.Serialize(new { peer = peer.Trim() }));
    }

    /// <summary>Saves the web search key in this user's profile (the Core reads it at its next start).</summary>
    public void SaveWebSearchKey(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        var trimmed = key.Trim();
        if (trimmed.Length < 16 || trimmed.Any(char.IsWhiteSpace))
        {
            throw new ArgumentException("La chiave non sembra valida (almeno 16 caratteri, senza spazi).");
        }

        Directory.CreateDirectory(Path.GetDirectoryName(_paths.WebSearchKey)!);
        File.WriteAllText(_paths.WebSearchKey, trimmed);
    }

    /// <summary>Deletes the web search key.</summary>
    public void RemoveWebSearchKey() => File.Delete(_paths.WebSearchKey);

    /// <summary>Whether a web search key is saved.</summary>
    public bool HasWebSearchKey => File.Exists(_paths.WebSearchKey);

    /// <summary>Stops the Core and its database. The database is stopped last so the Core can finish what it writes.</summary>
    public void Dispose()
    {
        try
        {
            if (_core is { HasExited: false })
            {
                _core.Kill();
                _core.WaitForExit(5000);
            }

            _core?.Dispose();
            using var stop = Process.Start(new ProcessStartInfo(_paths.CoreExe, LocalCoreArgs.PgStop(_paths)) { UseShellExecute = false, CreateNoWindow = true });
            stop?.WaitForExit(15000);
        }
        catch (Exception ex) when (ex is InvalidOperationException or System.ComponentModel.Win32Exception or IOException)
        {
            CrashLog.Write("LocalCore.Dispose", ex);
        }
    }

    private string? ReadSyncPeer()
    {
        try
        {
            if (!File.Exists(_paths.SyncFile))
            {
                return null;
            }

            using var doc = JsonDocument.Parse(File.ReadAllText(_paths.SyncFile));
            var peer = doc.RootElement.TryGetProperty("peer", out var p) ? p.GetString() : null;
            return peer is not null && SyncPeerRules.Validate(peer) is null ? peer : null;
        }
        catch (Exception ex) when (ex is JsonException or IOException)
        {
            return null;
        }
    }

    private async Task<OwnerEndpoint> WaitForEndpointAsync(CancellationToken ct)
    {
        var until = DateTime.UtcNow.AddSeconds(90);
        while (DateTime.UtcNow < until)
        {
            ct.ThrowIfCancellationRequested();
            if (_core is { HasExited: true })
            {
                throw new InvalidOperationException("il Core si è fermato all'avvio (vedi crash.log)");
            }

            try
            {
                if (File.Exists(_paths.EndpointFile) && OwnerEndpoint.Parse(await File.ReadAllTextAsync(_paths.EndpointFile, ct)) is { } e)
                {
                    return e;
                }
            }
            catch (IOException)
            {
                // The Core is still writing it; try again.
            }

            await Task.Delay(300, ct);
        }

        throw new TimeoutException("il Core locale non è pronto dopo 90 secondi");
    }

    private static async Task<string> CreatePairingCodeAsync(OwnerEndpoint endpoint, CancellationToken ct)
    {
        using var channel = GrpcChannel.ForAddress("http://127.0.0.1:" + endpoint.Port);
        var headers = new Metadata { { "authorization", "Bearer " + endpoint.Token } };
        var client = new ControlService.ControlServiceClient(channel);
        var reply = await client.ApplyAsync(
            new ControlRequest { Action = ControlAction.CreatePairing, PrincipalId = LocalCorePaths.OwnerPrincipal, Reason = "the app pairs with the Core of this PC" },
            headers,
            DateTime.UtcNow.AddSeconds(15),
            ct);
        return reply.PairingCode;
    }

    private async Task<string> RunAsync(string[] args, CancellationToken ct)
    {
        var info = new ProcessStartInfo(_paths.CoreExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = _paths.DataDir,
        };
        info.Environment["PATH"] = _paths.PgBin + Path.PathSeparator + Environment.GetEnvironmentVariable("PATH");
        foreach (var a in args)
        {
            info.ArgumentList.Add(a);
        }

        using var p = Process.Start(info) ?? throw new InvalidOperationException("impossibile avviare " + args[0]);
        var output = p.StandardOutput.ReadToEndAsync(ct);
        var error = p.StandardError.ReadToEndAsync(ct);
        await p.WaitForExitAsync(ct);
        var text = await output;
        if (p.ExitCode != 0)
        {
            throw new InvalidOperationException(args[0] + " non riuscito: " + (await error).Trim());
        }

        return text;
    }
}
