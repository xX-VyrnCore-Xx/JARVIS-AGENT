using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace Jarvis.App;

public partial class App : Application
{
    private MainWindow? _window;

    public App()
    {
        var args = Environment.GetCommandLineArgs();
        if (args.Contains("--quit"))
        {
            // Used by the installer and uninstaller: ask the resident instance to exit, then leave.
            SingleInstance.Signal(SingleInstance.QuitSuffix);
            Environment.Exit(0);
        }

        if (!SingleInstance.TryBecomePrimary())
        {
            // JARVIS already lives in the notification area: bring it forward instead of starting a second one.
            SingleInstance.Signal(SingleInstance.ShowSuffix);
            Environment.Exit(0);
        }

        // A crash on open must leave a trace the owner can read instead of vanishing silently.
        UnhandledException += (_, e) =>
        {
            CrashLog.Write("UnhandledException", e.Exception);
            e.Handled = true;
        };
        AppDomain.CurrentDomain.UnhandledException += (_, e) => CrashLog.Write("AppDomain", e.ExceptionObject as Exception);
        TaskScheduler.UnobservedTaskException += (_, e) =>
        {
            CrashLog.Write("Task", e.Exception);
            e.SetObserved();
        };

        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        try
        {
            _window = new MainWindow();
        }
        catch (Exception ex)
        {
            CrashLog.Write("MainWindow", ex);
            throw;
        }

        var window = _window;
        var queue = DispatcherQueue.GetForCurrentThread();
        SingleInstance.Listen(() => queue.TryEnqueue(window.ShowFromTray), () => queue.TryEnqueue(window.QuitFromTray));

        // "--background" (used by the start-with-Windows entry) starts hidden in the notification area.
        if (!Environment.GetCommandLineArgs().Contains("--background"))
        {
            _window.Activate();
        }
    }
}
