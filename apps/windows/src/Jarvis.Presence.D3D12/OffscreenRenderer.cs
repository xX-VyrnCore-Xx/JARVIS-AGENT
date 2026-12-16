using Vortice.Direct3D12;
using Vortice.DXGI;
using Vortice.Mathematics;

namespace Jarvis.Presence.D3D12;

/// <summary>Renders the core into a texture and reads it back, with no window and no screen: the way the visuals are checked by tests and by <c>--render-core</c> style tools.</summary>
public sealed class OffscreenRenderer : IDisposable
{
    private const Format Fmt = Format.R8G8B8A8_UNorm;
    private readonly GpuDevice _gpu;
    private readonly CoreRenderer _renderer;
    private readonly ID3D12Resource _target;
    private readonly ID3D12Resource _readback;
    private readonly ID3D12DescriptorHeap _rtvHeap;
    private readonly ID3D12CommandAllocator _alloc;
    private readonly ID3D12GraphicsCommandList _list;
    private readonly uint _rowPitch;

    public OffscreenRenderer(GpuDevice gpu, int width, int height)
    {
        _gpu = gpu;
        Width = width;
        Height = height;
        var d = gpu.Device;
        _renderer = new CoreRenderer(gpu, Fmt);
        _target = d.CreateCommittedResource(
            new HeapProperties(HeapType.Default), HeapFlags.None,
            ResourceDescription.Texture2D(Fmt, (uint)width, (uint)height, 1, 1, 1, 0, ResourceFlags.AllowRenderTarget),
            ResourceStates.RenderTarget, new ClearValue(Fmt, new Color4(0.012f, 0.035f, 0.063f, 1f)));
        _rtvHeap = d.CreateDescriptorHeap(new DescriptorHeapDescription(DescriptorHeapType.RenderTargetView, 1));
        d.CreateRenderTargetView(_target, null, _rtvHeap.GetCPUDescriptorHandleForHeapStart());
        _rowPitch = (uint)((width * 4) + 255) / 256 * 256;
        _readback = d.CreateCommittedResource(new HeapProperties(HeapType.Readback), HeapFlags.None, ResourceDescription.Buffer(_rowPitch * (ulong)height), ResourceStates.CopyDest);
        _alloc = d.CreateCommandAllocator(CommandListType.Direct);
        _list = d.CreateCommandList<ID3D12GraphicsCommandList>(0, CommandListType.Direct, _alloc, null);
        _list.Close();
    }

    public int Width { get; }

    public int Height { get; }

    /// <summary>One frame as tightly packed RGBA bytes (row 0 = top).</summary>
    public byte[] Render(PresenceAnimator animator, QualityTier tier = QualityTier.Full)
    {
        ArgumentNullException.ThrowIfNull(animator);
        _alloc.Reset();
        _list.Reset(_alloc, null);
        var rtv = _rtvHeap.GetCPUDescriptorHandleForHeapStart();
        _list.ClearRenderTargetView(rtv, new Color4(0.012f, 0.035f, 0.063f, 1f));
        _renderer.Record(_list, rtv, Width, Height, animator.Uniforms(Width, Height, 1f), animator.ParticleCount((double)Width * Height, tier));
        _list.ResourceBarrierTransition(_target, ResourceStates.RenderTarget, ResourceStates.CopySource);
        var dst = new TextureCopyLocation(_readback, new PlacedSubresourceFootPrint { Offset = 0, Footprint = new SubresourceFootPrint(Fmt, (uint)Width, (uint)Height, 1, _rowPitch) });
        _list.CopyTextureRegion(dst, 0, 0, 0, new TextureCopyLocation(_target, 0), null);
        _list.ResourceBarrierTransition(_target, ResourceStates.CopySource, ResourceStates.RenderTarget);
        _list.Close();
        _gpu.Queue.ExecuteCommandList(_list);
        _gpu.WaitIdle();

        var pixels = new byte[Width * Height * 4];
        unsafe
        {
            void* p;
            _readback.Map(0, null, &p).CheckError();
            var src = new ReadOnlySpan<byte>(p, (int)(_rowPitch * (uint)Height));
            for (var y = 0; y < Height; y++)
            {
                src.Slice((int)(y * _rowPitch), Width * 4).CopyTo(pixels.AsSpan(y * Width * 4, Width * 4));
            }

            _readback.Unmap(0);
        }

        return pixels;
    }

    public void Dispose()
    {
        _gpu.WaitIdle();
        _list.Dispose();
        _alloc.Dispose();
        _readback.Dispose();
        _rtvHeap.Dispose();
        _target.Dispose();
        _renderer.Dispose();
    }
}
