//! Arkusz stylów okna, wyliczany z motywu. Zasady CrystalDE: ruch robią sprężyny,
//! CSS przechodzi tylko kolorem.

use crate::config::Config;

pub fn css(cfg: &Config) -> String {
    let t = cfg.active_theme();
    let bg = t.background;
    let fg = t.foreground.to_css_hex();
    let accent = t.accent.to_css_hex();
    let red = t.palette[1].to_css_hex();
    let yellow = t.palette[3].to_css_hex();
    let green = t.palette[2].to_css_hex();
    let side = if t.is_dark { "shade(@lt_bg, 1.22)" } else { "shade(@lt_bg, 0.95)" };
    let font = cfg.font_family.replace(['"', ';', '{', '}'], "");
    let size = cfg.font_size;
    let opacity = cfg.background_opacity.clamp(0.3, 1.0);
    format!(
        r#"
@define-color lt_bg {bg};
@define-color lt_fg {fg};
@define-color lt_accent {accent};

window.lterm {{ background: rgba({r},{g},{b},{opacity}); color: @lt_fg; border-radius: 14px; }}
window.lterm.maximized, window.lterm.fullscreen {{ border-radius: 0; }}
.lterm * {{ outline-color: alpha(@lt_accent, 0.6); }}
.lt-titlebar-none {{ min-height: 0; padding: 0; margin: 0; }}
.lt-mono {{ font-family: "{font}", monospace; font-size: {size}pt; }}
.lt-dim {{ color: alpha(@lt_fg, 0.55); font-size: 12px; }}
.lt-accent {{ color: @lt_accent; }}

.lt-sidebar {{ background: {side}; border-right: 1px solid alpha(@lt_fg, 0.08); padding: 10px; min-width: 250px; }}
.lt-heading {{ color: alpha(@lt_fg, 0.45); font-size: 11px; font-weight: bold; letter-spacing: 1px; margin: 10px 6px 4px; }}
.lt-tab {{ padding: 8px 10px; border-radius: 10px; border: 1px solid transparent; background: none; box-shadow: none; font-weight: normal; color: @lt_fg;
          transition: background-color 120ms ease-out, border-color 120ms ease-out; }}
.lt-tab:hover {{ background: alpha(@lt_fg, 0.07); }}
.lt-tab.lt-agent {{ background: alpha(@lt_fg, 0.04); border-color: alpha(@lt_fg, 0.08); }}
.lt-tab.lt-selected {{ background: alpha(@lt_accent, 0.13); border-color: alpha(@lt_accent, 0.55); }}
.lt-dot {{ font-size: 11px; }}
.lt-dot.lt-working {{ color: @lt_accent; }}
.lt-dot.lt-waiting {{ color: {yellow}; }}
.lt-dot.lt-error {{ color: {red}; }}
.lt-dot.lt-done {{ color: {green}; }}

.lt-askcard {{ border: 1px solid alpha({yellow}, 0.55); background: alpha({yellow}, 0.08); border-radius: 10px; padding: 9px 10px; margin-bottom: 4px; }}
.lt-asktext {{ font-family: "{font}", monospace; font-size: 11px; }}
.lt-header {{ min-height: 30px; padding: 6px 12px; border-bottom: 1px solid alpha(@lt_fg, 0.08); }}
.lt-icon {{ min-width: 26px; min-height: 26px; padding: 0 3px; border: none; background: none; box-shadow: none; color: alpha(@lt_fg, 0.6); border-radius: 8px; }}
.lt-icon:hover {{ background: alpha(@lt_fg, 0.1); color: @lt_fg; }}
.lt-button {{ padding: 3px 12px; border-radius: 8px; border: 1px solid alpha(@lt_fg, 0.14); background: alpha(@lt_fg, 0.05); box-shadow: none; color: @lt_fg; font-size: 12px; font-weight: normal; }}
.lt-button:hover {{ background: alpha(@lt_fg, 0.12); }}
.lt-button.lt-primary {{ background: @lt_accent; color: @lt_bg; font-weight: bold; }}
.lt-ask {{ color: #c4b5fd; border-color: alpha(#c4b5fd, 0.4); }}

.lt-blocks {{ background: @lt_bg; }}
.lt-block {{ padding: 12px 20px 14px; border-top: 1px solid alpha(@lt_fg, 0.09); }}
.lt-block.lt-failed {{ background: alpha({red}, 0.07); box-shadow: inset 3px 0 0 {red}; }}
.lt-cmd {{ font-weight: bold; margin-bottom: 2px; }}
.lt-pins {{ border-bottom: 2px solid alpha(@lt_accent, 0.5); }}
.lt-ssh {{ padding: 3px 12px; font-size: 12px; }}
.lt-block link {{ color: @lt_accent; }}
.lt-input {{ background: {side}; border-top: 1px solid alpha(@lt_fg, 0.12); padding: 10px 20px 14px; min-height: 58px; }}
.lt-chip {{ border: 1px solid alpha(@lt_fg, 0.14); border-radius: 7px; padding: 2px 9px; font-size: 12px; }}
entry.lt-entry, entry.lt-entry:focus-within {{ background: none; border: none; box-shadow: none; outline: none; padding: 0; min-height: 24px; color: @lt_fg; caret-color: @lt_accent; }}
.lt-ghost {{ color: alpha(@lt_fg, 0.35); }}
.lt-ghost > span, .lt-entry placeholder {{ color: alpha(@lt_fg, 0.35); }}

.lt-scrim {{ background: rgba(0,0,0,0.45); }}
.lt-sheet {{ background: {side}; border: 1px solid alpha(@lt_fg, 0.14); border-radius: 16px; padding: 12px; box-shadow: 0 18px 50px rgba(0,0,0,0.5); }}
.lt-sheet list {{ background: none; }}
.lt-sheet row {{ padding: 7px 10px; border-radius: 8px; }}
.lt-sheet row:selected {{ background: alpha(@lt_accent, 0.18); color: @lt_fg; }}

.lterm paned > separator {{ background: alpha(@lt_fg, 0.14); min-width: 1px; min-height: 1px; }}
.lterm switch:checked {{ background: @lt_accent; }}
.lterm scale highlight {{ background: @lt_accent; }}
.lterm selection {{ background: alpha(@lt_accent, 0.35); color: @lt_fg; }}
.lterm scrollbar trough {{ background: none; border: none; }}
.lterm scrollbar slider {{ min-width: 5px; border-radius: 99px; background: alpha(@lt_fg, 0.22); }}

windowcontrols {{ border-spacing: 8px; }}
windowcontrols > button {{ min-width: 14px; min-height: 14px; margin: 0; padding: 0; background: none; box-shadow: none; }}
windowcontrols > button > image {{ min-width: 12px; min-height: 12px; padding: 0; border-radius: 99px; color: transparent; -gtk-icon-size: 8px; }}
windowcontrols > button.close > image {{ background: #ff5f57; }}
windowcontrols > button.minimize > image {{ background: #febc2e; }}
windowcontrols > button.maximize > image {{ background: #28c840; }}
windowcontrols:hover > button > image {{ color: rgba(0,0,0,0.65); }}
windowcontrols > button:active > image {{ filter: brightness(0.8); }}
windowcontrols > button:backdrop > image {{ background: alpha(@lt_fg, 0.2); }}
"#,
        bg = bg.to_css_hex(),
        r = bg.r,
        g = bg.g,
        b = bg.b,
    )
}
