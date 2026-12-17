namespace Jarvis.App;

/// <summary>
/// One resident JARVIS per Windows session. A second launch asks the first to show itself; the installer and
/// uninstaller use <c>--quit</c> to ask the resident instance to exit cleanly before files are replaced or removed.
/// </summary>
internal static class SingleInstance
{
    /// <summary>The mutex name; the installer waits on the same name (AppMutex).</summary>
    public const string MutexName = "JarvisAppSingleInstance";

    public const string ShowSuffix = ".show";
    public const string QuitSuffix = ".quit";

    private static Mutex? mutex;
    private static EventWaitHandle? show;
    private static EventWaitHandle? quit;

    public static bool TryBecomePrimary()
    {
        mutex = new Mutex(true, MutexName, out var created);
        if (!created)
        {
            mutex.Dispose();
            mutex = null;
            return false;
        }

        show = new EventWaitHandle(false, EventResetMode.AutoReset, MutexName + ShowSuffix);
        quit = new EventWaitHandle(false, EventResetMode.AutoReset, MutexName + QuitSuffix);
        return true;
    }

    /// <summary>Signals the running instance, if any. Silent when none is running.</summary>
    public static void Signal(string suffix)
    {
        try
        {
            using var handle = EventWaitHandle.OpenExisting(MutexName + suffix);
            handle.Set();
        }
        catch (WaitHandleCannotBeOpenedException)
        {
        }
    }

    /// <summary>Runs <paramref name="onShow"/> / <paramref name="onQuit"/> on a background thread when another launch signals.</summary>
    public static void Listen(Action onShow, Action onQuit)
    {
        if (show is null || quit is null)
        {
            return;
        }

        var handles = new WaitHandle[] { show, quit };
        var thread = new Thread(() =>
        {
            while (true)
            {
                var which = WaitHandle.WaitAny(handles);
                if (which == 0)
                {
                    onShow();
                }
                else
                {
                    onQuit();
                }
            }
        })
        {
            IsBackground = true,
            Name = "jarvis-single-instance",
        };
        thread.Start();
    }
}
