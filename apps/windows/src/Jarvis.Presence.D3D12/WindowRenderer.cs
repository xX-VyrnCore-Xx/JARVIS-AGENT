using System.Runtime.InteropServices;
using Vortice.Direct3D12;
using Vortice.DXGI;
using Vortice.Mathematics;

namespace Jarvis.Presence.D3D12;

/// <summary>Draws the core into a composition swap chain attached to a XAML <c>SwapChainPanel</c>. The panel is passed as its COM pointer so this library stays free of WinUI types.</summary>
public sealed class WindowRenderer : IDisposable
{
    private const Format Fmt = Format.B8G8R8A8_UNorm;
    private const uint Buffers = 2;
    private static readonly Guid SwapChainPanelNative = new("63aad0b8-7c24-40ff-85a8-640d944cc325");

    private readonly GpuDevice _gpu;
    private readonly CoreRenderer _renderer;
    private readonly IDXGISwapChain3 _swapChain;
    private readonly ID3D12DescriptorHeap _rtvHeap;
    private readonly uint _rtvSize;
    private readonly ID3D12CommandAllocator[] _allocs = new ID3D12CommandAllocator[Buffers];
    private readonly ulong[] _frameFence = new ulong[Buffers];
    private readonly ID3D12GraphicsCommandList _list;
    private ID3D12Resource[] _buffers = [];
    private bool _disposed;

    public WindowRenderer(GpuDevice gpu, nint panelUnknown, int width, int height)
    {
        _gpu = gpu;
        Width = Math.Max(1, width);
        Height = Math.Max(1, height);
        var d = gpu.Device;
        _renderer = new CoreRenderer(gpu, Fmt);
        var desc = new SwapChainDescription1
        {
            Width = (uint)Width,
            Height = (uint)Height,
            Format = Fmt,
            BufferUsage = Usage.RenderTargetOutput,
            BufferCount = Buffers,
            SampleDescription = new SampleDescription(1, 0),
            Scaling = Scaling.Stretch,
            SwapEffect = SwapEffect.FlipSequential,
            // Opaque on purpose: some GPU/DWM combinations ignore the premultiplied alpha of a composition swap chain and show the
            // panel as a black square. The clear colour below matches the window background instead, so there is no edge to see.
            AlphaMode = AlphaMode.Ignore,
        };
        using var sc1 = gpu.Factory.CreateSwapChainForComposition(gpu.Queue, desc);
        _swapChain = sc1.QueryInterface<IDXGISwapChain3>();
        Attach(panelUnknown, _swapChain.NativePointer);
        _rtvHeap = d.CreateDescriptorHeap(new DescriptorHeapDescription(DescriptorHeapType.RenderTargetView, Buffers));
        _rtvSize = d.GetDescriptorHandleIncrementSize(DescriptorHeapType.RenderTargetView);
        for (var k = 0; k < _allocs.Length; k++)
        {
            _allocs[k] = d.CreateCommandAllocator(CommandListType.Direct);
        }

        _list = d.CreateCommandList<ID3D12GraphicsCommandList>(0, CommandListType.Direct, _allocs[0], null);
        _list.Close();
        CreateTargets();
    }

    public int Width { get; private set; }

    public int Height { get; private set; }

    public void Resize(int width, int height)
    {
        width = Math.Max(1, width);
        height = Math.Max(1, height);
        if (width == Width && height == Height)
        {
            return;
        }

        _gpu.WaitIdle();
        foreach (var b in _buffers)
        {
            b.Dispose();
        }

        _buffers = [];
        _swapChain.ResizeBuffers(Buffers, (uint)width, (uint)height, Fmt, SwapChainFlags.None).CheckError();
        Width = width;
        Height = height;
        CreateTargets();
    }

    /// <summary>Renders and presents one frame; returns the CPU+GPU wall time in milliseconds (the pacer's input).</summary>
    public double RenderFrame(PresenceAnimator animator, QualityTier tier, float scale)
    {
        ArgumentNullException.ThrowIfNull(animator);
        var t0 = System.Diagnostics.Stopwatch.GetTimestamp();
        var i = _swapChain.CurrentBackBufferIndex;
        var rtv = _rtvHeap.GetCPUDescriptorHandleForHeapStart();
        rtv.Ptr += (nuint)(i * _rtvSize);
        // Only this back buffer's previous frame must be finished: the CPU records the next frame while the GPU draws the last one.
        _gpu.Wait(_frameFence[i]);
        _allocs[i].Reset();
        _list.Reset(_allocs[i], null);
        _list.ResourceBarrierTransition(_buffers[i], ResourceStates.Present, ResourceStates.RenderTarget);
        _list.ClearRenderTargetView(rtv, new Color4(0.0157f, 0.047f, 0.082f, 1f));
        _renderer.Record(_list, rtv, Width, Height, animator.Uniforms(Width, Height, scale), animator.ParticleCount((double)Width * Height, tier));
        _list.ResourceBarrierTransition(_buffers[i], ResourceStates.RenderTarget, ResourceStates.Present);
        _list.Close();
        _gpu.Queue.ExecuteCommandList(_list);
        _swapChain.Present(1, PresentFlags.None).CheckError();
        _frameFence[i] = _gpu.Signal();
        return System.Diagnostics.Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _gpu.WaitIdle();
        foreach (var b in _buffers)
        {
            b.Dispose();
        }

        _list.Dispose();
        foreach (var a in _allocs)
        {
            a.Dispose();
        }

        _rtvHeap.Dispose();
        _swapChain.Dispose();
        _renderer.Dispose();
    }

    /// <summary>ISwapChainPanelNative::SetSwapChain is vtable slot 3 (after IUnknown's three).</summary>
    private static unsafe void Attach(nint panelUnknown, nint swapChain)
    {
        var hr = Marshal.QueryInterface(panelUnknown, in SwapChainPanelNative, out var native);
        Marshal.ThrowExceptionForHR(hr);
        try
        {
            var vtbl = *(void***)native;
            var setSwapChain = (delegate* unmanaged[Stdcall]<nint, nint, int>)vtbl[3];
            Marshal.ThrowExceptionForHR(setSwapChain(native, swapChain));
        }
        finally
        {
            Marshal.Release(native);
        }
    }

    private void CreateTargets()
    {
        _buffers = new ID3D12Resource[Buffers];
        var h = _rtvHeap.GetCPUDescriptorHandleForHeapStart();
        for (uint i = 0; i < Buffers; i++)
        {
            _buffers[i] = _swapChain.GetBuffer<ID3D12Resource>(i);
            _gpu.Device.CreateRenderTargetView(_buffers[i], null, h);
            h.Ptr += (nuint)_rtvSize;
        }
    }
}
