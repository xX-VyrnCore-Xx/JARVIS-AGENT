using System.Runtime.InteropServices;
using Jarvis.Transport;

namespace Jarvis.Transport.Tests;

/// <summary>A test that runs only on Windows and is reported as skipped (not passed) everywhere else.</summary>
public sealed class WindowsFactAttribute : FactAttribute
{
    public WindowsFactAttribute()
    {
        if (!RuntimeInformation.IsOSPlatform(OSPlatform.Windows))
        {
            Skip = "needs Windows (DPAPI)";
        }
    }
}

public class TransportTests : IDisposable
{
    private readonly string _dir = Path.Combine(Path.GetTempPath(), "jarvis-tt-" + Guid.NewGuid().ToString("N")[..8]);

    public void Dispose()
    {
        if (Directory.Exists(_dir))
        {
            Directory.Delete(_dir, recursive: true);
        }

        GC.SuppressFinalize(this);
    }

    [Fact]
    public void A_generated_identity_has_a_stable_sha256_fingerprint_and_a_usable_key()
    {
        using var id = DeviceIdentity.Generate("t");
        Assert.Equal(64, id.FingerprintHex.Length);
        Assert.Matches("^[0-9a-f]{64}$", id.FingerprintHex);
        Assert.True(id.Certificate.HasPrivateKey);
        using var other = DeviceIdentity.Generate("t");
        Assert.NotEqual(id.FingerprintHex, other.FingerprintHex);
    }

    [Fact]
    public void Only_the_pinned_certificate_matches()
    {
        using var core = DeviceIdentity.Generate("core");
        using var impostor = DeviceIdentity.Generate("core");
        Assert.True(PinnedChannel.Matches(core.Certificate, core.FingerprintHex));
        Assert.True(PinnedChannel.Matches(core.Certificate, core.FingerprintHex.ToUpperInvariant()));
        Assert.False(PinnedChannel.Matches(impostor.Certificate, core.FingerprintHex));
        Assert.False(PinnedChannel.Matches(null, core.FingerprintHex));
    }

    [Theory]
    [InlineData("")]
    [InlineData("abc")]
    [InlineData("zz00000000000000000000000000000000000000000000000000000000000000")]
    public void A_malformed_fingerprint_is_refused_instead_of_trusted(string bad)
    {
        Assert.Throws<PinException>(() => PinnedChannel.NormalizeFingerprint(bad));
    }

    [Fact]
    public void A_fingerprint_may_be_pasted_with_colons_or_spaces()
    {
        using var id = DeviceIdentity.Generate("x");
        var spaced = string.Join(":", Enumerable.Range(0, 32).Select(i => id.FingerprintHex.Substring(i * 2, 2)));
        Assert.Equal(id.FingerprintHex, PinnedChannel.NormalizeFingerprint(spaced));
    }

    [Fact]
    public void The_identity_is_created_once_and_reused_so_the_pairing_survives_restarts()
    {
        var store = new IdentityStore(_dir, new OwnerOnlyFileProtector());
        using var first = store.LoadOrCreate("dev");
        using var second = new IdentityStore(_dir, new OwnerOnlyFileProtector()).LoadOrCreate("dev");
        Assert.Equal(first.FingerprintHex, second.FingerprintHex);
        Assert.True(second.Certificate.HasPrivateKey);
    }

    [Fact]
    public void The_identity_file_is_readable_by_its_owner_only_on_unix()
    {
        if (OperatingSystem.IsWindows())
        {
            return; // Windows protects the file with DPAPI instead; see the Windows-only test
        }

        using var id = new IdentityStore(_dir, new OwnerOnlyFileProtector()).LoadOrCreate("dev");
        var mode = File.GetUnixFileMode(Path.Combine(_dir, "device.identity"));
        Assert.Equal(UnixFileMode.UserRead | UnixFileMode.UserWrite, mode);
    }

    [WindowsFact]
    public void On_Windows_no_file_in_the_identity_directory_contains_the_private_key_in_any_readable_form()
    {
        using var id = new IdentityStore(_dir).LoadOrCreate("dev");
        new ConnectionConfig("192.0.2.1", 7443, new string('a', 64), "owner").Save(_dir);
        using var ec = System.Security.Cryptography.X509Certificates.ECDsaCertificateExtensions.GetECDsaPrivateKey(id.Certificate)!;
        var d = ec.ExportParameters(true).D!;
        foreach (var file in Directory.GetFiles(_dir))
        {
            var bytes = File.ReadAllBytes(file);
            Assert.False(bytes.AsSpan().IndexOf(d) >= 0, file + " contains the raw private scalar");
            Assert.False(bytes.AsSpan().IndexOf(id.Certificate.Export(System.Security.Cryptography.X509Certificates.X509ContentType.Pfx)) >= 0, file + " contains the PFX");
            Assert.DoesNotContain("PRIVATE KEY", System.Text.Encoding.Latin1.GetString(bytes), StringComparison.Ordinal);
        }

        // The sealed file is bound to this user: a copy opened with the plain-file protector must not yield the identity.
        Assert.ThrowsAny<Exception>(() => System.Security.Cryptography.X509Certificates.X509CertificateLoader.LoadPkcs12(File.ReadAllBytes(Path.Combine(_dir, "device.identity")), null));
    }

    [WindowsFact]
    public void On_Windows_the_secret_on_disk_is_sealed_by_DPAPI_and_not_the_plain_key()
    {
        using var id = new IdentityStore(_dir).LoadOrCreate("dev");
        var onDisk = File.ReadAllBytes(Path.Combine(_dir, "device.identity"));
        Assert.NotEqual(id.Certificate.Export(System.Security.Cryptography.X509Certificates.X509ContentType.Pfx), onDisk);
    }

    [Fact]
    public void The_default_protector_is_dpapi_only_on_windows()
    {
        Assert.Equal(OperatingSystem.IsWindows(), ISecretProtector.Default() is DpapiProtector);
    }

    [Fact]
    public void A_host_without_tls13_refuses_to_connect_instead_of_falling_back()
    {
        using var id = DeviceIdentity.Generate("d");
        if (PinnedChannel.Tls13Supported)
        {
            using var ch = PinnedChannel.Create("127.0.0.1", 1, id.FingerprintHex, id);
            Assert.NotNull(ch);
        }
        else
        {
            Assert.Throws<PlatformNotSupportedException>(() => PinnedChannel.Create("127.0.0.1", 1, id.FingerprintHex, id));
        }
    }

    [Fact]
    public void Connection_config_round_trips_and_rejects_missing_or_damaged_files()
    {
        Assert.Null(ConnectionConfig.Load(_dir));
        var c = new ConnectionConfig("192.0.2.7", 7443, new string('a', 64), "local-owner");
        c.Save(_dir);
        Assert.Equal(c, ConnectionConfig.Load(_dir));
        File.WriteAllText(Path.Combine(_dir, ConnectionConfig.FileName), "{\"Host\":\"\",\"Port\":0}");
        Assert.Null(ConnectionConfig.Load(_dir));
        File.WriteAllText(Path.Combine(_dir, ConnectionConfig.FileName), "garbage");
        Assert.Null(ConnectionConfig.Load(_dir));
    }
}
