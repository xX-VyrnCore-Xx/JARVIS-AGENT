using System.Text.Json;

namespace Jarvis.Transport;

/// <summary>Where this device is paired. Nothing secret: the server fingerprint is a public pin and the principal an identifier. The device key itself lives in the identity store, sealed by DPAPI.</summary>
public sealed record ConnectionConfig(string Host, int Port, string ServerFingerprint, string PrincipalId)
{
    public const string FileName = "connection.json";

    public static ConnectionConfig? Load(string directory)
    {
        var path = Path.Combine(directory, FileName);
        try
        {
            if (!File.Exists(path))
            {
                return null;
            }

            var c = JsonSerializer.Deserialize<ConnectionConfig>(File.ReadAllText(path));
            return c is { Host.Length: > 0, PrincipalId.Length: > 0, ServerFingerprint.Length: > 0, Port: > 0 and < 65536 } ? c : null;
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    public void Save(string directory)
    {
        Directory.CreateDirectory(directory);
        var path = Path.Combine(directory, FileName);
        var tmp = path + ".tmp";
        File.WriteAllText(tmp, JsonSerializer.Serialize(this));
        File.Move(tmp, path, overwrite: true);
    }
}
