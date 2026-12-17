using System.Runtime.InteropServices;

namespace Jarvis.App;

/// <summary>
/// Notification-area icon built directly on the Win32 shell API (no extra dependency, no web shell).
/// It subclasses the main window to receive the icon's mouse messages and shows a small native menu.
/// </summary>
internal sealed class TrayIcon : IDisposable
{
    private const uint CallbackMessage = 0x8001; // WM_APP + 1
    private const uint WmLButtonUp = 0x0202;
    private const uint WmRButtonUp = 0x0205;
    private const uint WmContextMenu = 0x007B;
    private const uint WmEndSession = 0x0016;
    private const uint WmNull = 0;
    private const uint NimAdd = 0;
    private const uint NimModify = 1;
    private const uint NimDelete = 2;
    private const uint NifMessage = 1;
    private const uint NifIcon = 2;
    private const uint NifTip = 4;
    private const uint MfString = 0;
    private const uint MfSeparator = 0x800;
    private const uint TpmRightButton = 0x2;
    private const uint TpmReturnCmd = 0x100;
    private const int IdOpen = 1;
    private const int IdQuit = 2;
    private const nuint SubclassId = 0x4A52; // "JR"

    private readonly nint hwnd;
    private readonly Action open;
    private readonly Action quit;
    private readonly SubclassProc proc;
    private readonly uint taskbarCreated;
    private nint icon;
    private bool added;
    private bool disposed;

    public TrayIcon(nint hwnd, string tooltip, Action open, Action quit)
    {
        this.hwnd = hwnd;
        this.open = open;
        this.quit = quit;
        Tooltip = tooltip;
        proc = WindowProc;
        taskbarCreated = RegisterWindowMessageW("TaskbarCreated");
        icon = LoadAppIcon();
        _ = SetWindowSubclass(hwnd, proc, SubclassId, 0);
        Add();
    }

    public string Tooltip { get; }

    public void Dispose()
    {
        if (disposed)
        {
            return;
        }

        disposed = true;
        Remove();
        _ = RemoveWindowSubclass(hwnd, proc, SubclassId);
        if (icon != 0)
        {
            _ = DestroyIcon(icon);
            icon = 0;
        }
    }

    private delegate nint SubclassProc(nint hWnd, uint msg, nuint wParam, nint lParam, nuint id, nuint data);

    private static nint LoadAppIcon()
    {
        // The executable carries the application icon generated at packaging time; fall back to the stock one.
        var exe = Environment.ProcessPath;
        if (exe is not null && ExtractIconExW(exe, 0, out _, out var small, 1) > 0 && small != 0)
        {
            return small;
        }

        return CopyIcon(LoadIconW(0, 32512));
    }

    private void Add()
    {
        var data = NewData();
        added = Shell_NotifyIconW(NimAdd, ref data);
    }

    private void Remove()
    {
        if (!added)
        {
            return;
        }

        var data = NewData();
        _ = Shell_NotifyIconW(NimDelete, ref data);
        added = false;
    }

    private NotifyIconData NewData() => new()
    {
        Size = (uint)Marshal.SizeOf<NotifyIconData>(),
        Hwnd = hwnd,
        Id = 1,
        Flags = NifMessage | NifIcon | NifTip,
        CallbackMessage = CallbackMessage,
        Icon = icon,
        Tip = Tooltip,
        Info = string.Empty,
        InfoTitle = string.Empty,
    };

    private nint WindowProc(nint hWnd, uint msg, nuint wParam, nint lParam, nuint id, nuint data)
    {
        if (msg == CallbackMessage)
        {
            var mouse = (uint)((long)lParam & 0xFFFF);
            if (mouse == WmLButtonUp)
            {
                open();
            }
            else if (mouse is WmRButtonUp or WmContextMenu)
            {
                ShowMenu();
            }

            return 0;
        }

        if (msg == taskbarCreated)
        {
            // Explorer restarted: the icon is gone and must be added again.
            added = false;
            Add();
        }
        else if (msg == WmEndSession && wParam != 0)
        {
            // Windows is closing the app (shutdown, or the installer's Restart Manager): leave without a trace.
            Remove();
            quit();
        }

        return DefSubclassProc(hWnd, msg, wParam, lParam);
    }

    private void ShowMenu()
    {
        var menu = CreatePopupMenu();
        if (menu == 0)
        {
            return;
        }

        try
        {
            _ = AppendMenuW(menu, MfString, IdOpen, "Apri JARVIS");
            _ = AppendMenuW(menu, MfSeparator, 0, null);
            _ = AppendMenuW(menu, MfString, IdQuit, "Esci da JARVIS");
            _ = GetCursorPos(out var point);
            _ = SetForegroundWindow(hwnd);
            var choice = TrackPopupMenu(menu, TpmRightButton | TpmReturnCmd, point.X, point.Y, 0, hwnd, 0);
            _ = PostMessageW(hwnd, WmNull, 0, 0);
            if (choice == IdOpen)
            {
                open();
            }
            else if (choice == IdQuit)
            {
                quit();
            }
        }
        finally
        {
            _ = DestroyMenu(menu);
        }
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct NotifyIconData
    {
        public uint Size;
        public nint Hwnd;
        public uint Id;
        public uint Flags;
        public uint CallbackMessage;
        public nint Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string Tip;
        public uint State;
        public uint StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
        public string Info;
        public uint TimeoutOrVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)]
        public string InfoTitle;
        public uint InfoFlags;
        public Guid Item;
        public nint BalloonIcon;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Point
    {
        public int X;
        public int Y;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool Shell_NotifyIconW(uint message, ref NotifyIconData data);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern uint ExtractIconExW(string file, int index, out nint large, out nint small, uint count);

    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowSubclass(nint hWnd, SubclassProc proc, nuint id, nuint data);

    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RemoveWindowSubclass(nint hWnd, SubclassProc proc, nuint id);

    [DllImport("comctl32.dll")]
    private static extern nint DefSubclassProc(nint hWnd, uint msg, nuint wParam, nint lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern uint RegisterWindowMessageW(string name);

    [DllImport("user32.dll")]
    private static extern nint LoadIconW(nint instance, nint name);

    [DllImport("user32.dll")]
    private static extern nint CopyIcon(nint icon);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool DestroyIcon(nint icon);

    [DllImport("user32.dll")]
    private static extern nint CreatePopupMenu();

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AppendMenuW(nint menu, uint flags, nuint id, string? text);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool DestroyMenu(nint menu);

    [DllImport("user32.dll")]
    private static extern int TrackPopupMenu(nint menu, uint flags, int x, int y, int reserved, nint hWnd, nint rect);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetCursorPos(out Point point);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetForegroundWindow(nint hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessageW(nint hWnd, uint msg, nuint wParam, nint lParam);
}
