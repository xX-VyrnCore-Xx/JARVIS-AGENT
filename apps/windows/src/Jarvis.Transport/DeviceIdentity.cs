using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;

namespace Jarvis.Transport;

/// <summary>
/// The device's own certificate and key. Trust is the pinned fingerprint of this certificate, bound by the Core when a
/// pairing code is redeemed (REQ-IAM-001); there is no CA.
/// </summary>
public sealed class DeviceIdentity : IDisposable
{
    private DeviceIdentity(X509Certificate2 certificate) => Certificate = certificate;

    public X509Certificate2 Certificate { get; }

    /// <summary>SHA-256 of the DER certificate, lowercase hex (what the Core shows the owner for this device).</summary>
    public string FingerprintHex => Convert.ToHexStringLower(SHA256.HashData(Certificate.RawData));

    public static DeviceIdentity Generate(string name)
    {
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var request = new CertificateRequest($"CN={name}", key, HashAlgorithmName.SHA256);
        request.CertificateExtensions.Add(new X509KeyUsageExtension(X509KeyUsageFlags.DigitalSignature, critical: true));
        request.CertificateExtensions.Add(new X509EnhancedKeyUsageExtension(
            [new Oid("1.3.6.1.5.5.7.3.2")], critical: false));
        using var ephemeral = request.CreateSelfSigned(DateTimeOffset.UtcNow.AddMinutes(-5), DateTimeOffset.UtcNow.AddYears(5));
        // Re-import so the private key is usable by SChannel / the platform TLS stack (an ephemeral key is not on every OS).
        var pfx = ephemeral.Export(X509ContentType.Pfx);
        return new DeviceIdentity(X509CertificateLoader.LoadPkcs12(pfx, null, X509KeyStorageFlags.Exportable));
    }

    internal byte[] ExportPfx() => Certificate.Export(X509ContentType.Pfx);

    internal static DeviceIdentity FromPfx(byte[] pfx) =>
        new(X509CertificateLoader.LoadPkcs12(pfx, null, X509KeyStorageFlags.Exportable));

    public void Dispose() => Certificate.Dispose();
}

/// <summary>Protects the identity's private key at rest.</summary>
public interface ISecretProtector
{
    byte[] Protect(byte[] plain);

    byte[] Unprotect(byte[] sealedBytes);

    /// <summary>The right protector for this OS: DPAPI (current user) on Windows, a 0600 file elsewhere.</summary>
    static ISecretProtector Default() =>
        OperatingSystem.IsWindows() ? new DpapiProtector() : new OwnerOnlyFileProtector();
}

/// <summary>Windows Data Protection API, scoped to the signed-in user (REQ-WIN-004): the secret is unreadable from plain config.</summary>
[System.Runtime.Versioning.SupportedOSPlatform("windows")]
public sealed class DpapiProtector : ISecretProtector
{
    private static readonly byte[] Entropy = "jarvis.device.identity.v1"u8.ToArray();

    public byte[] Protect(byte[] plain) =>
        ProtectedData.Protect(plain, Entropy, DataProtectionScope.CurrentUser);

    public byte[] Unprotect(byte[] sealedBytes) =>
        ProtectedData.Unprotect(sealedBytes, Entropy, DataProtectionScope.CurrentUser);
}

/// <summary>Non-Windows hosts (development, tests): no sealing, but the file is created readable by the owner only.</summary>
public sealed class OwnerOnlyFileProtector : ISecretProtector
{
    public byte[] Protect(byte[] plain) => plain;

    public byte[] Unprotect(byte[] sealedBytes) => sealedBytes;
}

/// <summary>Keeps the device identity in one file, sealed by an <see cref="ISecretProtector"/>; creates it once and reuses it.</summary>
public sealed class IdentityStore(string directory, ISecretProtector? protector = null)
{
    private readonly ISecretProtector _protector = protector ?? ISecretProtector.Default();

    private string FilePath => Path.Combine(directory, "device.identity");

    public DeviceIdentity LoadOrCreate(string deviceName)
    {
        if (File.Exists(FilePath))
        {
            return DeviceIdentity.FromPfx(_protector.Unprotect(File.ReadAllBytes(FilePath)));
        }

        Directory.CreateDirectory(directory);
        var identity = DeviceIdentity.Generate(deviceName);
        var options = new FileStreamOptions { Mode = FileMode.CreateNew, Access = FileAccess.Write };
        if (!OperatingSystem.IsWindows())
        {
            options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        }

        using (var f = new FileStream(FilePath, options))
        {
            f.Write(_protector.Protect(identity.ExportPfx()));
        }

        return identity;
    }
}
