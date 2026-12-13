# LTerm (`crystal-term`)

**LTerm** is a GPU-accelerated terminal emulator written in **Rust**, combining **GTK4 + Libadwaita** UI chrome with an OpenGL (`glow`) glyph-atlas renderer (`cosmic-text`) and `alacritty_terminal` VT/PTY emulation. Built as the native terminal for **CrystalDE** (also invokable as `crystal-term`).

---

## Features

- **GPU-Accelerated Rendering**: Custom instanced OpenGL renderer (`glow`) with `cosmic-text` glyph atlas, ligatures support, configurable gamma, optional background shader / image opacity, and optional CRT post-processing effect.
- **Native Libadwaita Workspace**: `AdwTabView` + `AdwTabBar` + `AdwTabOverview`, split panes (horizontal & vertical), command palette (`Ctrl+Shift+P`), inline search bar (`Ctrl+Shift+F`), and searchable Preferences & Shortcuts dialogs.
- **Built-in & Custom Themes**: Includes *Crystal Dark*, *Adwaita Dark*, *Adwaita Light*, *Catppuccin Mocha*, *Tokyo Night*, *Dracula*, and *Nord*, plus custom theme import/saving.
- **Profiles & Session Options**: Configurable shell/working directory profiles, dropdown terminal mode (`--dropdown`), scrollback log export (`Ctrl+Shift+S`), and `Ctrl+Click` link/path opening.

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+T` / `Ctrl+Shift+W` | New tab / Close tab |
| `Ctrl+Shift+N` | New window |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous tab (`Alt+1..9` jump to tab) |
| `Ctrl+Shift+D` / `Ctrl+Shift+E` | Split right (horizontal) / Split down (vertical) |
| `Ctrl+Shift+X` | Close active pane |
| `Ctrl+Shift+O` / `Alt+Arrows` | Cycle / Switch pane |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / Paste |
| `Ctrl+Shift+F` / `Ctrl+Shift+S` | Find in terminal / Save scrollback log |
| `Ctrl+Shift+P` / `Ctrl+,` / `Ctrl+?` | Command palette / Preferences / Shortcuts |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset |
| `F11` | Toggle fullscreen |

---

## Build & Install

Dependencies: Rust toolchain (edition 2024), `gtk4` (`>= 4.16`), `libadwaita` (`>= 1.6`), OpenGL/EGL, fontconfig/freetype.

```bash
cargo build --release
install -Dm755 target/release/lterm ~/.local/bin/lterm
install -Dm755 target/release/crystal-term ~/.local/bin/crystal-term
```

---

## Documentation

- [Architecture & Modules (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md)
