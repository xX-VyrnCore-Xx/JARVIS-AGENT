using Microsoft.UI.Xaml.Controls;

namespace Jarvis.App;

/// <summary>The platform under the Core. The rings turn and glow only when the system allows animations.</summary>
public sealed partial class Pedestal : UserControl
{
    public Pedestal()
    {
        InitializeComponent();
        Loaded += (_, _) =>
        {
            if (new Windows.UI.ViewManagement.UISettings().AnimationsEnabled)
            {
                Spin.Begin();
                Breathe.Begin();
            }
        };
        Unloaded += (_, _) =>
        {
            Spin.Stop();
            Breathe.Stop();
        };
    }
}
