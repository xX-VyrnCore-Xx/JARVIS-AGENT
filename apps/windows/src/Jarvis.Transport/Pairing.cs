using Jarvis.V1;

namespace Jarvis.Transport;

/// <summary>Redeems a one-time pairing code and lets a paired device revoke itself (the only calls an unpaired device may make).</summary>
public static class Pairing
{
    /// <summary>Binds this device's certificate to a principal on the Core. The code is single-use and valid for five minutes.</summary>
    public static async Task<string> PairAsync(string host, int port, string serverFingerprintHex, DeviceIdentity device, string code, CancellationToken ct = default)
    {
        using var channel = PinnedChannel.Create(host, port, serverFingerprintHex, device);
        var client = new PairingService.PairingServiceClient(channel);
        var r = await client.PairAsync(new PairRequest { PairingCode = code }, deadline: DateTime.UtcNow.AddSeconds(15), cancellationToken: ct).ConfigureAwait(false);
        return r.PrincipalId;
    }

    /// <summary>Ends this device's binding on the Core.</summary>
    public static async Task RevokeSelfAsync(string host, int port, string serverFingerprintHex, DeviceIdentity device, CancellationToken ct = default)
    {
        using var channel = PinnedChannel.Create(host, port, serverFingerprintHex, device);
        var client = new PairingService.PairingServiceClient(channel);
        await client.RevokeAsync(new RevokeDeviceRequest(), deadline: DateTime.UtcNow.AddSeconds(15), cancellationToken: ct).ConfigureAwait(false);
    }
}
