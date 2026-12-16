namespace Jarvis.Platform;

/// <summary>Streaming mono resampler by averaging source samples over each output sample's window (adequate anti-aliasing for 48 kHz to 16 kHz speech). Keeps its phase between calls, so chunk boundaries leave no clicks.</summary>
public sealed class Resampler(int sourceRate, int targetRate)
{
    private readonly double _step = (double)sourceRate / targetRate;
    private double _pos;
    private readonly List<float> _pending = [];

    public float[] Process(ReadOnlySpan<float> input)
    {
        _pending.AddRange(input.ToArray());
        var output = new List<float>((int)(input.Length / _step) + 1);
        while (_pos + _step <= _pending.Count)
        {
            var start = (int)Math.Floor(_pos);
            var end = Math.Min(_pending.Count, (int)Math.Ceiling(_pos + _step));
            double sum = 0;
            for (var i = start; i < end; i++)
            {
                sum += _pending[i];
            }

            output.Add((float)(sum / Math.Max(1, end - start)));
            _pos += _step;
        }

        var drop = (int)Math.Floor(_pos);
        if (drop > 0)
        {
            _pending.RemoveRange(0, drop);
            _pos -= drop;
        }

        return [.. output];
    }
}
