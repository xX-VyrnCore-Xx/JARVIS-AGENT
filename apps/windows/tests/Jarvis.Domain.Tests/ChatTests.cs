using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

/// <summary>TEST DOUBLE ONLY: an in-memory stand-in for the Core's ConversationService, with the same idempotency by client_turn_id.</summary>
internal sealed class FakeCore : IChatBackend
{
    public bool Reachable = true;
    public bool Reject;
    public List<ConversationSummary> Conversations = [];
    public Dictionary<string, List<Turn>> Ledger = [];
    public List<string> AskedIds = [];

    private void Check()
    {
        if (!Reachable)
        {
            throw new CoreUnavailableException("down");
        }
    }

    public Task<IReadOnlyList<ConversationSummary>> ListConversationsAsync(CancellationToken ct)
    {
        Check();
        return Task.FromResult<IReadOnlyList<ConversationSummary>>(Conversations);
    }

    public Task<string> CreateConversationAsync(string title, CancellationToken ct)
    {
        Check();
        var id = "c" + (Conversations.Count + 1);
        Conversations.Insert(0, new ConversationSummary(id, title, null, 0, false));
        Ledger[id] = [];
        return Task.FromResult(id);
    }

    public Task<IReadOnlyList<Turn>> TurnsAsync(string conversationId, ulong afterSeq, uint limit, CancellationToken ct)
    {
        Check();
        return Task.FromResult<IReadOnlyList<Turn>>([.. Ledger[conversationId].Where(t => t.Seq > afterSeq).Take((int)limit)]);
    }

    public Task<AskOutcome> AskAsync(string conversationId, string clientTurnId, string text, CancellationToken ct)
    {
        Check();
        if (Reject)
        {
            throw new CoreRejectedException("policy denied");
        }

        var l = Ledger[conversationId];
        var dup = AskedIds.Contains(clientTurnId);
        if (!dup)
        {
            AskedIds.Add(clientTurnId);
            l.Add(new Turn("u" + clientTurnId, (ulong)l.Count + 1, "user", text, "final"));
            l.Add(new Turn("a" + clientTurnId, (ulong)l.Count + 1, "assistant", "ok: " + text, "final"));
        }

        return Task.FromResult(new AskOutcome(l.Single(t => t.Id == "u" + clientTurnId), l.Single(t => t.Id == "a" + clientTurnId), dup));
    }
}

internal sealed class MemoryStore : IReplicaStore
{
    public ReplicaSnapshot? Saved;

    public ReplicaSnapshot? Load() => Saved;

    public void Save(ReplicaSnapshot snapshot) => Saved = snapshot;
}

public class ChatTests
{
    private static readonly DateTimeOffset T0 = new(2026, 1, 1, 0, 0, 0, TimeSpan.Zero);

    private static (ChatSession S, FakeCore Core, MemoryStore Store, ConnectionModel Link) Make(FakeCore? core = null, MemoryStore? store = null)
    {
        core ??= new FakeCore();
        store ??= new MemoryStore();
        var link = new ConnectionModel();
        var n = 0;
        return (new ChatSession(core, link, store, () => T0, () => "id" + ++n), core, store, link);
    }

    [Fact]
    public async Task A_new_install_adopts_the_newest_active_conversation_and_loads_its_turns()
    {
        var core = new FakeCore();
        core.Conversations = [new("old-archived", "x", T0, 2, true), new("newest", "y", T0, 2, false), new("older", "z", T0, 2, false)];
        core.Conversations = [core.Conversations[1], core.Conversations[0], core.Conversations[2]];
        core.Ledger["newest"] = [new("t1", 1, "user", "ciao", "final"), new("t2", 2, "assistant", "salve", "final")];
        var (s, _, _, link) = Make(core);
        await s.StartAsync();
        Assert.Equal("newest", s.ConversationId);
        Assert.Equal(2, s.Replica.Turns.Count);
        Assert.Equal(3, s.History.Count);
        Assert.Equal(LinkKind.Online, link.State);
    }

    [Fact]
    public async Task With_no_conversation_the_first_one_is_created()
    {
        var (s, core, _, _) = Make();
        await s.StartAsync();
        Assert.Equal("c1", s.ConversationId);
        Assert.Single(core.Conversations);
    }

    [Fact]
    public async Task An_offline_message_stays_queued_survives_a_restart_and_is_sent_once_on_reconnect()
    {
        var (s, core, store, link) = Make();
        await s.StartAsync();
        core.Reachable = false;
        Assert.True(await s.SendAsync("  che ore sono?  "));
        Assert.Single(s.Replica.Outbox);
        Assert.Equal("che ore sono?", s.Replica.Outbox[0].Text);
        Assert.Equal(LinkKind.Offline, link.State);
        Assert.Empty(core.AskedIds);

        // restart: a new session over the same cache still holds the message, with the same id
        var (s2, _, _, _) = Make(core, store);
        s2.LoadCache();
        Assert.Equal(s.Replica.Outbox[0].ClientTurnId, s2.Replica.Outbox.Single().ClientTurnId);

        core.Reachable = true;
        await s2.RefreshAsync();
        Assert.Empty(s2.Replica.Outbox);
        Assert.Single(core.AskedIds);
        Assert.Equal(2, s2.Replica.Turns.Count);

        // a second retry of the same id (lost acknowledgement) must not create another turn
        var again = await core.AskAsync("c1", core.AskedIds[0], "che ore sono?", default);
        Assert.True(again.Duplicate);
        Assert.Equal(2, core.Ledger["c1"].Count);
    }

    [Fact]
    public async Task Cache_is_shown_before_any_network_call()
    {
        var store = new MemoryStore { Saved = new("c9", [new("t1", 1, "user", "a", "final")], [new("m1", "in coda")]) };
        var (s, _, _, link) = Make(store: store);
        s.LoadCache();
        Assert.Equal("c9", s.ConversationId);
        Assert.Single(s.Replica.Turns);
        Assert.Single(s.Replica.Outbox);
        Assert.Equal(LinkKind.Connecting, link.State);
    }

    [Fact]
    public async Task Turns_added_on_another_device_arrive_on_refresh_without_duplicates()
    {
        var (s, core, _, _) = Make();
        await s.StartAsync();
        await s.SendAsync("uno");
        core.Ledger["c1"].Add(new Turn("x1", 3, "user", "dal Mac", "final"));
        core.Ledger["c1"].Add(new Turn("x2", 4, "assistant", "risposta", "final"));
        await s.RefreshAsync();
        await s.RefreshAsync();
        Assert.Equal(new ulong[] { 1, 2, 3, 4 }, s.Replica.Turns.Select(t => t.Seq));
    }

    [Fact]
    public async Task A_gap_in_the_cache_triggers_a_full_resync()
    {
        var core = new FakeCore();
        core.Conversations = [new("c1", "t", T0, 3, false)];
        core.Ledger["c1"] = [new("t1", 1, "user", "a", "final"), new("t2", 2, "assistant", "b", "final"), new("t3", 3, "user", "c", "final")];
        var store = new MemoryStore { Saved = new("c1", [new("t3", 3, "user", "c", "final")], []) };
        var (s, _, _, _) = Make(core, store);
        s.LoadCache();
        await s.StartAsync();
        Assert.Equal(new ulong[] { 1, 2, 3 }, s.Replica.Turns.Select(t => t.Seq));
        Assert.False(s.Replica.HasGap);
    }

    [Fact]
    public async Task A_refusal_is_reported_not_treated_as_an_outage_and_can_be_discarded()
    {
        var (s, core, _, link) = Make();
        await s.StartAsync();
        core.Reject = true;
        await s.SendAsync("vietato");
        Assert.Equal("policy denied", s.LastError);
        Assert.Equal(LinkKind.Online, link.State);
        Assert.Single(s.Replica.Outbox);
        s.Discard(s.Replica.Outbox[0].ClientTurnId);
        Assert.Empty(s.Replica.Outbox);
        Assert.Null(s.LastError);
    }

    [Fact]
    public async Task Switching_conversation_is_refused_while_messages_are_unsent()
    {
        var (s, core, _, _) = Make();
        await s.StartAsync();
        core.Reachable = false;
        await s.SendAsync("in coda");
        Assert.False(await s.OpenAsync("other"));
        Assert.False(await s.NewConversationAsync());
        Assert.Equal("c1", s.ConversationId);
    }

    [Fact]
    public async Task Empty_messages_are_not_queued()
    {
        var (s, _, _, _) = Make();
        await s.StartAsync();
        Assert.False(await s.SendAsync("   "));
        Assert.Empty(s.Replica.Outbox);
    }

    [Fact]
    public void Disk_cache_round_trips_is_not_plaintext_when_protected_and_corruption_is_an_empty_cache()
    {
        var dir = Path.Combine(Path.GetTempPath(), "jarvis-cache-" + Guid.NewGuid().ToString("N"));
        try
        {
            var path = Path.Combine(dir, "chat.bin");
            static byte[] Xor(byte[] b) => [.. b.Select(x => (byte)(x ^ 0x5A))];
            var store = new JsonReplicaStore(path, Xor, Xor);
            var snap = new ReplicaSnapshot("c1", [new("t1", 1, "user", "segreto riservato", "final")], [new("m1", "bozza")]);
            store.Save(snap);
            Assert.DoesNotContain("segreto", System.Text.Encoding.UTF8.GetString(File.ReadAllBytes(path)));
            var back = store.Load();
            Assert.Equal("c1", back!.ConversationId);
            Assert.Equal("segreto riservato", back.Turns.Single().Content);
            Assert.Equal("m1", back.Outbox.Single().ClientTurnId);
            File.WriteAllText(path, "not json at all");
            Assert.Null(store.Load());
            Assert.Null(new JsonReplicaStore(Path.Combine(dir, "missing.bin")).Load());
        }
        finally
        {
            if (Directory.Exists(dir))
            {
                Directory.Delete(dir, true);
            }
        }
    }
}
