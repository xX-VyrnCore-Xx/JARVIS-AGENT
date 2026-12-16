using Jarvis.Domain;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace Jarvis.Platform;

/// <summary>Where the samples go: the real output device, or a pulling stand-in in tests.</summary>
public interface IPlaybackDevice : IDisposable
{
    /// <summary>Starts pulling samples (mono float, <see cref="AudioPlayer.OutputRate"/>) from the provider.</summary>
    void Start(ISampleProvider provider);
}

/// <summary>The real output: the default render device through WASAPI (shared mode).</summary>
public sealed class WasapiPlaybackDevice : IPlaybackDevice
{
    private WasapiOut? _out;

    public void Start(ISampleProvider provider)
    {
        _out = new WasapiOut(AudioClientShareMode.Shared, 100);
        _out.Init(provider);
        _out.Play();
    }

    public void Dispose()
    {
        _out?.Stop();
        _out?.Dispose();
    }
}

/// <summary>Plays synthesized speech through WASAPI. What the presence layer sees (<see cref="Level"/>, <see cref="Speaking"/>) comes from chunks the output really pulled, through <see cref="PlaybackGate"/>; muted or stopped playback shows nothing, and a barge-in drops everything queued and reports how much was actually played.</summary>
public sealed class AudioPlayer(Func<IPlaybackDevice>? deviceFactory = null) : IDisposable
{
    public const int OutputRate = 48_000;
    private const int ChunkSamples = OutputRate / 20; // 50 ms

    private readonly object _lock = new();
    private readonly PlaybackGate _gate = new();
    private readonly Queue<float[]> _data = new();
    private IPlaybackDevice? _out;
    private float[]? _current;
    private int _pos;

    public double Level
    {
        get
        {
            lock (_lock)
            {
                return _gate.Amplitude;
            }
        }
    }

    public bool Speaking
    {
        get
        {
            lock (_lock)
            {
                return _gate.Speaking || _gate.Queued > 0;
            }
        }
    }

    public int Generation
    {
        get
        {
            lock (_lock)
            {
                return _gate.Generation;
            }
        }
    }

    /// <summary>Queues speech of the current generation (resampled to the output rate). Returns false if the output could not start.</summary>
    public bool Enqueue(SynthesizedAudio audio)
    {
        ArgumentNullException.ThrowIfNull(audio);
        var samples = audio.SampleRate == OutputRate ? audio.Samples : new Resampler(audio.SampleRate, OutputRate).Process(audio.Samples);
        lock (_lock)
        {
            for (var i = 0; i < samples.Length; i += ChunkSamples)
            {
                var chunk = samples[i..Math.Min(samples.Length, i + ChunkSamples)];
                double sum = 0;
                foreach (var x in chunk)
                {
                    sum += (double)x * x;
                }

                if (_gate.Enqueue(new PlaybackGate.Chunk(_gate.Generation, chunk.Length, Math.Sqrt(sum / chunk.Length))))
                {
                    _data.Enqueue(chunk);
                }
            }
        }

        return EnsureOutput();
    }

    /// <summary>The owner interrupts: stops at once, drops the queue and returns the samples actually played.</summary>
    public int BargeIn()
    {
        lock (_lock)
        {
            _data.Clear();
            _current = null;
            return _gate.BargeIn();
        }
    }

    public void Dispose()
    {
        _out?.Dispose();
        _out = null;
    }

    private bool EnsureOutput()
    {
        if (_out is not null)
        {
            return true;
        }

        try
        {
            var output = (deviceFactory ?? (() => new WasapiPlaybackDevice()))();
            output.Start(new GateProvider(this));
            _out = output;
            return true;
        }
        catch (Exception e) when (e is System.Runtime.InteropServices.COMException or InvalidOperationException or ArgumentException)
        {
            return false;
        }
    }

    private int Fill(float[] buffer, int offset, int count)
    {
        lock (_lock)
        {
            var written = 0;
            while (written < count)
            {
                if (_current is null || _pos >= _current.Length)
                {
                    var next = _gate.PlayNext();
                    if (next is null || _data.Count == 0)
                    {
                        _current = null;
                        _gate.Finish();
                        break;
                    }

                    _current = _data.Dequeue();
                    _pos = 0;
                }

                var take = Math.Min(count - written, _current.Length - _pos);
                Array.Copy(_current, _pos, buffer, offset + written, take);
                _pos += take;
                written += take;
            }

            Array.Clear(buffer, offset + written, count - written);
            return count;
        }
    }

    private sealed class GateProvider(AudioPlayer owner) : ISampleProvider
    {
        public WaveFormat WaveFormat { get; } = WaveFormat.CreateIeeeFloatWaveFormat(OutputRate, 1);

        public int Read(float[] buffer, int offset, int count) => owner.Fill(buffer, offset, count);
    }
}
