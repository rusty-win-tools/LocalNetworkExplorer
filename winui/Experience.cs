using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly DispatcherTimer requestTimer = new() { Interval = TimeSpan.FromMilliseconds(200) };
    private readonly DispatcherTimer filterTimer = new() { Interval = TimeSpan.FromMilliseconds(260) };

    partial void OnPreviewClosed()
    {
        requestTimer.Stop();
        filterTimer.Stop();
    }

    private static StackPanel ExplorerStack(params UIElement[] children)
    {
        var stack = new StackPanel { Spacing = 10 };
        foreach (var child in children) stack.Children.Add(child);
        return stack;
    }

    private static StackPanel ExplorerRow(params UIElement[] children)
    {
        var row = ExplorerStack(children);
        row.Orientation = Orientation.Horizontal;
        return row;
    }

    private static TextBlock ExplorerText(string text = "") => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true,
    };

    private static string Field(JsonElement item, string key) => item.GetProperty(key).GetString() ?? "";

    private void CopyLocation(string path)
    {
        var data = new DataPackage();
        data.SetText(path);
        if (!Clipboard.SetContentWithOptions(data, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false }))
            throw new InvalidOperationException("Clipboard busy. Try again.");
        Notify("Path copied.", InfoBarSeverity.Success);
    }

    private void BuildPages()
    {
        var page = new Grid { RowSpacing = 10 };
        var back = IconButton("\uE72B", "Back");
        var forward = IconButton("\uE72A", "Forward");
        var up = IconButton("\uE74A", "Parent folder");
        var refresh = IconButton("\uE72C", "Refresh folder");
        var star = IconButton("\uE734", "Save open folder as favorite");
        var address = new TextBox { PlaceholderText = @"Mapped folder, e.g. Z:\Projects", MaxLength = 4096 };
        AutomationProperties.SetName(address, "Mapped folder address");
        var crumbs = new BreadcrumbBar();
        var filter = new TextBox { PlaceholderText = "Filter these names", MaxLength = 255, MinWidth = 110 };
        AutomationProperties.SetName(filter, "Filter this folder by name");
        var folders = new CheckBox { Content = "Folders only" };
        var column = new ComboBox { ItemsSource = new[] { "Name", "Type", "Size", "Modified" }, SelectedIndex = 0 };
        AutomationProperties.SetName(column, "Sort folders and files by");
        var descending = new CheckBox { Content = "Descending" };
        var listing = new ExplorerListing();
        var headers = listing.Headers;
        var rows = listing.Rows;
        var empty = ExplorerText("Enter a trusted mapped address or drop one folder to fill the address bar. Choose Go to browse.");
        empty.HorizontalAlignment = HorizontalAlignment.Center;
        empty.VerticalAlignment = VerticalAlignment.Center;
        var detail = ExplorerText();
        detail.MaxLines = 2;
        detail.TextTrimming = TextTrimming.CharacterEllipsis;
        var count = Caption("");
        var note = ExplorerText();
        var browseProgress = new ProgressBar { IsIndeterminate = true };
        var drivesProgress = new ProgressBar { IsIndeterminate = true };
        var driveStatus = ExplorerText("List existing Windows mappings. This does not list the contents of any share.");
        var directoryStatus = Caption("");
        var driveResults = ExplorerStack();
        var favoriteResults = ExplorerStack();
        var favoriteStatus = ExplorerText();
        var favoriteInput = new TextBox { Header = "Save a mapped folder without opening it", PlaceholderText = @"Z:\Projects", MaxLength = 4096 };
        var favoriteSearch = new TextBox { PlaceholderText = "Filter saved and recent paths", MaxLength = 255 };
        AutomationProperties.SetName(favoriteSearch, "Filter saved and recent paths");
        var recentResults = ExplorerStack();
        var imported = new ListView { MaxHeight = 205, SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetName(imported, "Mapped folder addresses to review");
        var importDetail = ExplorerText();
        var importReview = ExplorerStack();
        var browseError = new InfoBar { Severity = InfoBarSeverity.Error };
        var drivesError = new InfoBar { Severity = InfoBarSeverity.Error };
        var controls = ExplorerStack();
        var next = IconButton("\uE76C", "Next page");
        var previous = IconButton("\uE76B", "Previous page");
        var open = new Button { Content = "Open folder", Style = StyleFor("AccentButtonStyle") };
        var copy = new Button { Content = "Copy folder" };
        var reveal = new Button { Content = "Show in Explorer" };
        var cancel = new Button { Content = "Cancel" };
        var cancelDrives = new Button { Content = "Cancel" };
        var drivePage = new ScrollViewer();
        var favoritesPage = new ScrollViewer();
        string current = "";
        string[] breadcrumbPaths = [], savedPaths = [], recentPaths = [], importPaths = [];
        long version = 0, request = 0, epoch = 0;
        int offset = 0, pageSize = 1, total = 0, requestPage = -1;
        bool polling = false, rendering = false, filtering = false, filterAgain = false, busy = false;
        bool savingFavorite = false, readingFavorites = false;
        bool canBack = false, canForward = false, canUp = false;
        SharedEntry? Selection() => rows.SelectedItem as SharedEntry;
        bool IsSaved(string path) => savedPaths.Contains(path, StringComparer.OrdinalIgnoreCase);
        void DisplayStar()
        {
            bool saved = IsSaved(current);
            string label = saved ? "Remove folder from favorites" : "Save folder as favorite";
            ((FontIcon)star.Content).Glyph = saved ? "\uE735" : "\uE734";
            ToolTipService.SetToolTip(star, label);
            AutomationProperties.SetName(star, label);
        }

        void UpdateSelection()
        {
            var selected = Selection();
            open.IsEnabled = !busy && selected?.Kind == "folder";
            copy.Content = selected == null ? "Copy folder" : "Copy path";
            copy.IsEnabled = !busy && current.Length > 0;
            reveal.IsEnabled = !busy && selected is { Kind: not "link" };
            detail.Text = selected == null ? current :
                $"{selected.Name}   ·   {(selected.Kind == "link" ? "Link — copy only" : selected.Bytes is ulong bytes ? $"{bytes:N0} bytes" : "Folder")}   ·   {selected.Modified}";
            ToolTipService.SetToolTip(detail, detail.Text);
        }

        void State(bool reading)
        {
            busy = reading;
            bool browsing = reading && requestPage == 0;
            bool mapping = reading && requestPage == 2;
            browseProgress.Visibility = directoryStatus.Visibility = cancel.Visibility = ShowIf(browsing);
            drivesProgress.Visibility = cancelDrives.Visibility = ShowIf(mapping);
            address.IsEnabled = !reading;
            back.IsEnabled = !reading && canBack;
            forward.IsEnabled = !reading && canForward;
            up.IsEnabled = !reading && canUp;
            refresh.IsEnabled = star.IsEnabled = !reading && current.Length > 0;
            foreach (var header in headers) header.IsEnabled = refresh.IsEnabled;
            controls.Visibility = crumbs.Visibility = ShowIf(current.Length > 0);
            filter.IsEnabled = column.IsEnabled = folders.IsEnabled = descending.IsEnabled = !reading;
            previous.IsEnabled = !reading && offset > 0;
            next.IsEnabled = !reading && offset + pageSize < total;
            UpdateSelection();
        }

        void Display(JsonElement data)
        {
            rendering = true;
            try
            {
                var nextVersion = data.GetProperty("version").GetInt64();
                bool navigated = version != nextVersion;
                version = nextVersion;
                current = Field(data, "path");
                if (navigated) address.Text = current;
                DisplayStar();
                canBack = data.GetProperty("back").GetBoolean();
                canForward = data.GetProperty("forward").GetBoolean();
                canUp = data.GetProperty("up").GetBoolean();
                var parts = data.GetProperty("crumbs").EnumerateArray().ToArray();
                breadcrumbPaths = parts.Select(p => p[1].GetString() ?? "").ToArray();
                crumbs.ItemsSource = parts.Select(p => p[0].GetString()).ToArray();
                filter.Text = Field(data, "filter");
                column.SelectedItem = Field(data, "sort");
                folders.IsChecked = data.GetProperty("folders").GetBoolean();
                descending.IsChecked = data.GetProperty("descending").GetBoolean();
                for (int i = 0; i < headers.Length; i++)
                {
                    string order = column.SelectedIndex == i ? descending.IsChecked == true ? " ↓" : " ↑" : "";
                    headers[i].Content = $"{column.Items[i]}{order}";
                }
                var files = data.GetProperty("rows").EnumerateArray().Select(item => new SharedEntry(item)).ToArray();
                rows.ItemsSource = files;
                if (data.GetProperty("selected").ValueKind == JsonValueKind.Number)
                {
                    int selected = data.GetProperty("selected").GetInt32();
                    rows.SelectedIndex = Array.FindIndex(files, item => item.Id == selected);
                }
                if (files.Length > 0) rows.ScrollIntoView(rows.SelectedItem ?? files[0]);
                offset = data.GetProperty("start").GetInt32();
                pageSize = data.GetProperty("page").GetInt32();
                total = data.GetProperty("visible").GetInt32();
                int skipped = data.GetProperty("skipped").GetInt32();
                bool truncated = data.GetProperty("truncated").GetBoolean();
                note.Text = (truncated ? "Only the first 10,000 entries were read. " : "") +
                    (skipped > 0 ? $"{skipped:N0} unreadable or unsupported items skipped." : "");
                note.Visibility = ShowIf(note.Text.Length > 0);
                empty.Text = data.GetProperty("total").GetInt32() == 0 ? "No supported items in this folder." : "No items match this filter.";
                empty.Visibility = ShowIf(total == 0);
                var range = total == 0 ? "0 items" : $"{offset + 1:N0}–{offset + files.Length:N0} of {total:N0}";
                count.Text = $"{range}    ·    {SharedEntry.Size(data.GetProperty("bytes").GetUInt64())} in files";
                State(busy);
            }
            finally { rendering = false; }
        }

        async Task Filter(int? start = null)
        {
            if (busy || rendering || current.Length == 0) return;
            if (filtering) { filterAgain = true; return; }
            filtering = true;
            try
            {
                var expected = epoch;
                var query = new
                {
                    op = "filter", version, id = Selection()?.Id, filter = filter.Text, folders = folders.IsChecked == true,
                    sort = column.SelectedItem as string, descending = descending.IsChecked == true, offset = start,
                };
                var data = await CallAsync(query);
                if (expected == epoch && !filterAgain && query.filter == filter.Text && query.folders == folders.IsChecked &&
                    query.sort == column.SelectedItem as string && query.descending == descending.IsChecked) Display(data);
            }
            finally
            {
                filtering = false;
                if (filterAgain) { filterAgain = false; filterTimer.Start(); }
            }
        }

        void QueueFilter()
        {
            if (rendering) return;
            filterTimer.Stop();
            filterTimer.Start();
        }

        async Task Cancel()
        {
            if (!busy) return;
            var expected = ++epoch;
            long id = request;
            requestTimer.Stop();
            if (requestPage == 2) driveStatus.Text = "Request cancelled. List drives to try again.";
            State(false);
            if (id != 0)
            {
                var committed = await CallAsync(new { op = "cancel", request = id, version });
                if (expected == epoch && committed.ValueKind == JsonValueKind.Object) Display(committed);
            }
        }

        async Task Read(object command, int targetPage = 0)
        {
            if (busy) throw new InvalidOperationException("Wait for the current request or cancel it.");
            if (targetPage == 0 && page.Visibility != Visibility.Visible) GoTo(0);
            browseError.IsOpen = drivesError.IsOpen = false;
            filterTimer.Stop();
            var expected = ++epoch;
            request = 0;
            requestPage = targetPage;
            if (targetPage == 2) driveStatus.Text = "Asking Windows for assigned letters…";
            directoryStatus.Text = "Waiting for Windows…";
            State(true);
            try
            {
                var started = await CallAsync(command);
                long id = started.GetInt64();
                if (expected != epoch)
                {
                    await CallAsync(new { op = "cancel", request = id });
                    return;
                }
                request = id;
                requestTimer.Start();
            }
            catch
            {
                if (expected == epoch) State(false);
                throw;
            }
        }

        Task Visit(string path) => Read(new { op = "open", path });
        Task Travel(string direction) => Read(new { op = "travel", version, id = Selection()?.Id, direction });
        Task Enter() => Selection()?.Kind == "folder" ? Read(new { op = "enter", version, id = Selection()?.Id }) : Task.CompletedTask;
        Task Reveal() => Read(new { op = "reveal", version, id = Selection()?.Id });
        async Task PrepareAddress(string[] paths)
        {
            if (busy) throw new InvalidOperationException("Cancel the current request before changing the address.");
            var result = await CallAsync(new { op = "draft", paths });
            string value = result.GetString() ?? throw new InvalidOperationException("Choose a mapped folder.");
            if (address.Text.Length > 0 && address.Text != current && address.Text != value &&
                !await ConfirmAsync("Replace the typed address?", "The current folder and saved favorites will not change.", "Replace")) return;
            if (busy) return;
            GoTo(0);
            browseError.IsOpen = false;
            rows.SelectedIndex = -1;
            address.Text = value;
            address.Focus(FocusState.Programmatic);
            address.SelectAll();
            Notify("Address filled in. Choose Go to check the mapping and browse. No folder has been contacted.");
        }

        bool Unreviewed() => importPaths.Any(path => !IsSaved(path));

        void ShowImport(string[] paths)
        {
            importPaths = paths;
            imported.ItemsSource = paths;
            imported.SelectedIndex = paths.Length > 0 ? 0 : -1;
            importReview.Visibility = ShowIf(paths.Length > 0);
        }

        async Task ReviewFavoritesFile(string[] paths)
        {
            if (busy || savingFavorite || readingFavorites) throw new InvalidOperationException("Finish the current request first.");
            readingFavorites = true;
            try
            {
                var result = await CallAsync(new { op = "reviewFavorites", paths });
                var proposed = result.Deserialize<string[]>() ?? [];
                if (Unreviewed() && !await ConfirmAsync("Replace the current list?",
                    "Unsaved items in the previous review will be dismissed. Your saved favorites and files will not change.", "Replace")) return;
                ShowImport(proposed);
                GoTo(1);
                favoritesPage.ChangeView(null, 0, null);
                Notify($"Review {proposed.Length} mapped addresses. No favorites were saved or drives contacted.");
            }
            finally { readingFavorites = false; }
        }

        ReceivePathsAsync = ReviewFavoritesFile;
        page.AllowDrop = true;
        page.DragOver += (_, args) =>
        {
            if (!busy && args.DataView.Contains(StandardDataFormats.StorageItems)) args.AcceptedOperation = DataPackageOperation.Copy;
        };
        page.Drop += async (_, args) =>
        {
            args.Handled = true;
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            await GuardAsync(async () =>
            {
                var items = await args.DataView.GetStorageItemsAsync();
                if (items.Count != 1 || items[0] is not StorageFolder) throw new InvalidOperationException("Drop one mapped folder.");
                await PrepareAddress([items[0].Path]);
            });
        };

        async Task Copy(bool folder)
        {
            var path = await CallAsync(new { op = "path", version, id = folder ? null : Selection()?.Id });
            CopyLocation(path.GetString() ?? throw new InvalidOperationException("No selected path."));
        }

        void ShowDrives(JsonElement drives)
        {
            driveResults.Children.Clear();
            driveStatus.Text = drives.GetArrayLength() == 0 ? "No network drives are mapped in Windows." :
                $"{drives.GetArrayLength()} mappings. Letters follow the current Windows assignment.";
            foreach (var item in drives.EnumerateArray())
            {
                string root = Field(item, "root"), remote = Field(item, "remote");
                var pane = ExplorerStack(Heading(root), ExplorerText(remote.Length == 0 ? "Disconnected. Reconnect in Windows first." : remote));
                var buttons = ExplorerRow(ActionButton("Copy drive path", () => { CopyLocation(root); return Task.CompletedTask; }));
                if (remote.Length > 0) buttons.Children.Insert(0, ActionButton("Open drive", () => Visit(root), true));
                buttons.Children.Add(ActionButton("Save as favorite", () => Favorites(root, true)));
                pane.Children.Add(buttons);
                driveResults.Children.Add(Card(pane));
            }
        }

        async Task Poll()
        {
            if (polling || !busy || request == 0) return;
            long expected = epoch;
            polling = true;
            try
            {
                var result = await CallAsync(new { op = "poll", request });
                if (expected != epoch) return;
                string state = Field(result, "state");
                if (state == "busy")
                {
                    var label = $"{result.GetProperty("seconds").GetInt32()}s of 15s";
                    if (requestPage == 2) driveStatus.Text = $"Checking mappings   ·   {label}";
                    else directoryStatus.Text = $"Windows request   ·   {result.GetProperty("count").GetInt32():N0} entries   ·   {label}";
                    return;
                }
                requestTimer.Stop();
                State(false);
                if (state == "folder") Display(result.GetProperty("view"));
                else if (state == "drives") ShowDrives(result.GetProperty("drives"));
                else if (state == "revealed") Notify("Selection sent to File Explorer.");
                else if (state == "failed")
                {
                    int targetPage = requestPage;
                    var bar = targetPage == 2 ? drivesError : browseError;
                    var retry = new { op = "retry", request = result.GetProperty("request").GetInt64(), version = result.GetProperty("version").GetInt64() };
                    string target = Field(result, "target");
                    bar.Title = $"{Field(result, "action")} failed";
                    bar.Message = $"{target}  {Field(result, "message")}".Trim();
                    bar.ActionButton = ActionButton("Retry", () => Read(retry, targetPage));
                    bar.IsOpen = true;
                    if (targetPage == 2) driveStatus.Text = "Could not refresh mappings. Previous results are unchanged.";
                }
                else Notify("Request ended. Refresh to try again.", InfoBarSeverity.Warning);
            }
            catch
            {
                if (expected != epoch) return;
                requestTimer.Stop();
                State(false);
                if (requestPage == 2) driveStatus.Text = "Could not read mappings. Try again.";
                throw;
            }
            finally { polling = false; }
        }

        void DisplayPlaces()
        {
            string search = favoriteSearch.Text.Trim();
            favoriteResults.Children.Clear();
            recentResults.Children.Clear();
            foreach (string path in savedPaths.Where(p => p.Contains(search, StringComparison.OrdinalIgnoreCase)))
                favoriteResults.Children.Add(Card(ExplorerStack(ExplorerText(path), ExplorerRow(
                    ActionButton("Open", () => Visit(path), true),
                    ActionButton("Use address", () => PrepareAddress([path])),
                    ActionButton("Copy path", () => { CopyLocation(path); return Task.CompletedTask; }),
                    ActionButton("Remove", () => Favorites(path, false))))));
            favoriteStatus.Text = savedPaths.Length == 0 ? "No saved folders. Add an address or use the star in Browse." :
                $"{favoriteResults.Children.Count} of {savedPaths.Length} saved paths · 64 maximum. Drive letters follow the current mapping.";
            foreach (string path in recentPaths.Where(p => p.Contains(search, StringComparison.OrdinalIgnoreCase)))
            {
                var buttons = ExplorerRow(ActionButton("Use address", () => PrepareAddress([path])),
                    ActionButton("Copy path", () => { CopyLocation(path); return Task.CompletedTask; }));
                if (!IsSaved(path)) buttons.Children.Add(ActionButton("Save as favorite", () => Favorites(path, true)));
                recentResults.Children.Add(Card(ExplorerStack(ExplorerText(path), buttons)));
            }
            if (recentResults.Children.Count == 0) recentResults.Children.Add(Caption("No matching folders opened this session."));
            DisplayStar();
        }

        async Task Favorites(string? path = null, bool? keep = null)
        {
            if (savingFavorite) throw new InvalidOperationException("Wait for the favorite to finish saving.");
            if (keep == false && !await ConfirmAsync("Remove this favorite?", $"Remove {path} from the saved list only. Nothing on the drive changes.", "Remove")) return;
            if (keep == true && !await ConfirmAsync("Save a local favorite?", $"Remember {path} in plain text on this PC. This does not contact or reconnect a drive.", "Save")) return;
            JsonElement result;
            savingFavorite = keep.HasValue;
            try { result = await CallAsync(new { op = "favorites", path, keep }); }
            finally { if (keep.HasValue) savingFavorite = false; }
            savedPaths = result.Deserialize<string[]>() ?? [];
            DisplayStar();
            if (favoritesPage.Visibility == Visibility.Visible) DisplayPlaces();
            if (keep == true)
            {
                if (path == favoriteInput.Text) favoriteInput.Text = "";
                Notify("Favorite saved without contacting the folder.", InfoBarSeverity.Success);
            }
        }

        async Task Show(int index)
        {
            if (busy && requestPage != index) await Cancel();
            if (index == 1) recentPaths = (await CallAsync(new { op = "recent" })).Deserialize<string[]>() ?? [];
            if (index != 2 && !savingFavorite) await Favorites();
        }

        void Shortcut(VirtualKey key, VirtualKeyModifiers modifiers, Func<Task> action)
        {
            var shortcut = new KeyboardAccelerator { Key = key, Modifiers = modifiers };
            shortcut.Invoked += async (_, args) =>
            {
                if (page.Visibility != Visibility.Visible) return;
                args.Handled = true;
                await GuardAsync(action);
            };
            page.KeyboardAccelerators.Add(shortcut);
        }

        AddAccelerator(VirtualKey.L, VirtualKeyModifiers.Control, () =>
        {
            if (page.Visibility != Visibility.Visible) GoTo(0);
            address.Focus(FocusState.Keyboard);
            address.SelectAll();
        });
        Shortcut(VirtualKey.F, VirtualKeyModifiers.Control, () => { filter.Focus(FocusState.Keyboard); filter.SelectAll(); return Task.CompletedTask; });
        Shortcut(VirtualKey.Left, VirtualKeyModifiers.Menu, () => canBack ? Travel("back") : Task.CompletedTask);
        Shortcut(VirtualKey.Right, VirtualKeyModifiers.Menu, () => canForward ? Travel("forward") : Task.CompletedTask);
        Shortcut(VirtualKey.Up, VirtualKeyModifiers.Menu, () => canUp ? Travel("up") : Task.CompletedTask);
        Shortcut(VirtualKey.F5, VirtualKeyModifiers.None, () => current.Length == 0 ? Task.CompletedTask : Travel("refresh"));
        Shortcut(VirtualKey.Escape, VirtualKeyModifiers.None, async () =>
        {
            if (busy) await Cancel();
            else if (browseError.IsOpen) browseError.IsOpen = false;
            else rows.SelectedIndex = -1;
        });
        Shortcut(VirtualKey.C, VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift, () => Copy(true));
        Task ToggleFavorite() => current.Length == 0 || busy ? Task.CompletedTask : Favorites(current, !IsSaved(current));
        Shortcut(VirtualKey.D, VirtualKeyModifiers.Control, ToggleFavorite);
        var refreshDrives = new KeyboardAccelerator { Key = VirtualKey.F5 };
        refreshDrives.Invoked += async (_, e) =>
        {
            if (drivePage.Visibility != Visibility.Visible) return;
            e.Handled = true;
            await GuardAsync(() => Read(new { op = "drives" }, 2));
        };
        drivePage.KeyboardAccelerators.Add(refreshDrives);
        var dismiss = new KeyboardAccelerator { Key = VirtualKey.Escape };
        dismiss.Invoked += async (_, e) =>
        {
            if (drivePage.Visibility != Visibility.Visible) return;
            e.Handled = true;
            if (busy) await GuardAsync(Cancel);
            else drivesError.IsOpen = false;
        };
        drivePage.KeyboardAccelerators.Add(dismiss);
        var copyKey = new KeyboardAccelerator { Key = VirtualKey.C, Modifiers = VirtualKeyModifiers.Control };
        copyKey.Invoked += async (_, args) => { args.Handled = true; await GuardAsync(() => Copy(false)); };
        rows.KeyboardAccelerators.Add(copyKey);

        address.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(() => Visit(address.Text));
        };
        crumbs.ItemClicked += async (_, e) =>
        {
            if (e.Index >= 0 && e.Index < breadcrumbPaths.Length) await GuardAsync(() => Visit(breadcrumbPaths[e.Index]));
        };
        rows.PreviewKeyDown += async (_, e) =>
        {
            int delta = e.Key switch { VirtualKey.Up => -1, VirtualKey.Down => 1, VirtualKey.PageUp => -8, VirtualKey.PageDown => 8, _ => 0 };
            if (busy || filtering || delta == 0 || rows.Items.Count == 0) return;
            e.Handled = true;
            int target = rows.SelectedIndex < 0 ? (delta < 0 ? rows.Items.Count - 1 : 0) : rows.SelectedIndex + delta;
            if (target >= 0 && target < rows.Items.Count)
            {
                rows.SelectedIndex = target;
                rows.ScrollIntoView(rows.SelectedItem);
                return;
            }
            await GuardAsync(async () =>
            {
                long expected = epoch;
                var result = await CallAsync(new { op = "step", version, id = Selection()?.Id, delta });
                if (epoch == expected && !busy) Display(result);
            });
        };
        rows.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(Enter);
        };
        rows.DoubleTapped += async (_, _) => await GuardAsync(Enter);
        rows.RightTapped += (_, args) =>
        {
            if (busy) return;
            var element = args.OriginalSource as DependencyObject;
            while (element != null && element != rows && element is not ListViewItem)
                element = VisualTreeHelper.GetParent(element);
            if (element is not ListViewItem { Content: SharedEntry item } container) return;
            rows.SelectedItem = item;
            long opened = version;
            var menu = new MenuFlyout();
            void Command(string title, Func<Task> action)
            {
                var entry = new MenuFlyoutItem { Text = title };
                entry.Click += async (_, _) => await GuardAsync(async () =>
                {
                    if (busy || opened != version || !ReferenceEquals(item, Selection()))
                        throw new InvalidOperationException("The selection changed. Open the menu again.");
                    await action();
                });
                menu.Items.Add(entry);
            }
            if (item.Kind == "folder") Command("Open folder", Enter);
            Command("Copy path", () => Copy(false));
            if (item.Kind != "link") Command("Show in Explorer", Reveal);
            if (item.Kind == "folder") Command("Save as favorite", async () =>
            {
                var path = await CallAsync(new { op = "path", version = opened, id = item.Id });
                await Favorites(path.GetString(), true);
            });
            menu.ShowAt(container, args.GetPosition(container));
            args.Handled = true;
        };
        rows.SelectionChanged += (_, _) => UpdateSelection();
        filter.TextChanged += (_, _) => QueueFilter();
        folders.Click += (_, _) => QueueFilter();
        column.SelectionChanged += (_, _) => QueueFilter();
        descending.Click += (_, _) => QueueFilter();
        for (int i = 0; i < headers.Length; i++)
        {
            int index = i;
            AutomationProperties.SetName(headers[index], $"Sort by {column.Items[index]}");
            headers[index].Click += (_, _) =>
            {
                descending.IsChecked = index == column.SelectedIndex ? descending.IsChecked != true : index >= 2;
                column.SelectedIndex = index;
                QueueFilter();
            };
        }
        requestTimer.Tick += async (_, _) => await GuardAsync(Poll);
        filterTimer.Tick += async (_, _) => { filterTimer.Stop(); await GuardAsync(() => Filter()); };
        cancel.Click += async (_, _) => await GuardAsync(Cancel);
        cancelDrives.Click += async (_, _) => await GuardAsync(Cancel);
        back.Click += async (_, _) => await GuardAsync(() => Travel("back"));
        forward.Click += async (_, _) => await GuardAsync(() => Travel("forward"));
        up.Click += async (_, _) => await GuardAsync(() => Travel("up"));
        refresh.Click += async (_, _) => await GuardAsync(() => Travel("refresh"));
        star.Click += async (_, _) => await GuardAsync(ToggleFavorite);
        previous.Click += async (_, _) => await GuardAsync(() => Filter(Math.Max(0, offset - pageSize)));
        next.Click += async (_, _) => await GuardAsync(() => Filter(offset + pageSize));
        open.Click += async (_, _) => await GuardAsync(Enter);
        copy.Click += async (_, _) => await GuardAsync(() => Copy(false));
        reveal.Click += async (_, _) => await GuardAsync(Reveal);
        var clearFilter = IconButton("\uE894", "Clear filters");
        clearFilter.Click += (_, _) => { folders.IsChecked = false; filter.Text = ""; QueueFilter(); };
        controls.Children.Add(Row(column, filter, ExplorerRow(folders, descending, clearFilter)));
        note.Visibility = Visibility.Collapsed;
        var navigation = Row(ExplorerRow(back, forward, up, refresh), address, ExplorerRow(ActionButton("Go", () => Visit(address.Text), true), star));
        var top = ExplorerStack(navigation, crumbs, controls, browseProgress, browseError, note);
        var center = new Grid();
        center.Children.Add(listing);
        center.Children.Add(empty);
        var footer = ExplorerStack(ExplorerRow(directoryStatus, cancel), detail, Row(ExplorerRow(previous, next), count, ExplorerRow(open, copy, reveal)));
        page.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        page.RowDefinitions.Add(new RowDefinition());
        page.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetRow(center, 1);
        Grid.SetRow(footer, 2);
        page.Children.Add(top);
        page.Children.Add(center);
        page.Children.Add(footer);
        favoriteSearch.TextChanged += (_, _) => DisplayPlaces();
        string ChosenImport() => imported.SelectedItem as string ?? throw new InvalidOperationException("Select an address first.");
        imported.SelectionChanged += (_, _) => importDetail.Text = imported.SelectedItem as string ?? "";
        importReview.Visibility = Visibility.Collapsed;
        importReview.Children.Add(Card(ExplorerStack(Heading("Review imported addresses"), imported, importDetail,
            ExplorerRow(ActionButton("Save selected", () => Favorites(ChosenImport(), true), true),
                ActionButton("Use address", () => PrepareAddress([ChosenImport()])),
                ActionButton("Dismiss list", async () =>
                {
                    if (Unreviewed() && !await ConfirmAsync("Dismiss review?", "No files or saved favorites will be removed.", "Dismiss")) return;
                    ShowImport([]);
                })))));
        favoritesPage.AllowDrop = true;
        favoritesPage.DragOver += (_, args) =>
        {
            if (!busy && !readingFavorites && args.DataView.Contains(StandardDataFormats.StorageItems))
                args.AcceptedOperation = DataPackageOperation.Copy;
        };
        favoritesPage.Drop += async (_, args) =>
        {
            args.Handled = true;
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            await GuardAsync(async () => await ReviewFavoritesFile((await args.DataView.GetStorageItemsAsync()).Select(item => item.Path).ToArray()));
        };
        favoritesPage.Content = ExplorerStack(importReview, Card(ExplorerStack(favoriteInput,
            ExplorerText("Paths are stored locally as plain text. Saving does not test access or reconnect a drive."),
            ExplorerRow(ActionButton("Save favorite", () => Favorites(favoriteInput.Text, true), true), ActionButton("Reload", () => Show(1)),
                ActionButton("Review favorites file", async () =>
                {
                    if (await OpenFileAsync(".json") is { } file) await ReviewFavoritesFile([file]);
                })),
            ExplorerText("Choose or drop one local favorites.json file with up to 64 mapped addresses (1 MiB maximum). Review and save addresses individually."))),
            favoriteSearch, favoriteStatus, favoriteResults, Heading("Recent folders · this session"),
            ActionButton("Clear recent list", async () =>
            {
                if (recentPaths.Length == 0 || !await ConfirmAsync("Clear recent folders?", "Favorites and the Back and Forward buttons will not change.", "Clear")) return;
                await CallAsync(new { op = "clearRecent", confirmed = true });
                recentPaths = [];
                DisplayPlaces();
            }), recentResults);
        drivePage.Content = ExplorerStack(Card(ExplorerStack(Heading("Windows drive assignments"), driveStatus, drivesProgress, drivesError,
            ExplorerRow(ActionButton("List drives", () => Read(new { op = "drives" }, 2), true), cancelDrives),
            ExplorerText("Open only trusted paths. Windows may use your signed-in identity for access. This preview never creates mappings."))), driveResults);
        CanClosePreviewAsync = async () =>
        {
            if (savingFavorite || readingFavorites) return false;
            bool draft = !string.IsNullOrWhiteSpace(favoriteInput.Text) || Unreviewed() ||
                (!string.IsNullOrWhiteSpace(address.Text) && !address.Text.Equals(current, StringComparison.OrdinalIgnoreCase));
            if (!busy && !draft) return true;
            string detail = (busy ? "Cancel the current Windows request. " : "") +
                (draft ? "Unsaved addresses and any open import review will be lost." : "Your files and saved favorites will not change.");
            if (!await ConfirmAsync("Close Explorer?", detail, "Close")) return false;
            if (busy) await Cancel();
            return true;
        };
        State(false);
        AddPage("Browse", "\uE8B7", page, () => Show(0), ActionButton("Mapped drives", () => { GoTo(2); return Task.CompletedTask; }));
        AddPage("Favorites", "\uE734", favoritesPage, () => Show(1));
        AddPage("Mapped drives", "\uE968", drivePage, () => Show(2));
    }
}
