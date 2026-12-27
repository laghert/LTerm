//! Zamienia surowe wyjście polecenia na tekst z kolorami (znaczniki Pango),
//! przepuszczając je przez osobny, niewidoczny emulator.

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

use super::TermDimensions;
use crate::themes::{RgbColor, Theme};

/// Tyle wierszy pokazuje blok; reszta zostaje ucięta od góry.
const MAX_LINES: usize = 1000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub markup: String,
    pub plain: String,
    pub cut: bool,
}

fn indexed(theme: &Theme, i: u8) -> RgbColor {
    match i {
        0..=15 => theme.palette[i as usize],
        16..=231 => {
            let v = i - 16;
            let c = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
            RgbColor::new(c(v / 36), c(v / 6 % 6), c(v % 6))
        }
        _ => {
            let g = 8 + (i - 232) * 10;
            RgbColor::new(g, g, g)
        }
    }
}

fn foreground(theme: &Theme, color: Color, bold: bool) -> Option<RgbColor> {
    match color {
        Color::Spec(c) => Some(RgbColor::new(c.r, c.g, c.b)),
        Color::Indexed(i) => Some(indexed(theme, if bold && i < 8 { i + 8 } else { i })),
        Color::Named(n) => {
            let i = n as usize;
            if i < 16 {
                Some(theme.palette[if bold && i < 8 { i + 8 } else { i }])
            } else if (NamedColor::DimBlack..=NamedColor::DimWhite).contains(&n) {
                Some(theme.palette[i - NamedColor::DimBlack as usize])
            } else {
                None
            }
        }
    }
}

fn escape(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '\'' => out.push_str("&apos;"),
        '"' => out.push_str("&quot;"),
        c if c.is_control() => {}
        c => out.push(c),
    }
}

pub fn render(output: &[u8], columns: usize, theme: &Theme) -> Rendered {
    let dims = TermDimensions { cols: columns.max(20), lines: 50 };
    let cfg = Config { scrolling_history: MAX_LINES, ..Config::default() };
    let mut term = Term::new(cfg, &dims, VoidListener);
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, output);

    let grid = term.grid();
    let history = grid.history_size() as i32;
    let mut lines: Vec<(String, String, bool)> = Vec::new();
    for l in -history..grid.screen_lines() as i32 {
        let row = &grid[Line(l)];
        let (mut markup, mut plain) = (String::new(), String::new());
        let mut open: Option<String> = None;
        let mut wrapped = false;
        // W zawiniętym wierszu spacje na końcu należą do tekstu.
        let soft = row[Column(grid.columns() - 1)].flags.contains(Flags::WRAPLINE);
        let last = if soft {
            grid.columns()
        } else {
            (0..grid.columns()).rev().find(|&c| !matches!(row[Column(c)].c, ' ' | '\0')).map_or(0, |c| c + 1)
        };
        for col in 0..grid.columns() {
            let cell = &row[Column(col)];
            wrapped |= cell.flags.contains(Flags::WRAPLINE);
            if col >= last || cell.flags.intersects(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let mut attrs = String::new();
            if let Some(fg) = foreground(theme, cell.fg, bold) {
                attrs.push_str(&format!(" foreground='{}'", fg.to_css_hex()));
            }
            if bold {
                attrs.push_str(" weight='bold'");
            }
            if cell.flags.contains(Flags::DIM) {
                attrs.push_str(" alpha='60%'");
            }
            if cell.flags.contains(Flags::ITALIC) {
                attrs.push_str(" style='italic'");
            }
            if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                attrs.push_str(" underline='single'");
            }
            if open.as_deref() != Some(attrs.as_str()) {
                if open.as_deref().is_some_and(|a| !a.is_empty()) {
                    markup.push_str("</span>");
                }
                if !attrs.is_empty() {
                    markup.push_str(&format!("<span{attrs}>"));
                }
                open = Some(attrs);
            }
            let c = if cell.c == '\0' || cell.c == '\t' { ' ' } else { cell.c };
            escape(&mut markup, c);
            plain.push(c);
        }
        if open.is_some_and(|a| !a.is_empty()) {
            markup.push_str("</span>");
        }
        lines.push((markup, plain, wrapped));
    }
    while lines.last().is_some_and(|l| l.1.is_empty()) {
        lines.pop();
    }

    let cut = history as usize >= MAX_LINES;
    let mut out = Rendered { cut, ..Rendered::default() };
    let n = lines.len();
    for (i, (markup, plain, wrapped)) in lines.into_iter().enumerate() {
        out.markup.push_str(&markup);
        out.plain.push_str(&plain);
        if i + 1 < n && !wrapped {
            out.markup.push('\n');
            out.plain.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_escapes_and_progress_lines() {
        let r = render(b"a <b> \x1b[31mred\x1b[0m\r\n10%\r100%\r\n", 80, &Theme::crystal_dark());
        assert_eq!(r.plain, "a <b> red\n100%");
        assert!(r.markup.starts_with("a &lt;b&gt; <span foreground="), "{}", r.markup);
    }

    #[test]
    fn space_at_the_wrap_point_survives() {
        let text = format!("{} 1 from", "x".repeat(19));
        assert_eq!(render(text.as_bytes(), 20, &Theme::crystal_dark()).plain, text);
    }

    #[test]
    fn soft_wrapped_line_stays_one_line() {
        let r = render("x".repeat(30).as_bytes(), 20, &Theme::crystal_dark());
        assert_eq!(r.plain, "x".repeat(30));
    }
}
