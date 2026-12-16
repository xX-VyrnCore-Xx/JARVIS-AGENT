using System.Runtime.InteropServices;
using Jarvis.Domain;

namespace Jarvis.Platform;

/// <summary>Reads, from the OS, where this process runs: session id, connection state of that session, and whether the input desktop can be opened (it cannot while the workstation is locked or a secure desktop is shown). Feeds <see cref="WorkerAvailability"/>.</summary>
public static partial class DesktopSessionProbe
{
    private const int WtsConnectStateClass = 8;
    private const uint DesktopSwitchDesktop = 0x0100;

    public static DesktopFacts Read()
    {
        _ = ProcessIdToSessionId((uint)Environment.ProcessId, out var session);
        return new DesktopFacts(session, ConnectState(session), InputDesktopAccessible());
    }

    private static SessionConnectState ConnectState(uint session)
    {
        if (!WTSQuerySessionInformationW(IntPtr.Zero, session, WtsConnectStateClass, out var buffer, out _))
        {
            return SessionConnectState.Other;
        }

        try
        {
            return Marshal.ReadInt32(buffer) switch
            {
                0 => SessionConnectState.Active,
                1 => SessionConnectState.Connected,
                4 => SessionConnectState.Disconnected,
                _ => SessionConnectState.Other,
            };
        }
        finally
        {
            WTSFreeMemory(buffer);
        }
    }

    private static bool InputDesktopAccessible()
    {
        var desktop = OpenInputDesktop(0, false, DesktopSwitchDesktop);
        if (desktop == IntPtr.Zero)
        {
            return false;
        }

        _ = CloseDesktop(desktop);
        return true;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ProcessIdToSessionId(uint processId, out uint sessionId);

    [LibraryImport("wtsapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool WTSQuerySessionInformationW(IntPtr server, uint sessionId, int infoClass, out IntPtr buffer, out uint bytes);

    [LibraryImport("wtsapi32.dll")]
    private static partial void WTSFreeMemory(IntPtr memory);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial IntPtr OpenInputDesktop(uint flags, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint access);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseDesktop(IntPtr desktop);
}
