using System.Text.Json;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class ExplorerListing : UserControl
{
    public ExplorerListing() => InitializeComponent();
    internal ListView Rows => FolderEntries;
    internal Button[] Headers => [NameHeader, TypeHeader, SizeHeader, DateHeader];
}

public sealed partial class SharedEntry
{
    internal SharedEntry(JsonElement item)
    {
        Id = item.GetProperty("id").GetInt32();
        Name = item.GetProperty("name").GetString() ?? "";
        Kind = item.GetProperty("kind").GetString() ?? "";
        TypeLabel = item.GetProperty("type").GetString() ?? "";
        Modified = item.GetProperty("modified").GetString() ?? "";
        if (item.GetProperty("size").ValueKind == JsonValueKind.Number) Bytes = item.GetProperty("size").GetUInt64();
    }

    internal int Id { get; }
    internal string Kind { get; }
    internal ulong? Bytes { get; }
    public string Name { get; }
    public string Modified { get; }
    public string TypeLabel { get; }
    public string Glyph => Kind switch { "folder" => "\uE8B7", "link" => "\uE71B", _ => "\uE7C3" };
    public string SizeLabel => Bytes is ulong size ? Size(size) : "—";
    public string Description => $"{Name}   ·   {(Kind == "link" ? "Link — copy only" : Bytes is ulong size ? $"{size:N0} bytes" : TypeLabel)}   ·   {Modified}";

    internal static string Size(ulong bytes)
    {
        string[] units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
        double amount = bytes;
        int index = 0;
        while (amount >= 1024 && index < units.Length - 1) { amount /= 1024; index++; }
        return index == 0 ? $"{bytes:N0} B" : $"{amount:N1} {units[index]}";
    }
}
