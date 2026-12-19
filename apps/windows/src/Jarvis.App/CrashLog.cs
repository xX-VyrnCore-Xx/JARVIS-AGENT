using System.Text;

namespace Jarvis.App;

/// <summary>Writes start-up and unhandled failures to %LocalAppData%/Jarvis/crash.log (no secrets: only type, message and stack).</summary>
internal static class CrashLog
{
    public static string Path => System.IO.Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Jarvis", "crash.log");

    public static void Write(string where, Exception? ex)
    {
        try
        {
            Directory.CreateDirectory(System.IO.Path.GetDirectoryName(Path)!);
            var sb = new StringBuilder()
                .Append(DateTimeOffset.Now.ToString("u")).Append(' ').AppendLine(where)
                .AppendLine(ex?.ToString() ?? "(no exception)")
                .AppendLine();
            File.AppendAllText(Path, sb.ToString());
        }
        catch (Exception)
        {
            // Logging must never be the reason the app fails.
        }
    }
}
