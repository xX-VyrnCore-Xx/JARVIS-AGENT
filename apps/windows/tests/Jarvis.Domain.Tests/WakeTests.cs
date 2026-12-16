using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

public class WakeTests
{
    [Theory]
    [InlineData("Jarvis, che ore sono?", "che ore sono")]
    [InlineData("ehi Giarvis leggi le mie mail", "leggi le mie mail")]
    [InlineData("Jarvis", "")]
    [InlineData("Garvis apri il calendario", "apri il calendario")]
    public void The_wake_word_is_found_even_when_the_recognizer_misspells_it(string heard, string command)
    {
        Assert.Equal(command, WakeWord.Find(heard)?.Command);
    }

    [Theory]
    [InlineData("che ore sono")]
    [InlineData("tavolo marvin servizio")]
    [InlineData("")]
    public void Text_without_the_name_is_not_a_wake(string heard)
    {
        Assert.Null(WakeWord.Find(heard));
    }

    [Fact]
    public void Always_listening_drops_everything_without_the_name_and_a_bare_name_arms_the_next_utterance()
    {
        var c = new WakeController();
        Assert.Equal(WakeAction.Drop, c.OnTranscript("stasera ceniamo tardi").Action);
        Assert.False(c.AwaitingCommand);
        Assert.Equal(new WakeDecision(WakeAction.Send, "che tempo fa"), c.OnTranscript("Jarvis che tempo fa"));
        Assert.Equal(WakeAction.ArmNext, c.OnTranscript("Jarvis").Action);
        Assert.True(c.AwaitingCommand);
        Assert.Equal(new WakeDecision(WakeAction.Send, "leggi le mail"), c.OnTranscript("leggi le mail"));
        Assert.False(c.AwaitingCommand);
        c.OnTranscript("Jarvis");
        Assert.Equal(new WakeDecision(WakeAction.Send, "dimmi l'ora"), c.OnTranscript("Jarvis dimmi l'ora"));
        c.OnTranscript("Jarvis");
        c.Reset();
        Assert.Equal(WakeAction.Drop, c.OnTranscript("leggi le mail").Action);
    }

    [Fact]
    public void Speech_defaults_to_italian_unless_the_text_is_clearly_english()
    {
        Assert.Equal("it", LocalSpeech.LanguageOf("Ok."));
        Assert.Equal("it", LocalSpeech.LanguageOf("Sono le dieci e mezza."));
        Assert.Equal("it", LocalSpeech.LanguageOf("Oggi hai tre mail da leggere con me"));
        Assert.Equal("en", LocalSpeech.LanguageOf("The meeting starts at ten and I will bring the report with me."));
    }

    [Fact]
    public void Long_replies_are_split_into_sentences_so_the_first_can_start_at_once()
    {
        Assert.Equal(["Ciao Mattia.", "Oggi hai tre mail!", "Vuoi che le legga?"], LocalSpeech.Sentences("Ciao Mattia. Oggi hai tre mail! Vuoi che le legga?"));
        Assert.Equal(["Uno solo"], LocalSpeech.Sentences("Uno solo"));
        Assert.Empty(LocalSpeech.Sentences("   "));
    }
}
