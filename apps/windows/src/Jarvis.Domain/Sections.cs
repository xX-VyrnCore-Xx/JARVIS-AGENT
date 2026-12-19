namespace Jarvis.Domain;

/// <summary>Navigation sections of the Experience Architecture (REQ-UX-002); the same set as the macOS client.</summary>
public enum Section
{
    Overview, Conversations, Workspace, Agents, Tasks, Goals, Automations, Memory,
    Knowledge, Tools, Integrations, Intelligence, Devices, Security, System, Settings,
}

public sealed record Availability(bool Available, string? Reason = null);

/// <summary>What this Windows client build actually implements. A section not listed is shown unavailable with its reason, never with placeholder data.</summary>
public static class Capabilities
{
    public static Availability Of(Section s) => s switch
    {
        Section.Overview or Section.Conversations or Section.Tools or Section.Settings => new(true),
        _ => new(false, "Not implemented in the Windows client yet."),
    };
}
