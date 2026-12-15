using System.Text.Json;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Jarvis.V1;

namespace Jarvis.Contracts.Tests;

/// <summary>
/// Windows-side consumer of the shared contract fixtures (REQ-TEC-002).
/// Validation rules are Rust-owned; this proves the .NET bindings round-trip every fixture.
/// This runs on any .NET host; it does NOT verify WinUI 3 / Windows App SDK (BLOCKED on non-Windows).
/// </summary>
public class FixtureTests
{
    private static readonly string[] ExpectedErrorClasses =
    [
        "Unspecified", "InvalidArgument", "Unauthenticated", "PermissionDenied", "Conflict",
        "ResourceExhausted", "Unavailable", "DeadlineExceeded", "Internal", "UnknownEffect",
    ];

    private static JsonElement Cases(string file)
    {
        var path = Path.Combine(AppContext.BaseDirectory, "fixtures", file);
        using var doc = JsonDocument.Parse(File.ReadAllText(path));
        return doc.RootElement.GetProperty("cases").Clone();
    }

    private static Timestamp? Ts(JsonElement v) =>
        v.ValueKind == JsonValueKind.Null
            ? null
            : Timestamp.FromDateTimeOffset(DateTimeOffset.Parse(v.GetString()!, null,
                System.Globalization.DateTimeStyles.AssumeUniversal));

    public static IEnumerable<object[]> CommandNames() =>
        Cases("command_envelope.cases.json").EnumerateArray().Select(c => new object[] { c.GetProperty("name").GetString()! });

    public static IEnumerable<object[]> EventNames() =>
        Cases("event_envelope.cases.json").EnumerateArray().Select(c => new object[] { c.GetProperty("name").GetString()! });

    [Theory]
    [MemberData(nameof(CommandNames))]
    public void CommandRoundTrips(string name)
    {
        var e = Cases("command_envelope.cases.json").EnumerateArray()
            .First(c => c.GetProperty("name").GetString() == name).GetProperty("envelope");
        var msg = new CommandEnvelope
        {
            CommandId = e.GetProperty("command_id").GetString()!,
            PrincipalId = e.GetProperty("principal_id").GetString()!,
            CorrelationId = e.GetProperty("correlation_id").GetString()!,
            SchemaVersion = e.GetProperty("schema_version").GetUInt32(),
            ExpectedRevision = e.GetProperty("expected_revision").GetUInt64(),
            Deadline = Ts(e.GetProperty("deadline")),
            CommandType = e.GetProperty("command_type").GetString()!,
            Payload = ByteString.CopyFrom(new byte[e.GetProperty("payload_len").GetInt32()]),
        };
        var parsed = CommandEnvelope.Parser.ParseFrom(msg.ToByteArray());
        Assert.Equal(msg, parsed);
        Assert.Equal(e.GetProperty("deadline").ValueKind != JsonValueKind.Null, parsed.Deadline is not null);
    }

    [Theory]
    [MemberData(nameof(EventNames))]
    public void EventRoundTrips(string name)
    {
        var e = Cases("event_envelope.cases.json").EnumerateArray()
            .First(c => c.GetProperty("name").GetString() == name).GetProperty("envelope");
        var cls = System.Enum.Parse<DataClassification>(
            e.GetProperty("classification").GetString()!.Replace("DATA_CLASSIFICATION_", "").Replace("_", ""),
            ignoreCase: true);
        var msg = new EventEnvelope
        {
            EventId = e.GetProperty("event_id").GetString()!,
            AggregateId = e.GetProperty("aggregate_id").GetString()!,
            Sequence = e.GetProperty("sequence").GetUInt64(),
            Timestamp = Ts(e.GetProperty("timestamp")),
            CausationId = e.GetProperty("causation_id").GetString()!,
            Classification = cls,
            SchemaVersion = e.GetProperty("schema_version").GetUInt32(),
            EventType = e.GetProperty("event_type").GetString()!,
            Payload = ByteString.CopyFrom(new byte[e.GetProperty("payload_len").GetInt32()]),
        };
        var parsed = EventEnvelope.Parser.ParseFrom(msg.ToByteArray());
        Assert.Equal(msg, parsed);
    }

    [Fact]
    public void ErrorClassesMatchSpec()
    {
        var names = System.Enum.GetNames<ErrorClass>().Order().ToArray();
        var expected = ExpectedErrorClasses.Order().ToArray();
        Assert.Equal(expected, names);
    }
}
