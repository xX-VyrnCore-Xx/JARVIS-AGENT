using System.Text.RegularExpressions;

namespace Jarvis.Domain;

/// <summary>Finds the wake word "JARVIS" in what the local recognizer heard. Recognizers often misspell a proper name, so a word within edit distance 2 counts. Pure text logic, ported from the macOS <c>WakeWord</c> with the same cases.</summary>
public static class WakeWord
{
    public const string Name = "jarvis";

    public sealed record Match(string Command);

    public static Match? Find(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var words = text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        for (var i = 0; i < words.Length; i++)
        {
            var token = new string([.. words[i].ToLowerInvariant().Where(char.IsLetter)]);
            if (token.Length is < 4 or > 9 || !(Distance(token, Name) <= 2 || token.EndsWith("arvis", StringComparison.Ordinal)))
            {
                continue;
            }

            // Ordinary words are not the name: the first letter must be a sound that can open it.
            if (!"jgyic".Contains(token[0], StringComparison.Ordinal))
            {
                continue;
            }

            var rest = string.Join(' ', words.Skip(i + 1));
            return new Match(rest.Trim().Trim([.. rest.Where(c => char.IsPunctuation(c) || char.IsWhiteSpace(c)).Distinct()]));
        }

        return null;
    }

    public static int Distance(string a, string b)
    {
        ArgumentNullException.ThrowIfNull(a);
        ArgumentNullException.ThrowIfNull(b);
        var prev = Enumerable.Range(0, b.Length + 1).ToArray();
        for (var i = 1; i <= a.Length; i++)
        {
            var cur = new int[b.Length + 1];
            cur[0] = i;
            for (var j = 1; j <= b.Length; j++)
            {
                cur[j] = Math.Min(Math.Min(prev[j] + 1, cur[j - 1] + 1), prev[j - 1] + (a[i - 1] == b[j - 1] ? 0 : 1));
            }

            prev = cur;
        }

        return prev[b.Length];
    }
}

public enum WakeAction { Drop, ArmNext, Send }

public sealed record WakeDecision(WakeAction Action, string? Text = null);

/// <summary>Always-listening mode: everything without the name is dropped, "JARVIS" alone arms the next utterance as the command (as on macOS).</summary>
public sealed class WakeController
{
    public bool AwaitingCommand { get; private set; }

    public void Reset() => AwaitingCommand = false;

    public WakeDecision OnTranscript(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (AwaitingCommand)
        {
            AwaitingCommand = false;
            var m = WakeWord.Find(text);
            return string.IsNullOrWhiteSpace(text) ? new(WakeAction.Drop) : new(WakeAction.Send, m is { Command.Length: > 0 } ? m.Command : text.Trim());
        }

        if (WakeWord.Find(text) is not { } found)
        {
            return new(WakeAction.Drop);
        }

        if (found.Command.Length == 0)
        {
            AwaitingCommand = true;
            return new(WakeAction.ArmNext);
        }

        return new(WakeAction.Send, found.Command);
    }
}

/// <summary>Language and sentence helpers for speech output. The owner speaks Italian: English is chosen only when the text is clearly English.</summary>
public static partial class LocalSpeech
{
    private static readonly HashSet<string> English = new(StringComparer.Ordinal)
    {
        "the", "and", "is", "are", "was", "will", "with", "that", "this", "have", "has", "for", "you", "your", "from", "not", "but", "they", "what",
        "starts", "at", "of", "to", "in", "it", "i", "we", "be", "can", "would", "should", "bring", "me", "my", "do", "does", "an", "a", "on", "or",
    };

    private static readonly HashSet<string> Italian = new(StringComparer.Ordinal)
    {
        "il", "lo", "la", "le", "gli", "un", "una", "di", "che", "è", "e", "sono", "non", "per", "con", "del", "della", "dei", "al", "alla", "ho",
        "hai", "ha", "ci", "mi", "ti", "si", "più", "ma", "come", "sul", "nel", "nella", "ore", "mail", "oggi", "vuoi", "le", "tre", "mezza", "dieci",
    };

    /// <summary>"it" or "en": English only when the text has several words, mostly English function words and no Italian ones.</summary>
    public static string LanguageOf(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var words = WordRegex().Matches(text.ToLowerInvariant()).Select(m => m.Value).ToList();
        if (words.Count < 4)
        {
            return "it";
        }

        var en = words.Count(English.Contains);
        var it = words.Count(Italian.Contains);
        return it == 0 && en >= 3 && en >= words.Count / 4.0 ? "en" : "it";
    }

    /// <summary>Sentences in order, so playback can begin after the first one is synthesized.</summary>
    public static IReadOnlyList<string> Sentences(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var clean = text.Trim();
        if (clean.Length == 0)
        {
            return [];
        }

        var parts = SentenceSplit().Split(clean).Select(s => s.Trim()).Where(s => s.Length > 0).ToList();
        return parts.Count == 0 ? [clean] : parts;
    }

    [GeneratedRegex(@"[\p{L}']+")]
    private static partial Regex WordRegex();

    [GeneratedRegex(@"(?<=[.!?…])\s+")]
    private static partial Regex SentenceSplit();
}
