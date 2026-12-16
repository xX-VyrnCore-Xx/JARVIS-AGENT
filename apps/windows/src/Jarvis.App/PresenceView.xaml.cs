using System.Runtime.InteropServices;
using Jarvis.Domain;
using Jarvis.Presence;
using Jarvis.Presence.D3D12;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace Jarvis.App;

/// <summary>The holographic core. Hardware Direct3D 12 when available (full quality, adaptive), the WARP software adapter at minimal quality, and a plain XAML drawing when no adapter works at all; the caption always says which one is running (REQ-WIN-002).</summary>
public sealed partial class PresenceView : UserControl
{
    private readonly PresenceAnimator _animator = new();
    private readonly FramePacer _pacer = new();
    private Func<PresenceInputs> _inputs = () => new PresenceInputs();
    private Func<double> _level = () => 0;
    private GpuDevice? _gpu;
    private WindowRenderer? _renderer;
    private QualityTier _ceiling = QualityTier.Minimal;
    private string _mode = "Rendering non ancora avviato";
    private long _last;
    private bool _started;
    private bool _active;

    public PresenceView()
    {
        InitializeComponent();
        Loaded += (_, _) => Begin();
        Unloaded += (_, _) => End();
    }

    /// <summary>Where the state comes from: only real signals (see <see cref="PresenceSignals"/>).</summary>
    public void SetSource(Func<PresenceInputs> inputs) => _inputs = inputs;

    /// <summary>Playback loudness measured from audio really being played (0 when nothing plays).</summary>
    public void SetLevelSource(Func<double> level) => _level = level;

    /// <summary>The loop runs only while the page is shown, so a hidden core costs nothing.</summary>
    public bool Active
    {
        get => _active;
        set
        {
            _active = value;
            _last = 0;
        }
    }

    private void Begin()
    {
        if (_started)
        {
            return;
        }

        _started = true;
        _gpu = GpuDevice.TryCreate(allowSoftware: true, out var failure);
        if (_gpu is null)
        {
            UseFallback("Rendering semplificato: nessun adattatore DirectX 12 (" + failure.Failure + ")");
        }
        else
        {
            _ceiling = FramePacer.Ceiling(reduceMotion: false, lowPower: false, thermalPressure: false, gpuAvailable: _gpu.Info.Kind == GpuKind.Hardware);
            _mode = _gpu.Info.Kind == GpuKind.Hardware ? "DirectX 12 · " + _gpu.Info.AdapterName : "DirectX 12 software (WARP): qualità minima";
        }

        CompositionTarget.Rendering += OnFrame;
    }

    private void End()
    {
        CompositionTarget.Rendering -= OnFrame;
        _renderer?.Dispose();
        _renderer = null;
        _gpu?.Dispose();
        _gpu = null;
        _started = false;
    }

    private void UseFallback(string why)
    {
        _renderer?.Dispose();
        _renderer = null;
        _mode = why;
        Panel.Visibility = Visibility.Collapsed;
        Fallback.Visibility = Visibility.Visible;
    }

    private void OnPanelSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (_renderer is null)
        {
            return;
        }

        try
        {
            _renderer.Resize(PixelWidth(), PixelHeight());
        }
        catch (Exception ex) when (IsGraphicsFailure(ex))
        {
            UseFallback("Rendering semplificato: " + ex.Message);
        }
    }

    private int PixelWidth() => (int)(Panel.ActualWidth * Panel.CompositionScaleX);

    private int PixelHeight() => (int)(Panel.ActualHeight * Panel.CompositionScaleY);

    private static bool IsGraphicsFailure(Exception ex) => ex is COMException or InvalidOperationException or SharpGen.Runtime.SharpGenException;

    private void OnFrame(object? sender, object e)
    {
        var state = Jarvis.Domain.Presence.Derive(_inputs());
        _animator.SetState(state);
        _animator.SetAudioLevel(_level());
        Caption.Text = ItalianLabels.Of(state) + " · " + _mode;
        if (!_active)
        {
            return;
        }

        var now = System.Diagnostics.Stopwatch.GetTimestamp();
        var dt = _last == 0 ? 1.0 / 60 : System.Diagnostics.Stopwatch.GetElapsedTime(_last, now).TotalSeconds;
        _last = now;
        _animator.Step(dt);

        if (_gpu is null)
        {
            Tint(state);
            return;
        }

        try
        {
            if (_renderer is null && Panel.ActualWidth > 0 && Panel.ActualHeight > 0)
            {
                _renderer = new WindowRenderer(_gpu, WinRT.MarshalInspectable<SwapChainPanel>.FromManaged(Panel), PixelWidth(), PixelHeight());
            }

            if (_renderer is not null)
            {
                var ms = _renderer.RenderFrame(_animator, _pacer.Tier, Panel.CompositionScaleX);
                _pacer.Record(ms, _ceiling);
            }
        }
        catch (Exception ex) when (IsGraphicsFailure(ex))
        {
            UseFallback("Rendering semplificato: " + ex.Message);
        }
    }

    private void Tint(CoreVisualState s)
    {
        var c = s switch
        {
            CoreVisualState.SecurityAlert or CoreVisualState.Error => Color.FromArgb(255, 248, 113, 113),
            CoreVisualState.AwaitingApproval or CoreVisualState.Degraded => Color.FromArgb(255, 251, 191, 36),
            CoreVisualState.Offline or CoreVisualState.Suspended => Color.FromArgb(255, 110, 120, 130),
            _ => Color.FromArgb(255, 255, 209, 102),
        };
        var b = new SolidColorBrush(c);
        RingOuter.Stroke = b;
        RingMid.Stroke = b;
        RingCore.Fill = b;
        RingCore.Opacity = _animator.Current.Brightness;
    }
}
