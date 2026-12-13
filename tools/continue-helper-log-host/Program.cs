using System.Buffers.Binary;
using System.Text;
using System.Text.Json;

const string HostVersion = "1";
const string MutexName = @"Local\ChatDevKitContinueHelperDiagnosticLog";

static string LogDirectory()
{
    var localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
    return Path.Combine(localAppData, "ChatDevKitContinueHelper", "logs");
}

static string DailyLogPath(DateTimeOffset timestamp)
{
    return Path.Combine(LogDirectory(), timestamp.ToLocalTime().ToString("yyyy-MM-dd") + ".jsonl");
}

static DateTimeOffset EventTimestamp(JsonElement element)
{
    if (
        element.ValueKind == JsonValueKind.Object &&
        element.TryGetProperty("ts", out var ts) &&
        ts.ValueKind == JsonValueKind.String &&
        DateTimeOffset.TryParse(ts.GetString(), out var parsed)
    )
    {
        return parsed;
    }
    return DateTimeOffset.Now;
}

static JsonDocument? ReadMessage(Stream input)
{
    Span<byte> header = stackalloc byte[4];
    var read = 0;
    while (read < header.Length)
    {
        var count = input.Read(header[read..]);
        if (count == 0) return null;
        read += count;
    }

    var length = BinaryPrimitives.ReadInt32LittleEndian(header);
    if (length <= 0 || length > 8 * 1024 * 1024)
    {
        throw new InvalidDataException($"Invalid native message length: {length}");
    }

    var payload = new byte[length];
    var offset = 0;
    while (offset < payload.Length)
    {
        var count = input.Read(payload, offset, payload.Length - offset);
        if (count == 0) throw new EndOfStreamException("Unexpected EOF in native message");
        offset += count;
    }
    return JsonDocument.Parse(payload);
}

static void WriteMessage(Stream output, object response)
{
    var payload = JsonSerializer.SerializeToUtf8Bytes(response);
    Span<byte> header = stackalloc byte[4];
    BinaryPrimitives.WriteInt32LittleEndian(header, payload.Length);
    output.Write(header);
    output.Write(payload);
    output.Flush();
}

static (int Count, string LastPath) AppendEvents(JsonElement root)
{
    if (!root.TryGetProperty("events", out var events) || events.ValueKind != JsonValueKind.Array)
    {
        throw new InvalidDataException("append requires an events array");
    }

    if (events.GetArrayLength() > 100)
    {
        throw new InvalidDataException("too many diagnostic events");
    }

    var grouped = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
    var count = 0;
    foreach (var item in events.EnumerateArray())
    {
        if (item.ValueKind != JsonValueKind.Object)
        {
            throw new InvalidDataException("invalid diagnostic event");
        }

        // Only the standalone helper's fixed diagnostic vocabulary is accepted.
        // Unknown fields (including conversation text or credentials) are never logged.
        var eventName = item.TryGetProperty("event", out var eventField) && eventField.ValueKind == JsonValueKind.String
            ? eventField.GetString() : null;
        if (eventName is not ("send.dispatched" or "send.confirmed" or "migration.completed" or "migration.target-opened" or "tab.refresh"))
        {
            throw new InvalidDataException("unknown diagnostic event");
        }
        var state = item.TryGetProperty("state", out var stateField) && stateField.ValueKind == JsonValueKind.String
            ? stateField.GetString() : null;
        if (state is not ("" or "continue" or "queue" or "goal" or "source-handoff" or "target-handoff"))
        {
            state = "";
        }
        var timestamp = EventTimestamp(item);
        var tabId = item.TryGetProperty("tabId", out var tabField) && tabField.ValueKind == JsonValueKind.Number && tabField.TryGetInt32(out var id)
            ? (int?)id : null;
        var version = item.TryGetProperty("extensionVersion", out var versionField) && versionField.ValueKind == JsonValueKind.String
            ? versionField.GetString() : null;
        if (!Version.TryParse(version, out _)) version = null;
        var path = DailyLogPath(timestamp);
        if (!grouped.TryGetValue(path, out var lines))
        {
            lines = [];
            grouped[path] = lines;
        }
        lines.Add(JsonSerializer.Serialize(new { ts = timestamp, extensionVersion = version, @event = eventName, tabId, state }));
        count++;
    }

    Directory.CreateDirectory(LogDirectory());
    using var mutex = new Mutex(false, MutexName);
    var lockAcquired = false;
    try
    {
        lockAcquired = mutex.WaitOne(TimeSpan.FromSeconds(10));
    }
    catch (AbandonedMutexException)
    {
        lockAcquired = true;
    }
    if (!lockAcquired)
    {
        throw new IOException("Timed out waiting for diagnostic log writer lock");
    }

    try
    {
        foreach (var pair in grouped)
        {
            using var stream = new FileStream(
                pair.Key,
                FileMode.Append,
                FileAccess.Write,
                FileShare.ReadWrite,
                4096,
                FileOptions.WriteThrough
            );
            using var writer = new StreamWriter(stream, new UTF8Encoding(false));
            foreach (var line in pair.Value)
            {
                writer.WriteLine(line);
            }
            writer.Flush();
        }
    }
    finally
    {
        mutex.ReleaseMutex();
    }

    return (count, grouped.Keys.LastOrDefault() ?? DailyLogPath(DateTimeOffset.Now));
}

using var input = Console.OpenStandardInput();
using var output = Console.OpenStandardOutput();

while (true)
{
    JsonDocument? message = null;
    try
    {
        message = ReadMessage(input);
        if (message is null) break;

        var root = message.RootElement;
        var type = root.TryGetProperty("type", out var typeElement)
            ? typeElement.GetString() ?? ""
            : "";

        if (type == "status")
        {
            var today = DailyLogPath(DateTimeOffset.Now);
            WriteMessage(output, new
            {
                ok = true,
                hostVersion = HostVersion,
                logDirectory = LogDirectory(),
                currentLogPath = today,
                currentLogExists = File.Exists(today),
            });
            continue;
        }

        if (type == "append")
        {
            var result = AppendEvents(root);
            WriteMessage(output, new
            {
                ok = true,
                hostVersion = HostVersion,
                eventsWritten = result.Count,
                currentLogPath = result.LastPath,
            });
            continue;
        }

        WriteMessage(output, new { ok = false, error = "unknown message type" });
    }
    catch (Exception error)
    {
        try
        {
            WriteMessage(output, new { ok = false, error = error.Message });
        }
        catch
        {
            break;
        }
    }
    finally
    {
        message?.Dispose();
    }
}
