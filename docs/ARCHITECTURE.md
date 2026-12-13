# LTerm — Architecture

**LTerm** (`lterm` / `crystal-term`) separates terminal emulation, GPU glyph rendering, configuration/theming, and GTK4/Libadwaita window management cleanly under `src/`.

---

## Module Overview

| File | Responsibility |
|---|---|
| `src/lib.rs` | CLI argument parsing (`--working-dir`, `--command`/`-e`, `--title`, `--dropdown`, theme override) and `adw::Application` entry (`run()`) |
| `src/bin/lterm.rs` | `lterm` binary entrypoint |
| `src/bin/crystal-term.rs` | `crystal-term` binary entrypoint (CrystalDE alias) |
| `src/terminal/mod.rs` | `alacritty_terminal` PTY event loop (`EventProxy`: wakeup, title, bell, clipboard store, child exit) |
| `src/renderer/mod.rs` | Instanced `glow` OpenGL quad renderer (`QuadInstance` for solid rects, tinted glyphs, color glyphs, background shader/texture, CRT effect) |
| `src/renderer/atlas.rs` | `cosmic-text` font shaping and GPU glyph texture atlas (`CellMetrics`, `GlyphAtlas`) |
| `src/config.rs` | TOML `Config` & `Profile` persistence (cursor style/blink, fonts, ligatures, padding, opacity, shaders, color scheme preference) |
| `src/themes.rs` | Built-in palettes (`Crystal Dark`, `Adwaita Dark/Light`, `Catppuccin Mocha`, `Tokyo Night`, `Dracula`, `Nord`) and custom theme import/save |
| `src/ui/window.rs` | `LTermWindow` (`adw::ApplicationWindow`, `TabView`/`TabBar`/`TabOverview`, split pane state, search bar) |
| `src/ui/terminal_view.rs` | `GtkGLArea` terminal widget, keyboard/mouse/scroll/selection/link-click handling |
| `src/ui/palette.rs` | Command palette dialog (`Ctrl+Shift+P`) |
| `src/ui/preferences.rs` | Libadwaita preferences dialog |
| `src/ui/shortcuts.rs` | Searchable keyboard shortcuts dialog (`Ctrl+?`) |
