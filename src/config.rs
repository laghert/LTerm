use std::fs;
use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use crate::themes::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    Block,
    Underline,
    Beam,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSchemePreference {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub shell: String,
    pub working_dir: String,
    pub theme_id: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme_id: String,
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub bold_is_bright: bool,
    pub enable_ligatures: bool,
    pub text_gamma: f32,
    pub crt_effect: bool,
    pub bg_shader: bool,
    pub bg_image_path: String,
    pub bg_image_opacity: f32,
    pub background_opacity: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    pub cursor_blink_ms: u64,
    pub scrollback_lines: usize,
    pub scroll_multiplier: f64,
    pub smooth_scroll: bool,
    pub copy_on_select: bool,
    pub visual_bell: bool,
    pub notify_command_done: bool,
    pub confirm_close_running: bool,
    pub restore_session: bool,
    pub tint_window_with_theme: bool,
    pub compact_headerbar: bool,
    pub show_tab_bar_single: bool,
    pub color_scheme: ColorSchemePreference,
    pub custom_shell: String,
    pub profiles: Vec<Profile>,
    pub window_width: i32,
    pub window_height: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme_id: "crystal-dark".to_string(),
            font_family: "JetBrains Mono".to_string(),
            font_size: 12.5,
            line_height: 1.15,
            letter_spacing: 0.0,
            bold_is_bright: true,
            enable_ligatures: true,
            text_gamma: 1.0,
            crt_effect: false,
            bg_shader: false,
            bg_image_path: String::new(),
            bg_image_opacity: 0.25,
            background_opacity: 0.94,
            padding_x: 10.0,
            padding_y: 8.0,
            cursor_style: CursorStyle::Block,
            cursor_blink: true,
            cursor_blink_ms: 530,
            scrollback_lines: 10_000,
            scroll_multiplier: 3.0,
            smooth_scroll: true,
            copy_on_select: false,
            visual_bell: true,
            notify_command_done: true,
            confirm_close_running: true,
            restore_session: false,
            tint_window_with_theme: true,
            compact_headerbar: false,
            show_tab_bar_single: false,
            color_scheme: ColorSchemePreference::Dark,
            custom_shell: String::new(),
            profiles: vec![
                Profile {
                    name: "Default".to_string(),
                    shell: String::new(),
                    working_dir: String::new(),
                    theme_id: String::new(),
                    command: String::new(),
                },
                Profile {
                    name: "Root Shell".to_string(),
                    shell: "sudo".to_string(),
                    working_dir: String::new(),
                    theme_id: "gruvbox-dark".to_string(),
                    command: "-s".to_string(),
                },
            ],
            window_width: 1024,
            window_height: 680,
        }
    }
}

impl Config {
    pub fn config_path() -> PathBuf {
        let mut dir = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        dir.push("lterm");
        dir.push("config.toml");
        dir
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            match toml::from_str::<Config>(&raw) {
                Ok(mut cfg) => {
                    cfg.clamp();
                    return cfg;
                }
                Err(e) => {
                    log::warn!("Failed to parse config at {:?}: {e}", path);
                }
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string_pretty(self)?;
        fs::write(path, serialized)?;
        Ok(())
    }

    pub fn clamp(&mut self) {
        self.font_size = self.font_size.clamp(6.0, 48.0);
        self.line_height = self.line_height.clamp(0.8, 2.2);
        self.letter_spacing = self.letter_spacing.clamp(-4.0, 12.0);
        self.text_gamma = self.text_gamma.clamp(0.5, 2.2);
        self.bg_image_opacity = self.bg_image_opacity.clamp(0.05, 1.0);
        self.background_opacity = self.background_opacity.clamp(0.2, 1.0);
        self.padding_x = self.padding_x.clamp(0.0, 48.0);
        self.padding_y = self.padding_y.clamp(0.0, 48.0);
        self.scrollback_lines = self.scrollback_lines.clamp(500, 200_000);
        self.scroll_multiplier = self.scroll_multiplier.clamp(0.5, 12.0);
        self.cursor_blink_ms = self.cursor_blink_ms.clamp(150, 2000);
    }

    pub fn session_path() -> PathBuf {
        let mut dir = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        dir.push("lterm");
        dir.push("session.toml");
        dir
    }

    pub fn save_session(cwds: &[PathBuf]) {
        let path = Self::session_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        #[derive(Serialize)]
        struct SessionFile<'a> {
            tabs: Vec<String>,
            #[serde(skip)]
            _marker: std::marker::PhantomData<&'a ()>,
        }
        let tabs: Vec<String> = cwds
            .iter()
            .filter_map(|p| p.to_str().map(|s| s.to_string()))
            .collect();
        let data = SessionFile {
            tabs,
            _marker: std::marker::PhantomData,
        };
        if let Ok(s) = toml::to_string_pretty(&data) {
            let _ = fs::write(path, s);
        }
    }

    pub fn load_session() -> Vec<PathBuf> {
        #[derive(Deserialize)]
        struct SessionFile {
            tabs: Vec<String>,
        }
        let path = Self::session_path();
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(data) = toml::from_str::<SessionFile>(&raw) {
                return data
                    .tabs
                    .into_iter()
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
                    .collect();
            }
        }
        Vec::new()
    }

    pub fn active_theme(&self) -> Theme {
        Theme::find_by_id(&self.theme_id)
    }

    pub fn resolved_shell(&self) -> String {
        if !self.custom_shell.trim().is_empty() {
            return self.custom_shell.trim().to_string();
        }
        if std::path::Path::new("/usr/bin/zsh").exists() {
            return "/usr/bin/zsh".to_string();
        }
        if std::path::Path::new("/bin/zsh").exists() {
            return "/bin/zsh".to_string();
        }
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string())
    }
}
