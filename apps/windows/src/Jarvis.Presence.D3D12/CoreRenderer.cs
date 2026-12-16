using System.Runtime.InteropServices;
using Vortice.Direct3D;
using Vortice.Direct3D12;
using Vortice.DXGI;
using Vortice.Mathematics;

namespace Jarvis.Presence.D3D12;

/// <summary>The scene's pipelines and per-frame recording. It draws into any render target view of the given format, so the same code serves the window's swap chain and the offscreen render used by tests.</summary>
public sealed class CoreRenderer : IDisposable
{
    private readonly GpuDevice _gpu;
    private readonly ID3D12RootSignature _root;
    private readonly ID3D12PipelineState _field;
    private readonly ID3D12PipelineState _particles;
    private readonly ID3D12Resource _seeds;

    public CoreRenderer(GpuDevice gpu, Format targetFormat)
    {
        _gpu = gpu;
        var d = gpu.Device;
        RootParameter1[] parameters =
        [
            new RootParameter1(new RootConstants(0, 0, 16), ShaderVisibility.All),
            new RootParameter1(RootParameterType.ShaderResourceView, new RootDescriptor1(0, 0, RootDescriptorFlags.DataStatic), ShaderVisibility.Vertex),
        ];
        _root = d.CreateRootSignature(new VersionedRootSignatureDescription(new RootSignatureDescription1(RootSignatureFlags.None, parameters)));

        var vsField = Compile("FieldVS", "vs_5_1");
        var psField = Compile("FieldPS", "ps_5_1");
        var vsPart = Compile("ParticleVS", "vs_5_1");
        var psPart = Compile("ParticlePS", "ps_5_1");
        _field = Pipeline(d, vsField, psField, targetFormat);
        _particles = Pipeline(d, vsPart, psPart, targetFormat);

        var seeds = Jarvis.Presence.ParticleSeeds.Generate();
        _seeds = d.CreateCommittedResource(new HeapProperties(HeapType.Upload), HeapFlags.None, ResourceDescription.Buffer((ulong)(seeds.Length * sizeof(float))), ResourceStates.GenericRead);
        unsafe
        {
            void* p;
            _seeds.Map(0, null, &p).CheckError();
            seeds.AsSpan().CopyTo(new Span<float>(p, seeds.Length));
            _seeds.Unmap(0);
        }
    }

    /// <summary>Records one frame into an open command list whose target is already in the render-target state.</summary>
    public void Record(ID3D12GraphicsCommandList cl, CpuDescriptorHandle rtv, int width, int height, float[] uniforms, int particleCount)
    {
        ArgumentNullException.ThrowIfNull(cl);
        ArgumentNullException.ThrowIfNull(uniforms);
        cl.OMSetRenderTargets(rtv);
        cl.RSSetViewport(new Viewport(0, 0, width, height, 0, 1));
        cl.RSSetScissorRect(width, height);
        cl.SetGraphicsRootSignature(_root);
        cl.IASetPrimitiveTopology(PrimitiveTopology.TriangleList);
        unsafe
        {
            fixed (float* u = uniforms)
            {
                cl.SetGraphicsRoot32BitConstants(0, 16, (nint)u, 0);
            }
        }

        cl.SetPipelineState(_field);
        cl.DrawInstanced(3, 1, 0, 0);
        cl.SetPipelineState(_particles);
        cl.SetGraphicsRootShaderResourceView(1, _seeds.GPUVirtualAddress);
        cl.DrawInstanced(6, (uint)particleCount, 0, 0);
    }

    public void Dispose()
    {
        _seeds.Dispose();
        _particles.Dispose();
        _field.Dispose();
        _root.Dispose();
    }

    private static byte[] Compile(string entry, string profile)
    {
        Vortice.D3DCompiler.Compiler.Compile(CoreShaders.Source, [], entry, "core.hlsl", profile, out var blob, out var error);
        if (blob is null)
        {
            var msg = error is null ? "unknown error" : Marshal.PtrToStringAnsi(error.BufferPointer) ?? "unknown error";
            error?.Dispose();
            throw new InvalidOperationException($"HLSL {entry} ({profile}) failed: {msg}");
        }

        using (blob)
        {
            error?.Dispose();
            return blob.AsBytes();
        }
    }

    private ID3D12PipelineState Pipeline(ID3D12Device d, byte[] vs, byte[] ps, Format format)
    {
        var add = new RenderTargetBlendDescription(true, false, Blend.One, Blend.One, BlendOperation.Add, Blend.One, Blend.One, BlendOperation.Add, LogicOp.Noop, ColorWriteEnable.All);
        var blend = new BlendDescription { RenderTarget = new() };
        blend.RenderTarget[0] = add;
        var desc = new GraphicsPipelineStateDescription
        {
            RootSignature = _root,
            VertexShader = vs,
            PixelShader = ps,
            RasterizerState = RasterizerDescription.CullNone,
            BlendState = blend,
            DepthStencilState = DepthStencilDescription.None,
            SampleMask = uint.MaxValue,
            PrimitiveTopologyType = PrimitiveTopologyType.Triangle,
            RenderTargetFormats = [format],
            SampleDescription = new SampleDescription(1, 0),
        };
        return d.CreateGraphicsPipelineState(desc);
    }
}
