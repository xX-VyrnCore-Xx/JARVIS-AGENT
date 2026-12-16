using System.Net;
using System.Security.Cryptography;
using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

/// <summary>A real local HTTP server on loopback serving bytes (a stand-in for the model host, never a mock of the downloader).</summary>
internal sealed class LocalFileServer : IDisposable
{
    private readonly HttpListener _l = new();
    private readonly Task _loop;

    public LocalFileServer(byte[] body, bool truncate = false)
    {
        var port = new Random().Next(20000, 40000);
        Url = $"http://127.0.0.1:{port}/model.bin";
        _l.Prefixes.Add($"http://127.0.0.1:{port}/");
        _l.Start();
        _loop = Task.Run(async () =>
        {
            try
            {
                while (_l.IsListening)
                {
                    var ctx = await _l.GetContextAsync();
                    var send = truncate ? body[..(body.Length / 2)] : body;
                    ctx.Response.ContentLength64 = send.Length;
                    await ctx.Response.OutputStream.WriteAsync(send);
                    ctx.Response.Close();
                }
            }
            catch (Exception e) when (e is HttpListenerException or ObjectDisposedException)
            {
            }
        });
    }

    public string Url { get; }

    public void Dispose()
    {
        _l.Stop();
        _l.Close();
        _loop.Wait(2000);
    }
}

public class ModelTests : IDisposable
{
    private readonly string _dir = Path.Combine(Path.GetTempPath(), "jarvis-models-" + Guid.NewGuid().ToString("N")[..8]);

    public void Dispose()
    {
        if (Directory.Exists(_dir))
        {
            Directory.Delete(_dir, true);
        }

        GC.SuppressFinalize(this);
    }

    private static SpeechModel For(byte[] body, string url, string? hash = null) =>
        new("test-model", "stt", "Test", url, hash ?? Convert.ToHexStringLower(SHA256.HashData(body)), body.Length, "MIT", "r1", string.Empty);

    private static OwnerConfirmation Yes(SpeechModel m) => new(m.Id, m.SizeBytes, m.Sha256);

    [Fact]
    public void The_registry_pins_revision_size_hash_and_license_for_every_entry_and_uses_https()
    {
        Assert.NotEmpty(SpeechModelRegistry.Entries);
        foreach (var m in SpeechModelRegistry.Entries)
        {
            Assert.Equal(64, m.Sha256.Length);
            Assert.All(m.Sha256, c => Assert.True(Uri.IsHexDigit(c)));
            Assert.True(m.SizeBytes > 1_000_000);
            Assert.StartsWith("https://", m.Url, StringComparison.Ordinal);
            Assert.Contains(m.Revision, m.Url, StringComparison.Ordinal);
            Assert.False(string.IsNullOrEmpty(m.License));
        }

        Assert.Equal(SpeechModelRegistry.Entries.Count, SpeechModelRegistry.Entries.Select(e => e.Id).Distinct().Count());
    }

    [Fact]
    public async Task A_confirmed_download_is_verified_installed_and_reported()
    {
        var body = RandomNumberGenerator.GetBytes(300_000);
        using var server = new LocalFileServer(body);
        var m = For(body, server.Url);
        long last = 0;
        var path = await new ModelDownloader(new HttpClient()).DownloadAsync(m, Yes(m), _dir, new Progress<DownloadProgress>(p => last = p.Received));
        Assert.Equal(body, await File.ReadAllBytesAsync(path));
        Assert.False(File.Exists(path + ".part"));
        Assert.True(await ModelDownloader.IsInstalledAsync(_dir, m));
        await Task.Delay(50);
        Assert.True(last > 0);
    }

    [Fact]
    public async Task A_wrong_hash_or_a_short_file_leaves_nothing_behind()
    {
        var body = RandomNumberGenerator.GetBytes(100_000);
        using (var server = new LocalFileServer(body))
        {
            var bad = For(body, server.Url, new string('0', 64));
            await Assert.ThrowsAsync<ModelIntegrityException>(() => new ModelDownloader(new HttpClient()).DownloadAsync(bad, Yes(bad), _dir));
        }

        using (var server = new LocalFileServer(body, truncate: true))
        {
            var m = For(body, server.Url);
            await Assert.ThrowsAsync<ModelIntegrityException>(() => new ModelDownloader(new HttpClient()).DownloadAsync(m, Yes(m), _dir));
        }

        Assert.Empty(Directory.GetFiles(_dir));
    }

    [Fact]
    public async Task Nothing_is_downloaded_without_a_matching_confirmation_or_over_plain_http_to_a_remote_host()
    {
        var body = new byte[10];
        var m = For(body, "http://127.0.0.1:1/x");
        var d = new ModelDownloader(new HttpClient());
        await Assert.ThrowsAsync<InvalidOperationException>(() => d.DownloadAsync(m, new OwnerConfirmation("other", m.SizeBytes, m.Sha256), _dir));
        await Assert.ThrowsAsync<InvalidOperationException>(() => d.DownloadAsync(m, new OwnerConfirmation(m.Id, 1, m.Sha256), _dir));
        var remote = m with { Url = "http://example.com/x" };
        await Assert.ThrowsAsync<InvalidOperationException>(() => d.DownloadAsync(remote, Yes(remote), _dir));
        Assert.False(Directory.Exists(_dir));
    }

    [Fact]
    public async Task A_file_with_the_right_size_but_wrong_content_is_not_considered_installed()
    {
        var body = RandomNumberGenerator.GetBytes(5000);
        var m = For(body, "https://example.invalid/m");
        Directory.CreateDirectory(_dir);
        await File.WriteAllBytesAsync(ModelDownloader.PathFor(_dir, m), RandomNumberGenerator.GetBytes(5000));
        Assert.False(await ModelDownloader.IsInstalledAsync(_dir, m));
    }
}
