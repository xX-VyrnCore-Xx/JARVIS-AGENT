using System.Globalization;
using Jarvis.Domain;
using NAudio.CoreAudioApi;

namespace Jarvis.Platform;

/// <summary>Master volume and mute of the default playback device through Core Audio (ADR-035). Every change is read back from the system.</summary>
public sealed class VolumeGetAdapter : IDeviceAdapter
{
    public string Name => "device.volume.get";

    public Task<(string Previous, string Observed)> RunAsync(IReadOnlyList<(string Name, string Value)> args, CancellationToken ct) =>
        Task.Run(() =>
        {
            using var endpoint = VolumeEndpoint.Open();
            return (string.Empty, VolumeEndpoint.Percent(endpoint.AudioEndpointVolume.MasterVolumeLevelScalar));
        }, ct);
}

public sealed class VolumeSetAdapter : IDeviceAdapter
{
    public string Name => "device.volume.set";

    public Task<(string Previous, string Observed)> RunAsync(IReadOnlyList<(string Name, string Value)> args, CancellationToken ct)
    {
        var level = int.Parse(args.Single(a => a.Name == "level").Value, CultureInfo.InvariantCulture);
        return Task.Run(() =>
        {
            using var endpoint = VolumeEndpoint.Open();
            var volume = endpoint.AudioEndpointVolume;
            var previous = VolumeEndpoint.Percent(volume.MasterVolumeLevelScalar);
            volume.MasterVolumeLevelScalar = level / 100f;
            return (previous, VolumeEndpoint.Percent(volume.MasterVolumeLevelScalar));
        }, ct);
    }
}

public sealed class VolumeMuteAdapter : IDeviceAdapter
{
    public string Name => "device.volume.mute";

    public Task<(string Previous, string Observed)> RunAsync(IReadOnlyList<(string Name, string Value)> args, CancellationToken ct)
    {
        var muted = args.Single(a => a.Name == "muted").Value == "true";
        return Task.Run(() =>
        {
            using var endpoint = VolumeEndpoint.Open();
            var volume = endpoint.AudioEndpointVolume;
            var previous = volume.Mute ? "true" : "false";
            volume.Mute = muted;
            return (previous, volume.Mute ? "true" : "false");
        }, ct);
    }
}

internal static class VolumeEndpoint
{
    public static MMDevice Open()
    {
        using var enumerator = new MMDeviceEnumerator();
        return enumerator.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
    }

    public static string Percent(float scalar) => Math.Round(scalar * 100f, MidpointRounding.AwayFromZero).ToString("0", CultureInfo.InvariantCulture);
}
