using System.Security.Cryptography;

namespace Jarvis.Domain;

/// <summary>One downloadable speech model, pinned by revision, size and SHA-256 (SPEECH_MODEL_REGISTRY). Candidates, not a claim of installed availability or of quality: the owner chooses after listening and testing.</summary>
public sealed record SpeechModel(string Id, string Role, string Title, string Url, string Sha256, long SizeBytes, string License, string Revision, string Notes);

public static class SpeechModelRegistry
{
    private const string Rev = "5359861c739e955e79d9a303bcbc70fb988958b1";

    /// <summary>Whisper (whisper.cpp ggml files). Checksums and sizes were read from the Hugging Face file listing of the pinned revision; the files themselves are downloaded only by the owner.</summary>
    public static IReadOnlyList<SpeechModel> Entries { get; } =
    [
        new("whisper-large-v3-turbo-q5_0", "stt", "Whisper large-v3-turbo (quantizzato q5_0)",
            $"https://huggingface.co/ggerganov/whisper.cpp/resolve/{Rev}/ggml-large-v3-turbo-q5_0.bin",
            "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2", 574_041_195, "MIT", Rev,
            "Candidato bilanciato del registro; non ancora misurato su italiano e inglese su questo PC."),
        new("whisper-small-q5_1", "stt", "Whisper small (quantizzato q5_1)",
            $"https://huggingface.co/ggerganov/whisper.cpp/resolve/{Rev}/ggml-small-q5_1.bin",
            "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb", 190_085_487, "MIT", Rev,
            "Più leggero e veloce, meno accurato."),
    ];

    public static SpeechModel? Find(string id) => Entries.FirstOrDefault(e => e.Id == id);

    public static string FileName(SpeechModel m)
    {
        ArgumentNullException.ThrowIfNull(m);
        return m.Id + ".bin";
    }
}

public sealed class ModelIntegrityException(string message) : Exception(message);

/// <summary>The owner's explicit yes for exactly this model. It carries what was shown (id, size, hash), so a call cannot download something other than what was confirmed.</summary>
public sealed record OwnerConfirmation(string ModelId, long SizeBytes, string Sha256);

public readonly record struct DownloadProgress(long Received, long Total);

/// <summary>Downloads a registry model into <c>models/</c> only after an <see cref="OwnerConfirmation"/>, over HTTPS (plain HTTP only to a loopback host, for tests), verifying size and SHA-256 before the file appears under its final name. A partial or wrong file is deleted.</summary>
public sealed class ModelDownloader(HttpClient http)
{
    public static string PathFor(string directory, SpeechModel m) => Path.Combine(directory, SpeechModelRegistry.FileName(m));

    /// <summary>True when the file exists and matches the pinned hash (an existing file is trusted only after hashing it).</summary>
    public static async Task<bool> IsInstalledAsync(string directory, SpeechModel model, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(model);
        var path = PathFor(directory, model);
        if (!File.Exists(path) || new FileInfo(path).Length != model.SizeBytes)
        {
            return false;
        }

        await using var s = File.OpenRead(path);
        return string.Equals(Convert.ToHexStringLower(await SHA256.HashDataAsync(s, ct).ConfigureAwait(false)), model.Sha256, StringComparison.Ordinal);
    }

    public async Task<string> DownloadAsync(SpeechModel model, OwnerConfirmation confirmation, string directory, IProgress<DownloadProgress>? progress = null, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(confirmation);
        if (confirmation.ModelId != model.Id || confirmation.SizeBytes != model.SizeBytes || !string.Equals(confirmation.Sha256, model.Sha256, StringComparison.Ordinal))
        {
            throw new InvalidOperationException("The owner's confirmation does not match this model.");
        }

        var uri = new Uri(model.Url);
        if (uri.Scheme != Uri.UriSchemeHttps && !(uri.Scheme == Uri.UriSchemeHttp && uri.IsLoopback))
        {
            throw new InvalidOperationException("Models are downloaded over HTTPS only.");
        }

        Directory.CreateDirectory(directory);
        var final = PathFor(directory, model);
        var part = final + ".part";
        try
        {
            using var response = await http.GetAsync(uri, HttpCompletionOption.ResponseHeadersRead, ct).ConfigureAwait(false);
            response.EnsureSuccessStatusCode();
            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            long received = 0;
            await using (var src = await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false))
            await using (var dst = new FileStream(part, FileMode.Create, FileAccess.Write, FileShare.None, 1 << 16, useAsync: true))
            {
                var buf = new byte[1 << 16];
                int n;
                while ((n = await src.ReadAsync(buf, ct).ConfigureAwait(false)) > 0)
                {
                    received += n;
                    if (received > model.SizeBytes)
                    {
                        throw new ModelIntegrityException("The server sent more data than the pinned size.");
                    }

                    hash.AppendData(buf, 0, n);
                    await dst.WriteAsync(buf.AsMemory(0, n), ct).ConfigureAwait(false);
                    progress?.Report(new DownloadProgress(received, model.SizeBytes));
                }
            }

            if (received != model.SizeBytes)
            {
                throw new ModelIntegrityException($"Size mismatch: expected {model.SizeBytes}, received {received}.");
            }

            if (!string.Equals(Convert.ToHexStringLower(hash.GetHashAndReset()), model.Sha256, StringComparison.Ordinal))
            {
                throw new ModelIntegrityException("SHA-256 mismatch: the file is not the pinned model.");
            }

            File.Move(part, final, overwrite: true);
            return final;
        }
        catch
        {
            if (File.Exists(part))
            {
                File.Delete(part);
            }

            throw;
        }
    }
}
