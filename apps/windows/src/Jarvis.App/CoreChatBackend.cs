using System.Security.Authentication;
using Grpc.Core;
using Jarvis.Domain;
using Jarvis.Transport;

namespace Jarvis.App;

/// <summary>The real <see cref="IChatBackend"/>: the paired, pinned TLS 1.3 channel to the Core. Network failures become "unavailable" (retry later); policy refusals become "rejected" (retry is pointless).</summary>
internal sealed class CoreChatBackend(ConversationClient client) : IChatBackend
{
    public async Task<IReadOnlyList<ConversationSummary>> ListConversationsAsync(CancellationToken ct) =>
        await Call(async () => (await client.ListAsync(ct: ct).ConfigureAwait(false))
            .Select(c => new ConversationSummary(c.Id, c.Title, c.LastActivity, c.TurnCount, c.Archived)).ToList()).ConfigureAwait(false);

    public async Task<string> CreateConversationAsync(string title, CancellationToken ct) =>
        await Call(() => client.CreateAsync(title, ct)).ConfigureAwait(false);

    public async Task<IReadOnlyList<Domain.Turn>> TurnsAsync(string conversationId, ulong afterSeq, uint limit, CancellationToken ct) =>
        await Call(async () => (await client.TurnsAsync(conversationId, afterSeq, limit, ct).ConfigureAwait(false)).Select(Map).ToList()).ConfigureAwait(false);

    public async Task<AskOutcome> AskAsync(string conversationId, string clientTurnId, string text, CancellationToken ct) =>
        await Call(async () =>
        {
            var r = await client.AskAsync(conversationId, clientTurnId, text, ct).ConfigureAwait(false);
            return new AskOutcome(Map(r.UserTurn), Map(r.AssistantTurn), r.Duplicate);
        }).ConfigureAwait(false);

    private static Domain.Turn Map(Jarvis.V1.Turn t) => new(t.TurnId, t.Seq, t.Role, t.Content, t.Status);

    private static async Task<T> Call<T>(Func<Task<T>> action)
    {
        try
        {
            return await action().ConfigureAwait(false);
        }
        catch (RpcException e) when (e.StatusCode is StatusCode.Unavailable or StatusCode.DeadlineExceeded or StatusCode.Cancelled)
        {
            throw new ChatUnavailableException(e.Status.Detail, e);
        }
        catch (RpcException e)
        {
            throw new ChatRejectedException($"{e.StatusCode}: {e.Status.Detail}", e);
        }
        catch (PinException e)
        {
            throw new ChatRejectedException("Il certificato del Core non corrisponde all'impronta associata: " + e.Message, e);
        }
        catch (Exception e) when (e is HttpRequestException or IOException or AuthenticationException)
        {
            throw new ChatUnavailableException(e.Message, e);
        }
    }
}
