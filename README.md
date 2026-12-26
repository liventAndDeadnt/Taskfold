<p align="center">
  <img src="assets/taskfold_logo.png" alt="Taskfold Logo" width="96" />
</p>

<h1 align="center">Taskfold</h1>

<p align="center">
  An ultra-lightweight, zero-delay native Windows 11 taskbar app folder launcher written in pure Rust (<code>Win32</code>, <code>Direct2D</code>, <code>DirectWrite</code>, <code>DWM</code>).
</p>

Group desktop and Microsoft Store apps into clean Windows 11 Acrylic folders pinned directly to your taskbar or desktop, without shipping a 160+ MB runtime.

## Why Taskfold?

| Metric | Typical .NET / WinUI 3 Bundled | Taskfold (Pure Rust) |
| :--- | :---: | :---: |
| Disk footprint | 160 to 170 MB | **~582 KB** (single `.exe` with embedded multi-res icon) |
| External runtimes | .NET + Windows App SDK | **None** (native Windows DLLs only) |
| Idle memory (`--daemon`) | 40 to 90 MB | **~3.5 MB** Working Set (~2.4 MB Private) |
| Idle CPU | Low background wakeups | **0.0%** (pure `GetMessageW` event loop) |
| Popup latency | Noticeable on cold start | **Instant** (< 15 ms via Named Pipe daemon) |

## Features

- **Native Windows 11 Fluent 2 UI**: Acrylic flyout popup, Mica manager window, native rounded corners (`DWMWCP_ROUND`), `Segoe UI Variable` optical font hierarchy, live Windows system accent color sync, Dark/Light mode switcher (sidebar + tray), Fluent tooltips, and Per-Monitor V2 DPI scaling.
- **Instant zero-delay launch**: Single binary running a lightweight System Tray daemon. Clicking a pinned taskbar folder fires a thin trigger over a Windows Named Pipe (< 5 ms) to reveal the popup immediately.
- **Direct Drag to Taskbar or Desktop**: Drag any folder from the sidebar, the header folder icon, or the **Pin to taskbar** button straight onto the Windows Taskbar or Desktop using native Windows Shell drag-and-drop (`SHDoDragDrop`). Pinned taskbar and desktop copies automatically sync their collage icon whenever you edit or reorder apps.
- **Simple app management**:
  - **Quick App Picker**: Lazily scans installed desktop and Microsoft Store / UWP apps (`shell:AppsFolder` and Start Menu) with instant search and blinking caret.
  - **Drag-to-reorder**: Drag app tiles inside a folder to rearrange their order (collage icon updates immediately).
  - **Drag and drop**: Drop `.exe`, `.lnk`, or `.url` shortcuts onto an open popup or into the Manager window.
  - **Browse file**: Pick portable executables or custom shortcuts via the native Windows file dialog.
- **Auto-generated collage icons**: Extracts crisp app icons (including UWP/MSIX apps) and generates multi-resolution 2×2 or 3×3 `.ico` folder collages with automatic Windows icon-cache busting.
- **Independent taskbar pinning**: Each folder `.lnk` receives a unique `AppUserModelID` (`Taskfold.Group.<id>`) so Windows Taskbar keeps every folder separate.
- **Keyboard-first popup**: Navigate with Arrow keys, press `Enter` to launch, `Esc` to dismiss, or start typing to filter apps inside the folder.
- **Portable ready**: Stores clean JSON config in `%LOCALAPPDATA%\Taskfold`, or next to the `.exe` in `./taskfold-data` if a `portable.flag` file is present.

## Quick Start

### Download

Grab the latest standalone `taskfold.exe` from [GitHub Releases](https://github.com/liventAndDeadnt/Taskfold/releases).

### Build from source

Requires Rust on Windows 10/11:

```powershell
cargo build --release
```

The standalone executable is generated at `target\release\taskfold.exe`.

To build and install directly to `%LOCALAPPDATA%\Taskfold\taskfold.exe` with a Start Menu shortcut:

```powershell
.\install.ps1
```

To uninstall Taskfold (pass `-PurgeData` to also delete saved folders and config):

```powershell
.\uninstall.ps1
```

### Usage

1. Run `taskfold.exe` to open the folder manager (this also starts the System Tray daemon).
2. Click **+ New** to create a folder and rename it inline.
3. Add apps by clicking any app in the search list, dragging and dropping shortcuts onto the window, or clicking **Browse...**.
4. **Drag** the folder from the sidebar, the header folder icon, or the **Pin to taskbar** button directly onto your Windows Taskbar or Desktop (or click **Pin to taskbar** to reveal the `.lnk` in Explorer).
5. Drag app tiles inside **Apps in folder** anytime to rearrange their order.
6. Click your pinned folder icon anytime for an instant popup, and optionally enable **Start with Windows** from the System Tray menu.

### CLI flags

- `taskfold.exe`: Opens the folder manager (or activates the running instance).
- `taskfold.exe --daemon`: Starts silently in the System Tray (used by Start with Windows).
- `taskfold.exe --open "<group_id>"`: Opens the specified folder popup immediately (used by pinned `.lnk` shortcuts).

## License

[MIT](LICENSE)
