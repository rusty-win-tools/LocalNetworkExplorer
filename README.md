<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Local Network Explorer: Browse mapped drives and shared folders"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Local Network Explorer</h1>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#get-started">Get started</a> &middot; <a href="#keyboard-shortcuts">Shortcuts</a> &middot; <a href="#privacy-access-and-limits">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/LocalNetworkExplorer/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

A read-only Windows browser for shared folders you already know and network drives already mapped by Windows. It does not discover computers, enumerate shares on a server, scan ports or create drive mappings.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/LocalNetworkExplorer/releases/latest/download/LocalNetworkExplorer-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/LocalNetworkExplorer/releases/latest/download/LocalNetworkExplorer-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/LocalNetworkExplorer/releases/latest/download/LocalNetworkExplorer-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/LocalNetworkExplorer/releases/latest/download/LocalNetworkExplorer-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Local Network Explorer** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the ZIP to a folder and run `LocalNetworkExplorer.exe`. No setup is required.

The [latest release](https://github.com/rusty-win-tools/LocalNetworkExplorer/releases/latest) includes standalone executables and checksums.
To verify an MSI, ZIP or EXE, open PowerShell in your download folder and run
`Get-FileHash .\LocalNetworkExplorer-windows-x64.msi -Algorithm SHA256`, replacing the filename with yours.
Compare the hash with the entry for that filename in `SHA256SUMS.txt` from the same release.

Use Windows 10 or 11 with access to your chosen shares. No administrator access is required.

## Get started

1. In **Browse**, enter a full UNC folder such as `\\server\share\Projects` or a mapped path such as `Z:\Projects`, then press **Enter** or **Go**. Dropping a folder only fills in the address. A bare server name is not enough.
2. Alternatively, choose **Mapped drives → List drives**. This asks Windows about assigned drive letters, not the contents of the shares. Select **Open** on a mapping. If Windows reports it disconnected, reconnect in Windows first or enter the exact UNC path.
3. Double-click a folder or select it and press **Enter**. Use the breadcrumbs, back, forward and up buttons to navigate. Filter names in this folder, choose **Folders only**, or click a column heading to sort. Click again to reverse direction. Folders stay first.
4. Choose **Copy path** on a selection, **Copy folder** with nothing selected, or **Show in Explorer** to select an item in Windows File Explorer. Right-click a row for the same actions. Files are not launched.
5. Use the star beside the address to save the open folder. **Favorites → Add address** also works offline, without validating access. Removing a favorite removes only the saved path.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+L / Ctrl+F | Focus the address / filter |
| Alt+Left / Alt+Right / Alt+Up | Back / forward / parent |
| Up, Down, Page Up, Page Down | Move the selection in the listing |
| Enter / F5 | Open folder / refresh folder or mappings |
| Ctrl+C / Ctrl+Shift+C | Copy selected path / open folder path |
| Ctrl+D / Ctrl+B | Toggle favorite / toggle sidebar |
| Esc | Cancel a request, dismiss an error or clear the current selection |

## Privacy, access and limits

- Startup reads local preferences and favorites only. It never restores a network session. No internet service or app account is required. Browsing needs network reachability and permission to the chosen folder. Open only trusted paths: Windows handles name resolution and may authenticate automatically with your Windows identity. The app does not take passwords, change permissions or install a service.
- Saved paths are plain text in `%LOCALAPPDATA%\Rusty\LocalNetworkExplorer\favorites.json` (up to 64). Appearance and a session lock are stored in the same folder. Back/forward history and listings are in memory only. Drive-letter favorites follow the current Windows mapping. Windows Explorer and clipboard history may retain paths you send to them.
- Folder reads run off the UI thread. **Cancel** or change pages to abandon a request. After 15 seconds you can retry; the last successful listing and navigation history are preserved. Windows may take longer to finish canceled operations. Up to three requests, including retiring workers, can be outstanding.
- The list is a snapshot of up to 10,000 directory entries, not a recursive search. Unsupported or unreadable entries and truncation are reported. Sizes are logical file sizes in binary units; folders are not totaled. Times use the local clock. Listed reparse points are copy-only. Windows determines how it resolves explicitly entered paths, including redirected folders.
- Use conventional UNC or mapped-drive paths, up to 4,096 UTF-16 units. Local drives, relative paths, URLs, device paths, wildcards, alternate streams and `.`/`..` components are unsupported. Some providers and Windows Explorer impose shorter limits. If access fails, check the path, Windows connection and folder permissions before retrying.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

## WinUI 3 preview

The optional WinUI 3 interface uses a local Rust engine. It stores its own settings
and Worksets under `%LOCALAPPDATA%\Rusty\LocalNetworkExplorer.WinUI`. The release downloads
still use the original interface; some features and shortcuts differ.

From the repository root, with the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyLocalNetworkExplorer.csproj -c Release -r win-x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `RustyLocalNetworkExplorer.exe` in the build output. Keep `rusty-localnetworkexplorer-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

## Build

Use stable Rust with the appropriate MSVC target, Visual Studio C++ Build Tools (including target architecture support), the Windows SDK and PowerShell. From the repository root:

```powershell
cargo test --locked
.\release.ps1
```

Tests use synthetic paths, drive mappings, folder entries and worker completions; they do not access real shares. The release script checks formatting, tests and Clippy and produces a static-CRT ZIP in `dist`. Select a target with `.\release.ps1 -Architecture x64` or `.\release.ps1 -Architecture arm64`. Cross-compiled tests must be run on the target architecture.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 8 SDK or newer:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks the packaged executable against the ZIP before writing
the MSI to `dist`.
