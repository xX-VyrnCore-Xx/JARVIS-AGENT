using Vortice.Direct3D;
using Vortice.Direct3D12;
using Vortice.DXGI;

namespace Jarvis.Presence.D3D12;

public enum GpuKind { Hardware, Software, None }

/// <summary>What the probe found. <see cref="Kind"/> decides the quality ceiling: no D3D12 device at all means the XAML fallback, a software (WARP) adapter means the minimal tier.</summary>
public sealed record GpuProbeResult(GpuKind Kind, string AdapterName, ulong DedicatedVideoMemory, string? Failure);

/// <summary>A D3D12 device with one direct queue and a fence. Created on the best hardware adapter, else on WARP; never throws: failure is reported as a probe result so the client can fall back (REQ-WIN-002).</summary>
public sealed class GpuDevice : IDisposable
{
    private readonly ID3D12Fence _fence;
    private ulong _fenceValue;
    private readonly AutoResetEvent _event = new(false);

    private GpuDevice(ID3D12Device device, ID3D12CommandQueue queue, IDXGIFactory4 factory, GpuProbeResult info)
    {
        Device = device;
        Queue = queue;
        Factory = factory;
        Info = info;
        _fence = device.CreateFence(0);
    }

    public ID3D12Device Device { get; }

    public ID3D12CommandQueue Queue { get; }

    public IDXGIFactory4 Factory { get; }

    public GpuProbeResult Info { get; }

    public static GpuProbeResult Failed(string reason) => new(GpuKind.None, string.Empty, 0, reason);

    /// <summary>Tries hardware adapters (highest performance first), then WARP (only WARP when <paramref name="forceSoftware"/>). Returns null with the reason in <paramref name="failure"/> when nothing works.</summary>
    public static GpuDevice? TryCreate(bool allowSoftware, out GpuProbeResult failure, bool forceSoftware = false)
    {
        failure = Failed("not attempted");
        try
        {
            if (DXGI.CreateDXGIFactory2(false, out IDXGIFactory4? factory).Failure || factory is null)
            {
                failure = Failed("DXGI factory unavailable");
                return null;
            }

            using var f6 = factory.QueryInterfaceOrNull<IDXGIFactory6>();
            if (f6 is not null && !forceSoftware)
            {
                for (uint i = 0; f6.EnumAdapterByGpuPreference(i, GpuPreference.HighPerformance, out IDXGIAdapter1? a).Success && a is not null; i++)
                {
                    using (a)
                    {
                        if ((a.Description1.Flags & AdapterFlags.Software) == 0 && TryOn(factory, a, GpuKind.Hardware) is { } hw)
                        {
                            return hw;
                        }
                    }
                }
            }

            if (allowSoftware && factory.EnumWarpAdapter(out IDXGIAdapter1? warp).Success && warp is not null)
            {
                using (warp)
                {
                    if (TryOn(factory, warp, GpuKind.Software) is { } sw)
                    {
                        return sw;
                    }
                }
            }

            failure = Failed("no adapter supports Direct3D 12 feature level 11_0");
            factory.Dispose();
            return null;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException or InvalidOperationException or System.Runtime.InteropServices.COMException or SharpGen.Runtime.SharpGenException)
        {
            failure = Failed(e.GetType().Name + ": " + e.Message);
            return null;
        }
    }

    public ulong Signal()
    {
        _fenceValue++;
        Queue.Signal(_fence, _fenceValue);
        return _fenceValue;
    }

    public void Wait(ulong value)
    {
        if (_fence.CompletedValue < value)
        {
            _fence.SetEventOnCompletion(value, _event);
            _event.WaitOne();
        }
    }

    public void WaitIdle() => Wait(Signal());

    public void Dispose()
    {
        WaitIdle();
        _event.Dispose();
        _fence.Dispose();
        Queue.Dispose();
        Device.Dispose();
        Factory.Dispose();
    }

    private static GpuDevice? TryOn(IDXGIFactory4 factory, IDXGIAdapter1 adapter, GpuKind kind)
    {
        if (Vortice.Direct3D12.D3D12.D3D12CreateDevice(adapter, FeatureLevel.Level_11_0, out ID3D12Device? device).Failure || device is null)
        {
            return null;
        }

        var queue = device.CreateCommandQueue(new CommandQueueDescription(CommandListType.Direct));
        var d = adapter.Description1;
        return new GpuDevice(device, queue, factory, new GpuProbeResult(kind, d.Description, d.DedicatedVideoMemory, null));
    }
}
