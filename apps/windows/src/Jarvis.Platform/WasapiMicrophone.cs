using Jarvis.Domain;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace Jarvis.Platform;

/// <summary>Default capture device through WASAPI (shared mode), delivered as 16 kHz mono float frames. Frames live only in memory. Starting is refused with a reason when Windows privacy blocks the microphone or no device exists.</summary>
public sealed class WasapiMicrophone : IMicrophone, IDisposable
{
    private static readonly Guid IeeeFloatSubFormat = new("00000003-0000-0010-8000-00aa00389b71");
    private WasapiCapture? _capture;
    private Resampler? _resampler;

    public event Action<float[]>? Frame;

    public Task<MicStart> StartAsync()
    {
        var access = MicrophoneAccessCheck.Check();
        if (MicrophoneAccessCheck.Explain(access) is { } why)
        {
            return Task.FromResult(new MicStart(false, why));
        }

        try
        {
            using var enumerator = new MMDeviceEnumerator();
            if (!enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Communications))
            {
                return Task.FromResult(new MicStart(false, "nessun microfono collegato"));
            }

            var device = enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Communications);
            var capture = new WasapiCapture(device);
            var f = capture.WaveFormat;
            var isFloat = f.Encoding == WaveFormatEncoding.IeeeFloat || (f is WaveFormatExtensible x && x.SubFormat == IeeeFloatSubFormat);
            if (!(isFloat && f.BitsPerSample == 32) && !(f.BitsPerSample == 16 && f.Encoding is WaveFormatEncoding.Pcm or WaveFormatEncoding.Extensible))
            {
                capture.Dispose();
                return Task.FromResult(new MicStart(false, $"formato audio non supportato ({f.Encoding}, {f.BitsPerSample} bit)"));
            }

            _resampler = new Resampler(f.SampleRate, VoiceSession.SampleRate);
            capture.DataAvailable += (_, e) => OnData(e.Buffer, e.BytesRecorded, f, isFloat);
            capture.RecordingStopped += (_, _) => { };
            capture.StartRecording();
            _capture = capture;
            return Task.FromResult(MicStart.Started);
        }
        catch (Exception e) when (e is System.Runtime.InteropServices.COMException or UnauthorizedAccessException or InvalidOperationException or ArgumentException)
        {
            return Task.FromResult(new MicStart(false, e.Message));
        }
    }

    public void Close()
    {
        var c = _capture;
        _capture = null;
        if (c is null)
        {
            return;
        }

        try
        {
            c.StopRecording();
        }
        finally
        {
            c.Dispose();
        }
    }

    public void Dispose() => Close();

    private void OnData(byte[] buffer, int count, WaveFormat f, bool isFloat)
    {
        var channels = Math.Max(1, f.Channels);
        var bytes = f.BitsPerSample / 8;
        var frames = count / (bytes * channels);
        var mono = new float[frames];
        for (var i = 0; i < frames; i++)
        {
            float sum = 0;
            for (var c = 0; c < channels; c++)
            {
                var o = ((i * channels) + c) * bytes;
                sum += isFloat ? BitConverter.ToSingle(buffer, o) : BitConverter.ToInt16(buffer, o) / 32768f;
            }

            mono[i] = sum / channels;
        }

        var resampled = _resampler?.Process(mono) ?? [];
        if (resampled.Length > 0)
        {
            Frame?.Invoke(resampled);
        }
    }
}
