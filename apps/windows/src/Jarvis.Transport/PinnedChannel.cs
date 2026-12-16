using System.Net.Security;
using System.Security.Authentication;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using Grpc.Net.Client;

namespace Jarvis.Transport;

/// <summary>A malformed or mismatching fingerprint.</summary>
public sealed class PinException(string message) : Exception(message);

/// <summary>
/// gRPC over mutually authenticated TLS 1.3 with certificate pinning (REQ-IAM-001, REQ-DEP-002): the device presents its own
/// certificate and accepts the Core only if the SHA-256 of the Core's certificate is the one the owner gave it out of band.
/// No certificate authority and no system trust store are consulted.
/// </summary>
public static class PinnedChannel
{
    /// <summary>The server name the Core's certificate is issued for.</summary>
    public const string ServerName = "jarvis-core";

    /// <summary>
    /// Whether this OS's TLS stack can do TLS 1.3 as a client. The Core accepts nothing older. Windows 11 / Server 2022 (SChannel,
    /// build 20348+) and Linux (OpenSSL) can; Windows 10 and macOS (.NET has no TLS 1.3 there) cannot.
    /// </summary>
    public static bool Tls13Supported =>
        OperatingSystem.IsLinux() || (OperatingSystem.IsWindows() && Environment.OSVersion.Version.Build >= 20348);

    public static string NormalizeFingerprint(string fingerprint)
    {
        var f = fingerprint.Replace(":", "", StringComparison.Ordinal).Replace(" ", "", StringComparison.Ordinal).ToLowerInvariant();
        if (f.Length != 64 || !f.All(Uri.IsHexDigit))
        {
            throw new PinException("a fingerprint is 64 hexadecimal characters (SHA-256)");
        }

        return f;
    }

    /// <summary>Whether <paramref name="presented"/> is the pinned certificate (constant-time comparison of SHA-256).</summary>
    public static bool Matches(X509Certificate? presented, string pinnedHex)
    {
        if (presented is null)
        {
            return false;
        }

        var actual = SHA256.HashData(presented.GetRawCertData());
        return CryptographicOperations.FixedTimeEquals(actual, Convert.FromHexString(NormalizeFingerprint(pinnedHex)));
    }

    public static GrpcChannel Create(string host, int port, string serverFingerprintHex, DeviceIdentity device)
    {
        if (!Tls13Supported)
        {
            throw new PlatformNotSupportedException("this OS cannot negotiate TLS 1.3, which the Core requires (use Windows 11 or later)");
        }

        var pin = NormalizeFingerprint(serverFingerprintHex);
        var handler = new SocketsHttpHandler
        {
            EnableMultipleHttp2Connections = true,
            ConnectTimeout = TimeSpan.FromSeconds(10),
            SslOptions = new SslClientAuthenticationOptions
            {
                TargetHost = ServerName,
                EnabledSslProtocols = SslProtocols.Tls13,
                ClientCertificates = [device.Certificate],
                ApplicationProtocols = [SslApplicationProtocol.Http2],
                CertificateRevocationCheckMode = X509RevocationMode.NoCheck,
                RemoteCertificateValidationCallback = (_, cert, _, _) => Matches(cert, pin),
            },
        };
        return GrpcChannel.ForAddress($"https://{host}:{port}", new GrpcChannelOptions { HttpHandler = handler, DisposeHttpClient = true });
    }
}
