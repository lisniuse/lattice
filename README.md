# Desktop Grid Panel

Desktop Grid Panel is a native Windows launcher that brings the files, folders, and shortcuts from your desktop into a searchable grid. It is written in Rust and uses Win32 and the Windows Shell. The app interface is in Simplified Chinese.

## Build and run

Use Windows with the stable Rust MSVC toolchain and the Visual Studio C++ Build Tools.

```powershell
git clone https://github.com/lisniuse/desktop-grid-panel.git
cd desktop-grid-panel
cargo build --release --locked
.\target\release\DesktopGridPanel.exe
```

The executable runs directly and adds a system tray icon.

## Open the panel

| Action | Result |
| --- | --- |
| Press `Win + ]` | Open the panel at the center of the monitor under the pointer. |
| Double-click the tray icon | Open the panel at the center of the monitor containing the tray. |
| Hold the pointer at the top of a screen for one second | Slide the panel down from the top edge. It fades out when the pointer leaves. |
| Right-click the tray icon or empty panel space | Open the panel menu for settings, refresh, and opening your Desktop folder in File Explorer. |
| Right-click an item | Open its classic Windows Shell context menu. |

The screen-edge trigger pauses while a full-screen application is in the foreground. Double-click an item to open it. In Settings, you can choose single-click opening and control whether the panel hides after opening an item.

## Customize the grid

- Set the number of columns and rows independently, starting at 3 × 3. Use the scrollbars when the grid exceeds the available screen space, and use the footer controls or Page Up and Page Down to change pages.
- Filter by folders, shortcuts, or files. Sort by name, modified time, or type in ascending or descending order.
- Type part of a name to filter the current category as you type. Press `Ctrl + F` to focus the search box and `Esc` to clear it while editing. Turn off **Show search box** (显示搜索框) in Settings to hide it.
- Customize tile backgrounds, borders, type labels, rounded icons, and shortcut arrows. Rounded icons display item names on a single line.
- Use Settings to control the screen-edge trigger and whether the app starts in the tray when you sign in to Windows.

The panel tracks changes in both your personal and public Desktop folders and displays their top-level items. It follows Windows folder redirection, including Desktop folders moved to OneDrive. On Windows 11, the panel, settings, and tray menu use an Acrylic backdrop when transparency is available and a dark background otherwise.

## Settings and development

Preferences are stored in `~/.desktop-grid-panel/settings.json`. On first run, the app can import legacy preferences from `%LOCALAPPDATA%\DesktopGridPanel\settings.json`.

```powershell
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --release --locked
```

Report bugs and suggest changes through [GitHub Issues](https://github.com/lisniuse/desktop-grid-panel/issues). See [AGENTS.md](AGENTS.md) for repository guidance.

## License

Desktop Grid Panel is distributed under the [MIT License](LICENSE). The font selection and supersampled rendering draw on [Claude Code Panel](https://github.com/lisniuse/claudecode-panel). See [Third-Party Notices](THIRD_PARTY_NOTICES.txt) for attribution.
