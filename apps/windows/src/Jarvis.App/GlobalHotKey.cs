using System.Runtime.InteropServices;

namespace Jarvis.App;

/// <summary>A system-wide keyboard shortcut (RegisterHotKey) delivered to the main window.</summary>
internal sealed class GlobalHotKey : IDisposable
{
    public const uint Alt = 0x0001;
    public const uint Space = 0x20;

    private const uint WmHotKey = 0x0312;
    private const uint ModNoRepeat = 0x4000;
    private const int HotKeyId = 0x4A56; // "JV"
    private const nuint SubclassId = 0x4A56;

    private readonly nint hwnd;
    private readonly Action pressed;
    private readonly SubclassProc proc;
    private bool disposed;

    public GlobalHotKey(nint hwnd, uint modifiers, uint key, Action pressed)
    {
        this.hwnd = hwnd;
        this.pressed = pressed;
        proc = WindowProc;
        Registered = RegisterHotKey(hwnd, HotKeyId, modifiers | ModNoRepeat, key);
        if (Registered)
        {
            _ = SetWindowSubclass(hwnd, proc, SubclassId, 0);
        }
    }

    /// <summary>False when another program already owns the shortcut.</summary>
    public bool Registered { get; }

    public void Dispose()
    {
        if (disposed)
        {
            return;
        }

        disposed = true;
        if (Registered)
        {
            _ = RemoveWindowSubclass(hwnd, proc, SubclassId);
            _ = UnregisterHotKey(hwnd, HotKeyId);
        }
    }

    private delegate nint SubclassProc(nint hWnd, uint msg, nuint wParam, nint lParam, nuint id, nuint data);

    private nint WindowProc(nint hWnd, uint msg, nuint wParam, nint lParam, nuint id, nuint data)
    {
        if (msg == WmHotKey && (int)wParam == HotKeyId)
        {
            pressed();
            return 0;
        }

        return DefSubclassProc(hWnd, msg, wParam, lParam);
    }

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RegisterHotKey(nint hWnd, int id, uint modifiers, uint key);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UnregisterHotKey(nint hWnd, int id);

    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowSubclass(nint hWnd, SubclassProc proc, nuint id, nuint data);

    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RemoveWindowSubclass(nint hWnd, SubclassProc proc, nuint id);

    [DllImport("comctl32.dll")]
    private static extern nint DefSubclassProc(nint hWnd, uint msg, nuint wParam, nint lParam);
}
