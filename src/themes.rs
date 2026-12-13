use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }

    pub fn to_f32_rgba(self, alpha: f32) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            alpha,
        ]
    }

    pub fn to_css_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub is_dark: bool,
    pub background: RgbColor,
    pub foreground: RgbColor,
    pub cursor: RgbColor,
    pub cursor_text: RgbColor,
    pub selection_bg: RgbColor,
    pub selection_fg: Option<RgbColor>,
    pub accent: RgbColor,
    pub palette: [RgbColor; 16],
}

impl Theme {
    pub fn builtin_themes() -> Vec<Theme> {
        vec![
            Self::crystal_dark(),
            Self::adwaita_dark(),
            Self::adwaita_light(),
            Self::catppuccin_mocha(),
            Self::tokyo_night(),
            Self::dracula(),
            Self::nord(),
            Self::gruvbox_dark(),
            Self::solarized_dark(),
            Self::monokai_pro(),
        ]
    }

    pub fn all_themes() -> Vec<Theme> {
        let mut themes = Self::builtin_themes();
        if let Some(mut dir) = dirs::config_dir() {
            dir.push("lterm");
            dir.push("themes");
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("toml") {
                        if let Ok(raw) = std::fs::read_to_string(&path) {
                            if let Ok(custom) = toml::from_str::<Theme>(&raw) {
                                if let Some(pos) = themes.iter().position(|t| t.id == custom.id) {
                                    themes[pos] = custom;
                                } else {
                                    themes.push(custom);
                                }
                            }
                        }
                    }
                }
            }
        }
        themes
    }

    pub fn themes_dir() -> std::path::PathBuf {
        let mut dir = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        dir.push("lterm");
        dir.push("themes");
        dir
    }

    pub fn find_by_id(id: &str) -> Theme {
        Self::all_themes()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap_or_else(Self::crystal_dark)
    }

    pub fn save_custom(&self) -> anyhow::Result<std::path::PathBuf> {
        let dir = Self::themes_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.toml", self.id));
        let serialized = toml::to_string_pretty(self)?;
        std::fs::write(&path, serialized)?;
        Ok(path)
    }

    pub fn import_from_text(name: &str, raw: &str) -> anyhow::Result<Theme> {
        let mut theme = Self::crystal_dark();
        let clean_name = if name.trim().is_empty() {
            "Imported Theme"
        } else {
            name.trim()
        };
        theme.name = clean_name.to_string();
        theme.id = clean_name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        if theme.id.is_empty() {
            theme.id = "imported-theme".to_string();
        }

        let parse_hex = |s: &str| -> Option<RgbColor> {
            let h = s.trim().trim_matches('"').trim_matches('\'');
            let h = h.strip_prefix('#').or_else(|| h.strip_prefix("0x"))?;
            if h.len() != 6 {
                return None;
            }
            u32::from_str_radix(h, 16).ok().map(RgbColor::from_hex)
        };

        let mut matched = 0usize;

        // Try Kitty .conf style: `key #rrggbb`
        for line in raw.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            // Wait: `#rrggbb` has `#`, so only strip comments at start of line
            let _ = line;
        }
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                if let Some(col) = parse_hex(v) {
                    matched += 1;
                    match k {
                        "background" => theme.background = col,
                        "foreground" => theme.foreground = col,
                        "cursor" => theme.cursor = col,
                        "cursor_text_color" => theme.cursor_text = col,
                        "selection_background" => theme.selection_bg = col,
                        "selection_foreground" => theme.selection_fg = Some(col),
                        _ if k.starts_with("color") => {
                            if let Ok(idx) = k[5..].parse::<usize>() {
                                if idx < 16 {
                                    theme.palette[idx] = col;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        // Also support Alacritty TOML (`key = "#rrggbb"`)
        if let Ok(val) = toml::from_str::<toml::Value>(raw) {
            if let Some(colors) = val.get("colors") {
                if let Some(prim) = colors.get("primary") {
                    if let Some(c) = prim.get("background").and_then(|v| v.as_str()).and_then(parse_hex) {
                        theme.background = c;
                        matched += 1;
                    }
                    if let Some(c) = prim.get("foreground").and_then(|v| v.as_str()).and_then(parse_hex) {
                        theme.foreground = c;
                        matched += 1;
                    }
                }
                let names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
                if let Some(norm) = colors.get("normal") {
                    for (i, n) in names.iter().enumerate() {
                        if let Some(c) = norm.get(n).and_then(|v| v.as_str()).and_then(parse_hex) {
                            theme.palette[i] = c;
                            matched += 1;
                        }
                    }
                }
                if let Some(br) = colors.get("bright") {
                    for (i, n) in names.iter().enumerate() {
                        if let Some(c) = br.get(n).and_then(|v| v.as_str()).and_then(parse_hex) {
                            theme.palette[i + 8] = c;
                            matched += 1;
                        }
                    }
                }
            }
        }

        if matched == 0 {
            anyhow::bail!("No valid Kitty or Alacritty color definitions found");
        }

        let lum = (theme.background.r as f32 * 0.299
            + theme.background.g as f32 * 0.587
            + theme.background.b as f32 * 0.114)
            / 255.0;
        theme.is_dark = lum < 0.5;
        theme.accent = theme.palette[4];

        Ok(theme)
    }

    pub fn crystal_dark() -> Self {
        Self {
            id: "crystal-dark".into(),
            name: "Crystal Dark".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x0d0f17),
            foreground: RgbColor::from_hex(0xe4e8f5),
            cursor: RgbColor::from_hex(0x7dd3fc),
            cursor_text: RgbColor::from_hex(0x0d0f17),
            selection_bg: RgbColor::from_hex(0x283452),
            selection_fg: None,
            accent: RgbColor::from_hex(0x7dd3fc),
            palette: [
                RgbColor::from_hex(0x161926), // black
                RgbColor::from_hex(0xf87171), // red
                RgbColor::from_hex(0x4ade80), // green
                RgbColor::from_hex(0xfacc15), // yellow
                RgbColor::from_hex(0x60a5fa), // blue
                RgbColor::from_hex(0xc084fc), // magenta
                RgbColor::from_hex(0x38bdf8), // cyan
                RgbColor::from_hex(0xcbd5e1), // white
                RgbColor::from_hex(0x475569), // bright black
                RgbColor::from_hex(0xfca5a5), // bright red
                RgbColor::from_hex(0x86efac), // bright green
                RgbColor::from_hex(0xfde047), // bright yellow
                RgbColor::from_hex(0x93c5fd), // bright blue
                RgbColor::from_hex(0xd8b4fe), // bright magenta
                RgbColor::from_hex(0x7dd3fc), // bright cyan
                RgbColor::from_hex(0xf8fafc), // bright white
            ],
        }
    }

    pub fn adwaita_dark() -> Self {
        Self {
            id: "adwaita-dark".into(),
            name: "Adwaita Dark".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x1e1e1e),
            foreground: RgbColor::from_hex(0xffffff),
            cursor: RgbColor::from_hex(0xffffff),
            cursor_text: RgbColor::from_hex(0x1e1e1e),
            selection_bg: RgbColor::from_hex(0x3584e4),
            selection_fg: Some(RgbColor::from_hex(0xffffff)),
            accent: RgbColor::from_hex(0x3584e4),
            palette: [
                RgbColor::from_hex(0x241f31),
                RgbColor::from_hex(0xc01c28),
                RgbColor::from_hex(0x2ec27e),
                RgbColor::from_hex(0xf5c211),
                RgbColor::from_hex(0x1e78e4),
                RgbColor::from_hex(0x9841bb),
                RgbColor::from_hex(0x0ab9dc),
                RgbColor::from_hex(0xc0bfbc),
                RgbColor::from_hex(0x5e5c64),
                RgbColor::from_hex(0xed333b),
                RgbColor::from_hex(0x57e389),
                RgbColor::from_hex(0xf8e45c),
                RgbColor::from_hex(0x51a1ff),
                RgbColor::from_hex(0xc061cb),
                RgbColor::from_hex(0x4fd2fd),
                RgbColor::from_hex(0xf6f5f4),
            ],
        }
    }

    pub fn adwaita_light() -> Self {
        Self {
            id: "adwaita-light".into(),
            name: "Adwaita Light".into(),
            is_dark: false,
            background: RgbColor::from_hex(0xfafafa),
            foreground: RgbColor::from_hex(0x2e3436),
            cursor: RgbColor::from_hex(0x2e3436),
            cursor_text: RgbColor::from_hex(0xfafafa),
            selection_bg: RgbColor::from_hex(0x3584e4),
            selection_fg: Some(RgbColor::from_hex(0xffffff)),
            accent: RgbColor::from_hex(0x1c71d8),
            palette: [
                RgbColor::from_hex(0x241f31),
                RgbColor::from_hex(0xc01c28),
                RgbColor::from_hex(0x26a269),
                RgbColor::from_hex(0xa2734c),
                RgbColor::from_hex(0x12488b),
                RgbColor::from_hex(0xa347ba),
                RgbColor::from_hex(0x2aa1b3),
                RgbColor::from_hex(0xd0cfcc),
                RgbColor::from_hex(0x5e5c64),
                RgbColor::from_hex(0xf66151),
                RgbColor::from_hex(0x33d17a),
                RgbColor::from_hex(0xe9ad0c),
                RgbColor::from_hex(0x2a7bde),
                RgbColor::from_hex(0xc061cb),
                RgbColor::from_hex(0x33c7de),
                RgbColor::from_hex(0xffffff),
            ],
        }
    }

    pub fn catppuccin_mocha() -> Self {
        Self {
            id: "catppuccin-mocha".into(),
            name: "Catppuccin Mocha".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x1e1e2e),
            foreground: RgbColor::from_hex(0xcdd6f4),
            cursor: RgbColor::from_hex(0xf5e0dc),
            cursor_text: RgbColor::from_hex(0x1e1e2e),
            selection_bg: RgbColor::from_hex(0x45475a),
            selection_fg: None,
            accent: RgbColor::from_hex(0xcba6f7),
            palette: [
                RgbColor::from_hex(0x45475a),
                RgbColor::from_hex(0xf38ba8),
                RgbColor::from_hex(0xa6e3a1),
                RgbColor::from_hex(0xf9e2af),
                RgbColor::from_hex(0x89b4fa),
                RgbColor::from_hex(0xf5c2e7),
                RgbColor::from_hex(0x94e2d5),
                RgbColor::from_hex(0xbac2de),
                RgbColor::from_hex(0x585b70),
                RgbColor::from_hex(0xf38ba8),
                RgbColor::from_hex(0xa6e3a1),
                RgbColor::from_hex(0xf9e2af),
                RgbColor::from_hex(0x89b4fa),
                RgbColor::from_hex(0xf5c2e7),
                RgbColor::from_hex(0x94e2d5),
                RgbColor::from_hex(0xa6adc8),
            ],
        }
    }

    pub fn tokyo_night() -> Self {
        Self {
            id: "tokyo-night".into(),
            name: "Tokyo Night".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x1a1b26),
            foreground: RgbColor::from_hex(0xc0caf5),
            cursor: RgbColor::from_hex(0xc0caf5),
            cursor_text: RgbColor::from_hex(0x1a1b26),
            selection_bg: RgbColor::from_hex(0x33467c),
            selection_fg: None,
            accent: RgbColor::from_hex(0x7aa2f7),
            palette: [
                RgbColor::from_hex(0x15161e),
                RgbColor::from_hex(0xf7768e),
                RgbColor::from_hex(0x9ece6a),
                RgbColor::from_hex(0xe0af68),
                RgbColor::from_hex(0x7aa2f7),
                RgbColor::from_hex(0xbb9af7),
                RgbColor::from_hex(0x7dcfff),
                RgbColor::from_hex(0xa9b1d6),
                RgbColor::from_hex(0x414868),
                RgbColor::from_hex(0xf7768e),
                RgbColor::from_hex(0x9ece6a),
                RgbColor::from_hex(0xe0af68),
                RgbColor::from_hex(0x7aa2f7),
                RgbColor::from_hex(0xbb9af7),
                RgbColor::from_hex(0x7dcfff),
                RgbColor::from_hex(0xc0caf5),
            ],
        }
    }

    pub fn dracula() -> Self {
        Self {
            id: "dracula".into(),
            name: "Dracula".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x282a36),
            foreground: RgbColor::from_hex(0xf8f8f2),
            cursor: RgbColor::from_hex(0xf8f8f2),
            cursor_text: RgbColor::from_hex(0x282a36),
            selection_bg: RgbColor::from_hex(0x44475a),
            selection_fg: None,
            accent: RgbColor::from_hex(0xbd93f9),
            palette: [
                RgbColor::from_hex(0x21222c),
                RgbColor::from_hex(0xff5555),
                RgbColor::from_hex(0x50fa7b),
                RgbColor::from_hex(0xf1fa8c),
                RgbColor::from_hex(0xbd93f9),
                RgbColor::from_hex(0xff79c6),
                RgbColor::from_hex(0x8be9fd),
                RgbColor::from_hex(0xf8f8f2),
                RgbColor::from_hex(0x6272a4),
                RgbColor::from_hex(0xff6e6e),
                RgbColor::from_hex(0x69ff94),
                RgbColor::from_hex(0xffffa5),
                RgbColor::from_hex(0xd6acff),
                RgbColor::from_hex(0xff92df),
                RgbColor::from_hex(0xa4ffff),
                RgbColor::from_hex(0xffffff),
            ],
        }
    }

    pub fn nord() -> Self {
        Self {
            id: "nord".into(),
            name: "Nord".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x2e3440),
            foreground: RgbColor::from_hex(0xd8dee9),
            cursor: RgbColor::from_hex(0xd8dee9),
            cursor_text: RgbColor::from_hex(0x2e3440),
            selection_bg: RgbColor::from_hex(0x434c5e),
            selection_fg: None,
            accent: RgbColor::from_hex(0x88c0d0),
            palette: [
                RgbColor::from_hex(0x3b4252),
                RgbColor::from_hex(0xbf616a),
                RgbColor::from_hex(0xa3be8c),
                RgbColor::from_hex(0xebcb8b),
                RgbColor::from_hex(0x81a1c1),
                RgbColor::from_hex(0xb48ead),
                RgbColor::from_hex(0x88c0d0),
                RgbColor::from_hex(0xe5e9f0),
                RgbColor::from_hex(0x4c566a),
                RgbColor::from_hex(0xbf616a),
                RgbColor::from_hex(0xa3be8c),
                RgbColor::from_hex(0xebcb8b),
                RgbColor::from_hex(0x81a1c1),
                RgbColor::from_hex(0xb48ead),
                RgbColor::from_hex(0x8fbcbb),
                RgbColor::from_hex(0xeceff4),
            ],
        }
    }

    pub fn gruvbox_dark() -> Self {
        Self {
            id: "gruvbox-dark".into(),
            name: "Gruvbox Dark".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x282828),
            foreground: RgbColor::from_hex(0xebdbb2),
            cursor: RgbColor::from_hex(0xebdbb2),
            cursor_text: RgbColor::from_hex(0x282828),
            selection_bg: RgbColor::from_hex(0x504945),
            selection_fg: None,
            accent: RgbColor::from_hex(0xfe8019),
            palette: [
                RgbColor::from_hex(0x282828),
                RgbColor::from_hex(0xcc241d),
                RgbColor::from_hex(0x98971a),
                RgbColor::from_hex(0xd79921),
                RgbColor::from_hex(0x458588),
                RgbColor::from_hex(0xb16286),
                RgbColor::from_hex(0x689d6a),
                RgbColor::from_hex(0xa89984),
                RgbColor::from_hex(0x928374),
                RgbColor::from_hex(0xfb4934),
                RgbColor::from_hex(0xb8bb26),
                RgbColor::from_hex(0xfabd2f),
                RgbColor::from_hex(0x83a598),
                RgbColor::from_hex(0xd3869b),
                RgbColor::from_hex(0x8ec07c),
                RgbColor::from_hex(0xebdbb2),
            ],
        }
    }

    pub fn solarized_dark() -> Self {
        Self {
            id: "solarized-dark".into(),
            name: "Solarized Dark".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x002b36),
            foreground: RgbColor::from_hex(0x839496),
            cursor: RgbColor::from_hex(0x93a1a1),
            cursor_text: RgbColor::from_hex(0x002b36),
            selection_bg: RgbColor::from_hex(0x073642),
            selection_fg: None,
            accent: RgbColor::from_hex(0x268bd2),
            palette: [
                RgbColor::from_hex(0x073642),
                RgbColor::from_hex(0xdc322f),
                RgbColor::from_hex(0x859900),
                RgbColor::from_hex(0xb58900),
                RgbColor::from_hex(0x268bd2),
                RgbColor::from_hex(0xd33682),
                RgbColor::from_hex(0x2aa198),
                RgbColor::from_hex(0xeee8d5),
                RgbColor::from_hex(0x002b36),
                RgbColor::from_hex(0xcb4b16),
                RgbColor::from_hex(0x586e75),
                RgbColor::from_hex(0x657b83),
                RgbColor::from_hex(0x839496),
                RgbColor::from_hex(0x6c71c4),
                RgbColor::from_hex(0x93a1a1),
                RgbColor::from_hex(0xfdf6e3),
            ],
        }
    }

    pub fn monokai_pro() -> Self {
        Self {
            id: "monokai-pro".into(),
            name: "Monokai Pro".into(),
            is_dark: true,
            background: RgbColor::from_hex(0x2d2a2e),
            foreground: RgbColor::from_hex(0xfcfcfa),
            cursor: RgbColor::from_hex(0xfcfcfa),
            cursor_text: RgbColor::from_hex(0x2d2a2e),
            selection_bg: RgbColor::from_hex(0x5b595c),
            selection_fg: None,
            accent: RgbColor::from_hex(0xffd866),
            palette: [
                RgbColor::from_hex(0x403e41),
                RgbColor::from_hex(0xff6188),
                RgbColor::from_hex(0xa9dc76),
                RgbColor::from_hex(0xffd866),
                RgbColor::from_hex(0xfc9867),
                RgbColor::from_hex(0xab9df2),
                RgbColor::from_hex(0x78dce8),
                RgbColor::from_hex(0xfcfcfa),
                RgbColor::from_hex(0x727072),
                RgbColor::from_hex(0xff6188),
                RgbColor::from_hex(0xa9dc76),
                RgbColor::from_hex(0xffd866),
                RgbColor::from_hex(0xfc9867),
                RgbColor::from_hex(0xab9df2),
                RgbColor::from_hex(0x78dce8),
                RgbColor::from_hex(0xfcfcfa),
            ],
        }
    }
}
