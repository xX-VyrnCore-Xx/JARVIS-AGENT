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

        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        _window = new MainWindow();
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
