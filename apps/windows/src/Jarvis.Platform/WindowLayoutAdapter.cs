using System.Runtime.InteropServices;
using Jarvis.Domain;

namespace Jarvis.Platform;

/// <summary>Window placement of the foreground window and "minimize all / restore all" through plain Win32 (ADR-035). A layout is only reported when the system confirms it.</summary>
public sealed class WindowLayoutAdapter : IDeviceAdapter
{
    private const int SwMaximize = 3;
    private const int SwMinimize = 6;
    private const int SwRestore = 9;
    private const uint SwpNoZOrder = 0x0004;
    private const uint SwpNoActivate = 0x0010;
    private const int GwlExStyle = -20;
    private const long WsExToolWindow = 0x80;
    private const uint DwmwaCloaked = 14;
    private const int Tolerance = 24;

    private static readonly string[] ShellClasses = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Progman", "WorkerW"];

    private readonly List<nint> minimized = [];

    private delegate bool EnumProc(nint hwnd, nint lParam);

    public string Name => "device.window.layout";

    public Task<(string Previous, string Observed)> RunAsync(IReadOnlyList<(string Name, string Value)> args, CancellationToken ct)
    {
        var layout = args.Single(a => a.Name == "layout").Value;
        return Task.Run(() => Apply(layout), ct);
    }

    private static bool IsAppWindow(nint hwnd)
    {
        if (!IsWindowVisible(hwnd) || GetWindowTextLengthW(hwnd) == 0 || (GetWindowLongPtrW(hwnd, GwlExStyle).ToInt64() & WsExToolWindow) != 0)
        {
            return false;
        }

        if (DwmGetWindowAttribute(hwnd, DwmwaCloaked, out var cloaked, sizeof(uint)) == 0 && cloaked != 0)
        {
            return false;
        }

        return !IsShellWindow(hwnd);
    }

    private static bool IsShellWindow(nint hwnd)
    {
        var name = new char[64];
        var length = GetClassNameW(hwnd, ref name[0], name.Length);
        return ShellClasses.Contains(new string(name, 0, Math.Max(length, 0)), StringComparer.Ordinal);
    }

    private static string StateOf(nint hwnd) => IsIconic(hwnd) ? "minimized" : IsZoomed(hwnd) ? "maximized" : "normal";

    private static bool Near(int a, int b) => Math.Abs(a - b) <= Tolerance;

    private (string Previous, string Observed) Apply(string layout) => layout switch
    {
        "minimize_all" => MinimizeAll(),
        "restore_all" => RestoreAll(),
        _ => PlaceForeground(layout),
    };

    private static (string Previous, string Observed) PlaceForeground(string layout)
    {
        var hwnd = GetForegroundWindow();
        if (hwnd == 0 || IsShellWindow(hwnd) || !IsWindowVisible(hwnd))
        {
            throw new InvalidOperationException("no window to place");
        }

        var previous = StateOf(hwnd);
        if (layout == "maximize")
        {
            _ = ShowWindow(hwnd, SwMaximize);
            return (previous, IsZoomed(hwnd) ? "maximize" : "other");
        }

        var monitor = MonitorFromWindow(hwnd, 2);
        var info = new MonitorInfo { Size = (uint)Marshal.SizeOf<MonitorInfo>() };
        if (!GetMonitorInfoW(monitor, ref info))
        {
            throw new InvalidOperationException("no monitor information");
        }

        _ = ShowWindow(hwnd, SwRestore);
        var work = info.Work;
        var half = (work.Right - work.Left) / 2;
        var left = layout == "snap_left" ? work.Left : work.Left + half;
        if (!SetWindowPos(hwnd, 0, left, work.Top, half, work.Bottom - work.Top, SwpNoZOrder | SwpNoActivate))
        {
            throw new InvalidOperationException("window could not be placed");
        }

        _ = GetWindowRect(hwnd, out var now);
        var ok = Near(now.Left, left) && Near(now.Right, left + half) && Near(now.Top, work.Top) && Near(now.Bottom, work.Bottom);
        return (previous, ok ? layout : "other");
    }

    private (string Previous, string Observed) MinimizeAll()
    {
        var previous = $"{minimized.Count} minimized by JARVIS";
        var found = new List<nint>();
        _ = EnumWindows(
            (hwnd, _) =>
            {
                if (IsAppWindow(hwnd) && !IsIconic(hwnd))
                {
                    found.Add(hwnd);
                }

                return true;
            },
            0);
        foreach (var hwnd in found)
        {
            _ = ShowWindow(hwnd, SwMinimize);
            minimized.Add(hwnd);
        }

        return (previous, minimized.TrueForAll(h => !IsWindow(h) || IsIconic(h)) ? "minimize_all" : "other");
    }

    private (string Previous, string Observed) RestoreAll()
    {
        var previous = $"{minimized.Count} minimized by JARVIS";
        foreach (var hwnd in minimized.Where(h => IsWindow(h) && IsIconic(h)))
        {
            _ = ShowWindow(hwnd, SwRestore);
        }

        var ok = minimized.TrueForAll(h => !IsWindow(h) || !IsIconic(h));
        minimized.Clear();
        return (previous, ok ? "restore_all" : "other");
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MonitorInfo
    {
        public uint Size;
        public Rect Monitor;
        public Rect Work;
        public uint Flags;
    }

    [DllImport("user32.dll")]
    private static extern nint GetForegroundWindow();

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsWindowVisible(nint hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsWindow(nint hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsIconic(nint hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsZoomed(nint hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool ShowWindow(nint hwnd, int command);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowPos(nint hwnd, nint after, int x, int y, int cx, int cy, uint flags);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetWindowRect(nint hwnd, out Rect rect);

    [DllImport("user32.dll")]
    private static extern nint MonitorFromWindow(nint hwnd, uint flags);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetMonitorInfoW(nint monitor, ref MonitorInfo info);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumProc proc, nint lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowTextLengthW(nint hwnd);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassNameW(nint hwnd, ref char name, int max);

    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")]
    private static extern nint GetWindowLongPtrW(nint hwnd, int index);

    [DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(nint hwnd, uint attribute, out uint value, uint size);
}
