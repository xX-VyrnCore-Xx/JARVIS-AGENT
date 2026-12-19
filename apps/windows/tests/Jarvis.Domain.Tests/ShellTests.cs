using Jarvis.Domain;

namespace Jarvis.Domain.Tests;

public class ShellTests
{
    private static readonly DateTimeOffset T0 = new(2026, 1, 1, 0, 0, 0, TimeSpan.Zero);

    [Fact]
    public void Every_section_has_an_italian_label_and_an_entry()
    {
        var shell = new ShellModel(new ConnectionModel());
        Assert.Equal(Enum.GetValues<Section>().Length, shell.Entries.Count);
        Assert.All(shell.Entries, e => Assert.NotEqual(e.Section.ToString(), e.Title));
        Assert.Equal("Conversazioni", shell.Entries.Single(e => e.Section == Section.Conversations).Title);
    }

    [Fact]
    public void Unavailable_sections_cannot_be_selected_and_say_why()
    {
        var shell = new ShellModel(new ConnectionModel());
        Assert.False(shell.TrySelect(Section.Memory));
        Assert.Equal(Section.Overview, shell.Selected);
        Assert.False(shell.Entries.Single(e => e.Section == Section.Memory).Available);
        Assert.False(string.IsNullOrEmpty(shell.Entries.Single(e => e.Section == Section.Memory).UnavailableReason));
        Assert.True(shell.TrySelect(Section.Conversations));
        Assert.Equal(Section.Conversations, shell.Selected);
    }

    [Fact]
    public void Link_banner_follows_the_connection_model_and_starts_not_online()
    {
        var link = new ConnectionModel();
        var shell = new ShellModel(link);
        Assert.Equal(LinkKind.Connecting, shell.Link);
        Assert.False(shell.CommandsEnabled);
        link.Confirmed(T0);
        Assert.Equal("Collegato al Core", shell.LinkText);
        Assert.True(shell.CommandsEnabled);
        link.Failed(T0.AddSeconds(1));
        Assert.Equal("Core non raggiungibile", shell.LinkText);
        Assert.False(shell.CommandsEnabled);
    }

    [Fact]
    public void Settings_requests_are_checked_before_they_leave_this_machine()
    {
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("nope")));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("workspace", Workspace: "C:\\Users\\me")));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("workspace", Workspace: "/a/../b")));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("workspace", Workspace: "/")));
        Assert.Null(SettingsRules.Validate(new SettingsChange("workspace", Workspace: "/Users/me/Progetti")));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("telegram", Enabled: true)));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("telegram", TelegramIds: "12x", Enabled: true)));
        Assert.Null(SettingsRules.Validate(new SettingsChange("telegram", TelegramIds: "123, 456", Enabled: true)));
        Assert.Null(SettingsRules.Validate(new SettingsChange("telegram", Enabled: false)));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("github", GithubUser: "a/b", Enabled: true)));
        Assert.Null(SettingsRules.Validate(new SettingsChange("github", GithubUser: "octo-cat", Enabled: true)));
        Assert.NotNull(SettingsRules.Validate(new SettingsChange("github", GithubUser: "octo", Token: "a\nb", Enabled: true)));
        Assert.Null(SettingsRules.Validate(new SettingsChange("weather", Enabled: true)));
    }
}
