using Jarvis.Transport;

// jarvis-device pair   --host H --port P --fingerprint HEX --code CODE --identity-dir DIR [--name NAME]
// jarvis-device conversations|history|rename  (same options, plus --principal P and for history/rename --conversation ID [--title T])
// jarvis-device revoke --host H --port P --fingerprint HEX --identity-dir DIR
// A command-line device: the same transport the Windows app uses, usable on any .NET host to check a Core's remote listener.
static string? Arg(string[] a, string name)
{
    var i = Array.IndexOf(a, "--" + name);
    return i >= 0 && i + 1 < a.Length ? a[i + 1] : null;
}

if (args.Length < 1 || (args[0] is not ("pair" or "revoke" or "conversations" or "history" or "rename" or "goals" or "memories" or "archive" or "overview" or "connectors")))
{
    Console.Error.WriteLine("usage: jarvis-device pair|revoke --host H --port P --fingerprint HEX --identity-dir DIR [--code CODE] [--name NAME]");
    return 2;
}

var host = Arg(args, "host");
var port = Arg(args, "port");
var fp = Arg(args, "fingerprint");
var dir = Arg(args, "identity-dir");
if (host is null || !int.TryParse(port, out var p) || fp is null || dir is null)
{
    Console.Error.WriteLine("error: --host, --port, --fingerprint and --identity-dir are required");
    return 2;
}

try
{
    using var device = new IdentityStore(dir).LoadOrCreate(Arg(args, "name") ?? "jarvis-device");
    if (args[0] == "pair")
    {
        var code = Arg(args, "code");
        if (code is null)
        {
            Console.Error.WriteLine("error: --code is required");
            return 2;
        }

        var paired = await Pairing.PairAsync(host, p, fp, device, code);
        new ConnectionConfig(host, p, PinnedChannel.NormalizeFingerprint(fp), paired).Save(dir);
        Console.WriteLine("paired as " + paired + " (connection saved in " + dir + ")");
    }
    else if (args[0] == "revoke")
    {
        await Pairing.RevokeSelfAsync(host, p, fp, device);
        Console.WriteLine("revoked");
    }
    else
    {
        var principal = Arg(args, "principal");
        if (principal is null)
        {
            Console.Error.WriteLine("error: --principal is required");
            return 2;
        }

        using var channel = PinnedChannel.Create(host, p, fp, device);
        if (args[0] == "goals")
        {
            foreach (var g in await new GoalsReader(channel, principal).ListAsync())
            {
                Console.WriteLine($"{g.Id}\t{g.State}\t{g.CriteriaMet}/{g.CriteriaTotal}\t{g.Description}");
            }

            return 0;
        }

        if (args[0] == "overview")
        {
            var o = await new SystemReader(channel, principal).OverviewAsync();
            Console.WriteLine($"{o.Version}\tup {o.UptimeSecs}s\tdb {(o.DatabaseOk ? "ok" : "down")}\tmemories {o.Memories}\tgoals {o.GoalsActive}\tapprovals {o.PendingApprovals}\tmodel {(o.InferenceConfigured ? o.Model : "none")}");
            return 0;
        }

        if (args[0] == "connectors")
        {
            foreach (var c in await new SystemReader(channel, principal).ConnectorsAsync())
            {
                Console.WriteLine($"{c.Provider}\t{c.State}\t{string.Join(' ', c.GrantedScopes)}\t{c.Detail}");
            }

            return 0;
        }

        if (args[0] == "memories")
        {
            foreach (var m in await new MemoryReader(channel, principal).ListAsync())
            {
                Console.WriteLine($"{m.Id}\t{m.Type}\t{m.Scope}\t{m.Content}");
            }

            return 0;
        }

        var chat = new ConversationClient(channel, principal);
        var conv = Arg(args, "conversation");
        if (args[0] == "conversations")
        {
            foreach (var c in await chat.ListAsync())
            {
                Console.WriteLine($"{c.Id}\t{c.LastActivity:O}\t{c.TurnCount}\t{c.Title}");
            }
        }
        else if (conv is null)
        {
            Console.Error.WriteLine("error: --conversation is required");
            return 2;
        }
        else if (args[0] == "history")
        {
            foreach (var t in await chat.TurnsAsync(conv))
            {
                Console.WriteLine($"{t.Seq}\t{t.Role}\t{t.Content}");
            }
        }
        else if (args[0] == "archive")
        {
            await chat.ArchiveAsync(conv, Arg(args, "restore") is null);
            Console.WriteLine("done");
        }
        else
        {
            await chat.RenameAsync(conv, Arg(args, "title") ?? string.Empty);
            Console.WriteLine("renamed");
        }
    }

    return 0;
}
catch (PlatformNotSupportedException e)
{
    Console.Error.WriteLine("unsupported: " + e.Message);
    return 3;
}
catch (Exception e) when (e is Grpc.Core.RpcException or PinException or HttpRequestException or IOException)
{
    Console.Error.WriteLine("error: " + (e is Grpc.Core.RpcException r ? $"{r.StatusCode}: {r.Status.Detail}" : e.Message));
    return 1;
}
