using Microsoft.Win32;

namespace Jarvis.Platform;

public enum MicAccess { Allowed, DeniedByUser, DeniedForDesktopApps, Unknown }

/// <summary>Reads Windows' own microphone privacy switches so a blocked microphone is reported as such instead of recording silence (REQ-WIN-003: denied capture produces an explicit unavailable state).</summary>
public static class MicrophoneAccessCheck
{
    private const string Key = @"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

    public static MicAccess Check()
    {
        try
        {
            using var root = Registry.CurrentUser.OpenSubKey(Key);
            if (root?.GetValue("Value") as string is "Deny")
            {
                return MicAccess.DeniedByUser;
            }

            using var desktop = root?.OpenSubKey("NonPackaged");
            return desktop?.GetValue("Value") as string is "Deny" ? MicAccess.DeniedForDesktopApps : root is null ? MicAccess.Unknown : MicAccess.Allowed;
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException or IOException)
        {
            return MicAccess.Unknown;
        }
    }

    public static string? Explain(MicAccess a) => a switch
    {
        MicAccess.DeniedByUser => "l'accesso al microfono è disattivato in Impostazioni di Windows › Privacy e sicurezza › Microfono",
        MicAccess.DeniedForDesktopApps => "le app desktop non possono usare il microfono (Impostazioni di Windows › Privacy e sicurezza › Microfono)",
        _ => null,
    };
}
