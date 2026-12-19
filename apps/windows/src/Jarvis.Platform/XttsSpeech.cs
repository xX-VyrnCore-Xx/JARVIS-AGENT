using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using NAudio.Wave;

namespace Jarvis.Platform;

/// <summary>Optional local XTTS v2 voice (services/xtts). Settings come from <c>xtts.json</c> ({"port": 8765, "token": "…"}) in %LocalAppData%/Jarvis; absent or unreachable means "not available" and the caller uses the SAPI voice. Loopback only.</summary>
public sealed class XttsSpeech(int port, string token) : IDisposable
{
    private static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(60) };

    /// <summary>Reads the settings; null unless the token is non-empty and the port is a real one.</summary>
    public static XttsSpeech? Parse(string json)
    {
        try
        {
            using var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            var token = root.TryGetProperty("token", out var t) ? t.GetString() : null;
            var port = root.TryGetProperty("port", out var p) && p.TryGetInt32(out var n) ? n : 8765;
            return string.IsNullOrEmpty(token) || port is < 1024 or > 65535 ? null : new XttsSpeech(port, token);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    public static XttsSpeech? Load(string dataDir)
    {
        var file = Path.Combine(dataDir, "xtts.json");
        return File.Exists(file) ? Parse(File.ReadAllText(file)) : null;
    }

    /// <summary>The synthesized sentence, or null when XTTS is not running or refuses (the caller falls back).</summary>
    public async Task<SynthesizedAudio?> RenderAsync(string text, string language)
    {
        try
        {
            using var req = new HttpRequestMessage(HttpMethod.Post, $"http://127.0.0.1:{port}/tts")
            {
                Content = new StringContent(JsonSerializer.Serialize(new { text, language }), Encoding.UTF8, "application/json"),
            };
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
            using var resp = await Http.SendAsync(req).ConfigureAwait(false);
            if (!resp.IsSuccessStatusCode)
            {
                return null;
            }

            var bytes = await resp.Content.ReadAsByteArrayAsync().ConfigureAwait(false);
            using var reader = new WaveFileReader(new MemoryStream(bytes));
            var provider = reader.ToSampleProvider();
            var samples = new List<float>();
            var buf = new float[4096];
            int n;
            while ((n = provider.Read(buf, 0, buf.Length)) > 0)
            {
                for (var i = 0; i < n; i += reader.WaveFormat.Channels)
                {
                    samples.Add(buf[i]);
                }
            }

            return samples.Count == 0 ? null : new SynthesizedAudio([.. samples], reader.WaveFormat.SampleRate, "XTTS v2");
        }
        catch (Exception e) when (e is HttpRequestException or TaskCanceledException or InvalidDataException or FormatException)
        {
            return null;
        }
    }

    public void Dispose()
    {
    }
}
