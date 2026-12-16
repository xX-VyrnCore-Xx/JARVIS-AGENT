using System.Runtime.InteropServices;
using Jarvis.Domain;
using Windows.Foundation;
using Windows.Security.Credentials.UI;
using WinRT;

namespace Jarvis.Platform;

/// <summary>Windows Hello through <c>UserConsentVerifier</c>. A desktop (unpackaged) app must name its window for the prompt, so verification goes through the window-handle interop interface. Availability and every outcome are reported as the OS gave them.</summary>
public sealed class HelloVerifier(Func<IntPtr> windowHandle) : IOwnerVerifier
{
    private static readonly Guid InteropIid = new("39E050C3-4E74-441A-8DC0-B81104DF949C");

    public async Task<VerifyResult> CheckAvailabilityAsync()
    {
        try
        {
            var a = await UserConsentVerifier.CheckAvailabilityAsync();
            return a == UserConsentVerifierAvailability.Available
                ? new VerifyResult(VerifyOutcome.Verified)
                : new VerifyResult(VerifyOutcome.Unavailable, Describe(a));
        }
        catch (Exception e) when (e is COMException or InvalidOperationException or UnauthorizedAccessException)
        {
            return new VerifyResult(VerifyOutcome.Unavailable, "Windows Hello non interrogabile: " + e.Message);
        }
    }

    public async Task<VerifyResult> VerifyAsync(string message, CancellationToken ct)
    {
        try
        {
            var result = await RequestAsync(message, ct);
            return result switch
            {
                UserConsentVerificationResult.Verified => new VerifyResult(VerifyOutcome.Verified),
                UserConsentVerificationResult.Canceled => new VerifyResult(VerifyOutcome.Cancelled),
                UserConsentVerificationResult.RetriesExhausted => new VerifyResult(VerifyOutcome.Denied, "troppi tentativi"),
                UserConsentVerificationResult.DeviceBusy => new VerifyResult(VerifyOutcome.Unavailable, "dispositivo occupato"),
                UserConsentVerificationResult.DeviceNotPresent or UserConsentVerificationResult.NotConfiguredForUser or UserConsentVerificationResult.DisabledByPolicy
                    => new VerifyResult(VerifyOutcome.Unavailable, "Windows Hello non configurato o disattivato"),
                _ => new VerifyResult(VerifyOutcome.Denied, "verifica rifiutata"),
            };
        }
        catch (Exception e) when (e is COMException or InvalidOperationException or UnauthorizedAccessException)
        {
            return new VerifyResult(VerifyOutcome.Unavailable, "Windows Hello non disponibile: " + e.Message);
        }
    }

    private static string Describe(UserConsentVerifierAvailability a) => a switch
    {
        UserConsentVerifierAvailability.DeviceNotPresent => "nessun dispositivo Windows Hello",
        UserConsentVerifierAvailability.NotConfiguredForUser => "Windows Hello non è configurato per questo utente",
        UserConsentVerifierAvailability.DisabledByPolicy => "Windows Hello è disattivato da un criterio",
        UserConsentVerifierAvailability.DeviceBusy => "dispositivo Windows Hello occupato",
        _ => "Windows Hello non disponibile",
    };

    private async Task<UserConsentVerificationResult> RequestAsync(string message, CancellationToken ct)
    {
        var hwnd = windowHandle();
        if (hwnd == IntPtr.Zero)
        {
            return await UserConsentVerifier.RequestVerificationAsync(message).AsTask(ct);
        }

        return await StartWithWindow(hwnd, message).AsTask(ct);
    }

    private static unsafe IAsyncOperation<UserConsentVerificationResult> StartWithWindow(IntPtr hwnd, string message)
    {
        const string factoryClass = "Windows.Security.Credentials.UI.UserConsentVerifier";
        IntPtr hClass = IntPtr.Zero, hMessage = IntPtr.Zero, factory = IntPtr.Zero, asyncOp = IntPtr.Zero;
        try
        {
            Marshal.ThrowExceptionForHR(WindowsCreateString(factoryClass, (uint)factoryClass.Length, out hClass));
            var iid = InteropIid;
            Marshal.ThrowExceptionForHR(RoGetActivationFactory(hClass, ref iid, out factory));
            Marshal.ThrowExceptionForHR(WindowsCreateString(message, (uint)message.Length, out hMessage));
            var op = GuidGenerator.GetIID(typeof(IAsyncOperation<UserConsentVerificationResult>));
            var vtable = *(IntPtr**)factory;
            // IInspectable occupies slots 0-5; RequestVerificationForWindowAsync is the first interop method (slot 6).
            var call = (delegate* unmanaged[Stdcall]<IntPtr, IntPtr, IntPtr, Guid*, IntPtr*, int>)vtable[6];
            Marshal.ThrowExceptionForHR(call(factory, hwnd, hMessage, &op, &asyncOp));
            return MarshalInterface<IAsyncOperation<UserConsentVerificationResult>>.FromAbi(asyncOp);
        }
        finally
        {
            if (hMessage != IntPtr.Zero)
            {
                _ = WindowsDeleteString(hMessage);
            }

            if (hClass != IntPtr.Zero)
            {
                _ = WindowsDeleteString(hClass);
            }

            if (factory != IntPtr.Zero)
            {
                _ = Marshal.Release(factory);
            }
        }
    }

    [DllImport("api-ms-win-core-winrt-string-l1-1-0.dll", CharSet = CharSet.Unicode)]
    private static extern int WindowsCreateString(string source, uint length, out IntPtr hstring);

    [DllImport("api-ms-win-core-winrt-string-l1-1-0.dll")]
    private static extern int WindowsDeleteString(IntPtr hstring);

    [DllImport("api-ms-win-core-winrt-l1-1-0.dll")]
    private static extern int RoGetActivationFactory(IntPtr classId, ref Guid iid, out IntPtr factory);
}
