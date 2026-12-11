# Repository guidance

- Use PowerShell 7 (`pwsh`) for terminal work. The project builds for Windows with the Rust MSVC toolchain and Visual Studio C++ Build Tools.
- The app is a native Rust and Win32 desktop launcher. Preserve the existing tray, hotkey, and screen-edge entry points when changing how the panel opens.
- Desktop enumeration, icon extraction, and opening items live in `src/catalog.rs`. Keep shell work that can block off the panel's UI thread.
- Keep UI strings in Simplified Chinese and reuse the shared font, rendering, and DPI scaling in `src/font.rs`, `src/paint.rs`, and `src/layout.rs`. Keep the README in English.
- Store preferences under `~/.desktop-grid-panel/`. Give new fields defaults so settings from older versions still load.
- Verify changes on Windows with `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --release --locked`, and `cargo build --release --locked`.
- Keep generated builds in `target/` or `dist/` and out of version control.
- Use Conventional Commits, for example `feat: add desktop search` or `fix: restore grid layout after resizing`.
