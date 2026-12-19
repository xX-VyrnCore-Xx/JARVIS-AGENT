using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

public class LocalCoreTests
{
    private static readonly LocalCorePaths Paths = new("C:\\Program Files\\JARVIS", "C:\\Users\\me\\AppData\\Local\\Jarvis");

    [Fact]
    public void The_core_is_started_on_loopback_with_no_secret_on_its_command_line()
    {
        var args = LocalCoreArgs.Serve(Paths, new PgEndpoint(54329, "C:\\data\\pg-password"), null);
        Assert.Equal("127.0.0.1", args[Array.IndexOf(args, "--pg-host") + 1]);
        Assert.Equal("127.0.0.1:7444", args[Array.IndexOf(args, "--remote-listen") + 1]);
        Assert.Equal("54329", args[Array.IndexOf(args, "--pg-port") + 1]);
        Assert.DoesNotContain("--sync-peer", args);
        Assert.All(args, a => Assert.DoesNotContain("token", a, StringComparison.OrdinalIgnoreCase));
        Assert.Equal(Paths.PgData, LocalCoreArgs.PgStart(Paths)[Array.IndexOf(LocalCoreArgs.PgStart(Paths), "--data-dir") + 1]);
    }

    [Fact]
    public void A_sync_peer_adds_exactly_its_own_flags()
    {
        var peer = "100.64.0.1:7443@" + new string('a', 64);
        var args = LocalCoreArgs.Serve(Paths, new PgEndpoint(1, "x"), peer);
        Assert.Equal(peer, args[Array.IndexOf(args, "--sync-peer") + 1]);
        Assert.Equal(Paths.SyncIdentity, args[Array.IndexOf(args, "--sync-identity-dir") + 1]);
        Assert.Equal("sync-peer", args[Array.IndexOf(args, "--sync-peer-principal") + 1]);
    }

    [Fact]
    public void What_the_core_prints_is_read_strictly()
    {
        Assert.Equal(new PgEndpoint(5432, "C:\\p"), PgEndpoint.Parse("{\"port\":5432,\"password_file\":\"C:\\\\p\"}"));
        Assert.Null(PgEndpoint.Parse("{\"port\":0,\"password_file\":\"x\"}"));
        Assert.Null(PgEndpoint.Parse("not json"));
        var token = new string('f', 64);
        Assert.Equal(new OwnerEndpoint(5000, token), OwnerEndpoint.Parse("{\"port\":5000,\"token\":\"" + token + "\"}"));
        Assert.Null(OwnerEndpoint.Parse("{\"port\":5000,\"token\":\"short\"}"));
    }

    [Fact]
    public void A_sync_peer_is_an_address_and_a_full_fingerprint()
    {
        Assert.Null(SyncPeerRules.Validate("100.64.0.1:7443@" + new string('0', 64)));
        Assert.NotNull(SyncPeerRules.Validate("100.64.0.1:7443"));
        Assert.NotNull(SyncPeerRules.Validate("100.64.0.1:7443@abc"));
        Assert.NotNull(SyncPeerRules.Validate("example.com:7443@" + new string('0', 64)));
        Assert.NotNull(SyncPeerRules.Validate("100.64.0.1:99999@" + new string('0', 64)));
    }

    [Fact]
    public void WebSearchIsPassedOnlyAsAFileAndOnlyWhenTheKeyIsSaved()
    {
        var off = LocalCoreArgs.Serve(Paths, new PgEndpoint(1, "x"), null);
        Assert.DoesNotContain("--web-search-key-file", off);

        var on = LocalCoreArgs.Serve(Paths, new PgEndpoint(1, "x"), null, webSearch: true);
        var at = Array.IndexOf(on, "--web-search-key-file");
        Assert.True(at >= 0);
        Assert.Equal(Paths.WebSearchKey, on[at + 1]);
        Assert.Contains("--web-search-accept-notice", on);
    }
}
