use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::config::Config;
use crate::renderer::GpuRenderer;
use crate::terminal::osc::ShellEvent;
use crate::terminal::{TerminalEvent, TerminalSession};
use crate::themes::Theme;

#[derive(Default)]
struct SearchState {
    last_query: String,
    matches: Vec<(i32, usize, usize)>,
    current_idx: usize,
}

/// Pytanie o zgodę: treść, powód i co zrobić po „tak”.
pub type PasteGuard = Box<dyn Fn(String, &'static str, Box<dyn Fn()>)>;

#[derive(Clone)]
pub struct TerminalView {
    /// Numer okienka, unikalny w całym procesie.
    pub id: u32,
    pub container: gtk4::Box,
    pub gl_area: gtk4::GLArea,
    pub session: Rc<TerminalSession>,
    renderer: Rc<RefCell<Option<GpuRenderer>>>,
    config: Rc<RefCell<Config>>,
    active_theme: Rc<RefCell<Theme>>,
    local_theme_id: Rc<RefCell<Option<String>>>,
    cursor_phase: Rc<Cell<bool>>,
    bell_flash: Rc<Cell<f32>>,
    bell_timer_active: Rc<Cell<bool>>,
    alive: Rc<Cell<bool>>,
    timer_ids: Rc<RefCell<Vec<glib::SourceId>>>,
    scroll_pixel_offset: Rc<Cell<f32>>,
    hovered_link: Rc<RefCell<Option<(i32, usize, usize, String)>>>,
    search_state: Rc<RefCell<SearchState>>,
    ctrl_held: Rc<Cell<bool>>,
    mouse_btn_down: Rc<Cell<Option<u8>>>,
    last_pointer_cell: Rc<Cell<(usize, usize)>>,
    last_size: Rc<Cell<(i32, i32)>>,
    is_focused: Rc<Cell<bool>>,
    on_title_changed: Rc<RefCell<Option<Box<dyn Fn(&str)>>>>,
    on_exit: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_bell: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_command_done: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_risky_paste: Rc<RefCell<Option<PasteGuard>>>,
    on_focused: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_shell: Rc<RefCell<Option<Box<dyn Fn(ShellEvent)>>>>,
    /// Kiedy terminal ostatnio coś wypisał (status agenta).
    pub last_output: Rc<Cell<std::time::Instant>>,
    /// Dzwonek od ostatniego wejścia do karty.
    pub attention: Rc<Cell<bool>>,
}

impl TerminalView {
    pub fn new(
        config: Rc<RefCell<Config>>,
        working_dir: Option<PathBuf>,
        command: Option<Vec<String>>,
    ) -> anyhow::Result<Self> {
        Self::new_with_theme(config, working_dir, command, None)
    }

    pub fn new_with_theme(
        config: Rc<RefCell<Config>>,
        working_dir: Option<PathBuf>,
        command: Option<Vec<String>>,
        local_theme_id: Option<String>,
    ) -> anyhow::Result<Self> {
        let cfg = config.borrow().clone();
        let initial_theme = if let Some(ref tid) = local_theme_id {
            Theme::find_by_id(tid)
        } else {
            cfg.active_theme()
        };
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let shell = cfg.resolved_shell();
        let session = Rc::new(TerminalSession::spawn(
            80,
            24,
            9,
            18,
            cfg.scrollback_lines,
            &shell,
            working_dir,
            command.as_deref(),
            crate::ask::env(id, cfg.claude_buttons),
        )?);

        let gl_area = gtk4::GLArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .can_focus(true)
            .auto_render(false)
            .build();

        let scroll_adj = gtk4::Adjustment::new(0.0, 0.0, 24.0, 1.0, 12.0, 24.0);
        let scrollbar = gtk4::Scrollbar::builder()
            .orientation(gtk4::Orientation::Vertical)
            .adjustment(&scroll_adj)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Fill)
            .margin_top(4)
            .margin_bottom(4)
            .margin_end(2)
            .visible(false)
            .css_classes(["lterm-scrollbar"])
            .build();

        let overlay = gtk4::Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_vexpand(true);
        overlay.set_child(Some(&gl_area));
        overlay.add_overlay(&scrollbar);

        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        container.set_hexpand(true);
        container.set_vexpand(true);
        container.append(&overlay);

        let scroll_guard = Rc::new(Cell::new(false));
        let last_sb_state: Rc<Cell<(usize, usize, usize, bool)>> = Rc::new(Cell::new((0, 0, 0, false)));

        {
            let guard = scroll_guard.clone();
            let sess = session.clone();
            let area = gl_area.clone();
            let off = Rc::new(Cell::new(0.0f32));
            let _ = &off;
            scroll_adj.connect_value_changed(move |adj| {
                if guard.get() {
                    return;
                }
                let (hist, cur_off) = {
                    let term = sess.term.lock();
                    let g = term.grid();
                    (g.history_size() as i32, g.display_offset() as i32)
                };
                if hist <= 0 {
                    return;
                }
                let target_off = (hist as f64 - adj.value()).round().clamp(0.0, hist as f64) as i32;
                let delta = target_off - cur_off;
                if delta != 0 {
                    sess.scroll_display(delta);
                    area.queue_render();
                }
            });
        }

        let view = Self {
            id,
            container,
            gl_area,
            session,
            renderer: Rc::new(RefCell::new(None)),
            config,
            active_theme: Rc::new(RefCell::new(initial_theme)),
            local_theme_id: Rc::new(RefCell::new(local_theme_id)),
            cursor_phase: Rc::new(Cell::new(true)),
            bell_flash: Rc::new(Cell::new(0.0)),
            bell_timer_active: Rc::new(Cell::new(false)),
            alive: Rc::new(Cell::new(true)),
            timer_ids: Rc::new(RefCell::new(Vec::new())),
            scroll_pixel_offset: Rc::new(Cell::new(0.0)),
            hovered_link: Rc::new(RefCell::new(None)),
            search_state: Rc::new(RefCell::new(SearchState::default())),
            ctrl_held: Rc::new(Cell::new(false)),
            mouse_btn_down: Rc::new(Cell::new(None)),
            last_pointer_cell: Rc::new(Cell::new((1, 1))),
            last_size: Rc::new(Cell::new((0, 0))),
            is_focused: Rc::new(Cell::new(true)),
            on_title_changed: Rc::new(RefCell::new(None)),
            on_exit: Rc::new(RefCell::new(None)),
            on_bell: Rc::new(RefCell::new(None)),
            on_command_done: Rc::new(RefCell::new(None)),
            on_risky_paste: Rc::new(RefCell::new(None)),
            on_focused: Rc::new(RefCell::new(None)),
            on_shell: Rc::new(RefCell::new(None)),
            last_output: Rc::new(Cell::new(std::time::Instant::now())),
            attention: Rc::new(Cell::new(false)),
        };

        view.setup_gl(scroll_adj, scrollbar, scroll_guard, last_sb_state);
        view.setup_events();
        view.setup_input();
        view.setup_drag_drop();
        view.setup_timers();
        view.setup_context_menu();

        Ok(view)
    }

    pub fn set_on_command_done<F: Fn() + 'static>(&self, cb: F) {
        *self.on_command_done.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_on_risky_paste(&self, cb: impl Fn(String, &'static str, Box<dyn Fn()>) + 'static) {
        *self.on_risky_paste.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_on_shell<F: Fn(ShellEvent) + 'static>(&self, cb: F) {
        *self.on_shell.borrow_mut() = Some(Box::new(cb));
    }

    pub fn theme(&self) -> Theme {
        self.active_theme.borrow().clone()
    }

    pub fn set_on_focused<F: Fn() + 'static>(&self, cb: F) {
        *self.on_focused.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_on_title_changed<F: Fn(&str) + 'static>(&self, cb: F) {
        *self.on_title_changed.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_on_exit<F: Fn() + 'static>(&self, cb: F) {
        *self.on_exit.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_on_bell<F: Fn() + 'static>(&self, cb: F) {
        *self.on_bell.borrow_mut() = Some(Box::new(cb));
    }

    pub fn apply_config(&self) {
        let cfg = self.config.borrow().clone();
        let theme = if let Some(ref tid) = *self.local_theme_id.borrow() {
            Theme::find_by_id(tid)
        } else {
            cfg.active_theme()
        };
        *self.active_theme.borrow_mut() = theme;
        self.session.update_scrollback(cfg.scrollback_lines);
        if let Some(renderer) = self.renderer.borrow_mut().as_mut() {
            self.gl_area.make_current();
            let scale = self.gl_area.scale_factor() as f32;
            renderer.update_font(&cfg, scale);
            self.sync_pty_size(renderer);
        }
        self.gl_area.queue_render();
    }

    pub fn copy_selection(&self) {
        if let Some(text) = self.session.selection_to_string() {
            if !text.is_empty() {
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&text);
                }
            }
        }
    }

    pub fn paste_clipboard(&self) {
        let session = self.session.clone();
        let guard = self.on_risky_paste.clone();
        if let Some(display) = gdk::Display::default() {
            display.clipboard().read_text_async(
                None::<&gtk4::gio::Cancellable>,
                move |res| {
                    let Ok(Some(text)) = res else { return };
                    let text = text.to_string();
                    let bracketed = session.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
                    // bez nawiasowania każdy wiersz uruchamia się od razu
                    let reason = if !bracketed && text.trim_end_matches('\n').contains('\n')
                        || !bracketed && text.ends_with('\n')
                    {
                        Some("wklejane wiersze uruchomią się od razu")
                    } else if !session.has_foreground_process() {
                        crate::extras::dangerous(&text)
                    } else {
                        None
                    };
                    let send = {
                        let (session, text) = (session.clone(), text.clone());
                        move || {
                            if session.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
                                let mut bytes = Vec::with_capacity(text.len() + 12);
                                bytes.extend_from_slice(b"\x1b[200~");
                                bytes.extend_from_slice(text.replace("\x1b[201~", "").as_bytes());
                                bytes.extend_from_slice(b"\x1b[201~");
                                session.write_bytes(&bytes);
                            } else {
                                session.write_bytes(text.as_bytes());
                            }
                        }
                    };
                    match (reason, guard.borrow().as_ref()) {
                        (Some(reason), Some(ask)) => ask(text, reason, Box::new(send)),
                        _ => send(),
                    }
                },
            );
        }
    }

    pub fn select_all(&self) {
        self.session.select_all();
        self.gl_area.queue_render();
    }

    pub fn jump_prompt(&self, up: bool) {
        let delta = {
            let term = self.session.term.lock();
            let grid = term.grid();
            let hist = grid.history_size() as i32;
            let cur_offset = grid.display_offset() as i32;
            let cur_top = -cur_offset;
            let cols = grid.columns().min(24);
            let is_prompt = |line: i32| -> bool {
                let mut s = String::with_capacity(cols);
                for c in 0..cols {
                    let ch = grid[alacritty_terminal::index::Line(line)][alacritty_terminal::index::Column(c)].c;
                    s.push(if ch == '\0' { ' ' } else { ch });
                }
                let t = s.trim_start();
                t.starts_with('❯')
                    || t.starts_with('➜')
                    || t.starts_with("$ ")
                    || t.starts_with("# ")
                    || t.starts_with("% ")
                    || t.contains("❯ ")
            };
            if up {
                let mut found = None;
                for l in ((-hist)..cur_top).rev() {
                    if is_prompt(l) {
                        found = Some(cur_top - l);
                        break;
                    }
                }
                found.unwrap_or(0)
            } else {
                let mut found = None;
                for l in (cur_top + 1)..=0 {
                    if is_prompt(l) {
                        found = Some(cur_top - l);
                        break;
                    }
                }
                found.unwrap_or(-cur_offset)
            }
        };
        if delta != 0 {
            self.scroll_pixel_offset.set(0.0);
            self.session.scroll_display(delta);
            self.gl_area.queue_render();
        }
    }

    pub fn focus(&self) {
        self.gl_area.grab_focus();
    }

    pub fn clear_search(&self) {
        let mut st = self.search_state.borrow_mut();
        st.last_query.clear();
        st.matches.clear();
        st.current_idx = 0;
        drop(st);
        self.session.clear_selection();
        self.gl_area.queue_render();
    }

    /// Searches scrollback + screen for `query`.
    /// Returns `Some((current_1based, total))` when at least one match exists.
    pub fn search_and_highlight(&self, query: &str, forward: bool, step: bool) -> Option<(usize, usize)> {
        if query.is_empty() {
            self.clear_search();
            return None;
        }
        let mut term = self.session.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let screen = grid.screen_lines() as i32;
        let cols = grid.columns();

        let mut st = self.search_state.borrow_mut();
        let query_changed = st.last_query != query;
        if query_changed || st.matches.is_empty() {
            st.last_query = query.to_string();
            st.matches.clear();
            let query_lower = query.to_lowercase();
            let query_char_len = query.chars().count().max(1);

            for line_idx in -history..screen {
                let line = Line(line_idx);
                let mut row_str = String::with_capacity(cols);
                for col in 0..cols {
                    let c = grid[line][Column(col)].c;
                    row_str.push(if c == '\0' { ' ' } else { c });
                }
                let row_lower = row_str.to_lowercase();
                let mut search_from = 0usize;
                while let Some(rel_pos) = row_lower[search_from..].find(&query_lower) {
                    let byte_pos = search_from + rel_pos;
                    let start_col = row_lower[..byte_pos].chars().count();
                    let end_col = (start_col + query_char_len - 1).min(cols.saturating_sub(1));
                    st.matches.push((line_idx, start_col, end_col));
                    search_from = byte_pos + query_lower.len().max(1);
                }
            }
            if st.matches.is_empty() {
                drop(st);
                term.selection = None;
                drop(term);
                self.gl_area.queue_render();
                return None;
            }
            st.current_idx = if forward { 0 } else { st.matches.len() - 1 };
        } else if step {
            let total = st.matches.len();
            if forward {
                st.current_idx = (st.current_idx + 1) % total;
            } else {
                st.current_idx = (st.current_idx + total - 1) % total;
            }
        }

        let total = st.matches.len();
        let idx = st.current_idx.min(total - 1);
        let (line_idx, start_col, end_col) = st.matches[idx];
        drop(st);

        let line = Line(line_idx);
        let start = Point::new(line, Column(start_col));
        let end = Point::new(line, Column(end_col));
        let mut sel = alacritty_terminal::selection::Selection::new(
            SelectionType::Simple,
            start,
            Side::Left,
        );
        sel.update(end, Side::Right);
        let target_offset = (-line_idx).max(0).min(history) as usize;
        let current_offset = grid.display_offset();
        term.selection = Some(sel);
        let delta = target_offset as i32 - current_offset as i32;
        if delta != 0 {
            term.scroll_display(alacritty_terminal::grid::Scroll::Delta(delta));
        }
        drop(term);
        self.gl_area.queue_render();
        Some((idx + 1, total))
    }

    fn sync_pty_size(&self, renderer: &GpuRenderer) {
        let (w, h) = self.last_size.get();
        if w <= 0 || h <= 0 {
            return;
        }
        let scale = self.gl_area.scale_factor() as f32;
        let cfg = self.config.borrow();
        let pad_x = (cfg.padding_x * scale).round() * 2.0;
        let pad_y = (cfg.padding_y * scale).round() * 2.0;
        let m = renderer.cell_metrics();
        let cols = ((w as f32 - pad_x) / m.width).floor().max(2.0) as usize;
        let lines = ((h as f32 - pad_y) / m.height).floor().max(1.0) as usize;
        self.session
            .resize(cols, lines, m.width.round() as u16, m.height.round() as u16);
    }

    fn setup_gl(
        &self,
        scroll_adj: gtk4::Adjustment,
        scrollbar: gtk4::Scrollbar,
        scroll_guard: Rc<Cell<bool>>,
        last_sb_state: Rc<Cell<(usize, usize, usize, bool)>>,
    ) {
        let renderer_ref = self.renderer.clone();
        let config_ref = self.config.clone();
        self.gl_area.connect_realize(move |area| {
            area.make_current();
            if area.error().is_some() {
                return;
            }
            let use_es = area
                .context()
                .map(|ctx| ctx.uses_es())
                .unwrap_or(false);
            let scale = area.scale_factor() as f32;
            let cfg = config_ref.borrow();
            match GpuRenderer::new(&cfg, scale, use_es) {
                Ok(r) => {
                    *renderer_ref.borrow_mut() = Some(r);
                }
                Err(e) => {
                    log::error!("Failed to initialize GpuRenderer: {e}");
                }
            }
        });

        let renderer_ref = self.renderer.clone();
        self.gl_area.connect_unrealize(move |area| {
            area.make_current();
            if let Some(r) = renderer_ref.borrow_mut().take() {
                r.destroy();
            }
        });

        let renderer_ref = self.renderer.clone();
        let config_ref = self.config.clone();
        let last_size_ref = self.last_size.clone();
        let session_ref = self.session.clone();
        self.gl_area.connect_resize(move |area, w, h| {
            last_size_ref.set((w, h));
            if let Some(r) = renderer_ref.borrow_mut().as_mut() {
                let scale = area.scale_factor() as f32;
                let cfg = config_ref.borrow();
                r.update_font(&cfg, scale);
                let pad_x = (cfg.padding_x * scale).round() * 2.0;
                let pad_y = (cfg.padding_y * scale).round() * 2.0;
                let m = r.cell_metrics();
                let cols = ((w as f32 - pad_x) / m.width).floor().max(2.0) as usize;
                let lines = ((h as f32 - pad_y) / m.height).floor().max(1.0) as usize;
                session_ref.resize(cols, lines, m.width.round() as u16, m.height.round() as u16);
            }
        });

        let renderer_ref = self.renderer.clone();
        let config_ref = self.config.clone();
        let active_theme_ref = self.active_theme.clone();
        let session_ref = self.session.clone();
        let cursor_phase_ref = self.cursor_phase.clone();
        let bell_flash_ref = self.bell_flash.clone();
        let scroll_off_ref = self.scroll_pixel_offset.clone();
        let hovered_link_ref = self.hovered_link.clone();
        let is_focused_ref = self.is_focused.clone();
        let last_font_key: Rc<RefCell<(String, u32, u32, u32, u32, String)>> =
            Rc::new(RefCell::new((String::new(), 0, 0, 0, 0, String::new())));
        self.gl_area.connect_render(move |area, _ctx| {
            let scale = area.scale_factor() as f32;
            let vw = area.width() * area.scale_factor();
            let vh = area.height() * area.scale_factor();
            let cfg = config_ref.borrow();
            let theme = active_theme_ref.borrow();
            let link = hovered_link_ref
                .borrow()
                .as_ref()
                .map(|(l, sc, ec, _)| (*l, *sc, *ec));
            if let Some(r) = renderer_ref.borrow_mut().as_mut() {
                let font_key = (
                    cfg.font_family.clone(),
                    cfg.font_size.to_bits(),
                    cfg.line_height.to_bits(),
                    cfg.letter_spacing.to_bits(),
                    scale.to_bits(),
                    cfg.bg_image_path.clone(),
                );
                if *last_font_key.borrow() != font_key {
                    r.update_font(&cfg, scale);
                    *last_font_key.borrow_mut() = font_key;
                }
                let (hist, screen, disp_off, alt_screen) = {
                    let term = session_ref.term.lock();
                    let g = term.grid();
                    (
                        g.history_size(),
                        g.screen_lines(),
                        g.display_offset(),
                        term.mode().contains(TermMode::ALT_SCREEN),
                    )
                };
                if last_sb_state.get() != (hist, screen, disp_off, alt_screen) {
                    last_sb_state.set((hist, screen, disp_off, alt_screen));
                    let show = hist > 0 && !alt_screen;
                    if scrollbar.is_visible() != show {
                        scrollbar.set_visible(show);
                    }
                    if show {
                        scroll_guard.set(true);
                        let total = (hist + screen) as f64;
                        let page = screen as f64;
                        let val = (hist.saturating_sub(disp_off)) as f64;
                        scroll_adj.configure(val, 0.0, total, 1.0, (page * 0.85).max(1.0), page);
                        scroll_guard.set(false);
                    }
                }
                let term = session_ref.term.lock();
                r.render(
                    &term,
                    &cfg,
                    &theme,
                    vw,
                    vh,
                    scale,
                    cursor_phase_ref.get(),
                    is_focused_ref.get(),
                    bell_flash_ref.get(),
                    scroll_off_ref.get(),
                    link,
                );
            }
            glib::Propagation::Stop
        });
    }

    fn start_bell_timer(&self) {
        if self.bell_timer_active.get() || !self.alive.get() {
            return;
        }
        self.bell_timer_active.set(true);
        let bell_flash = self.bell_flash.clone();
        let bell_active = self.bell_timer_active.clone();
        let alive = self.alive.clone();
        let gl_area = self.gl_area.clone();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            if !alive.get() {
                bell_active.set(false);
                return glib::ControlFlow::Break;
            }
            let cur = bell_flash.get();
            if cur > 0.005 {
                bell_flash.set((cur - 0.08).max(0.0));
                gl_area.queue_render();
                glib::ControlFlow::Continue
            } else {
                bell_flash.set(0.0);
                bell_active.set(false);
                gl_area.queue_render();
                glib::ControlFlow::Break
            }
        });
    }

    fn setup_events(&self) {
        let Some(mut rx) = self.session.take_receiver() else {
            return;
        };
        let gl_area = self.gl_area.clone();
        let on_title = self.on_title_changed.clone();
        let on_exit = self.on_exit.clone();
        let on_bell = self.on_bell.clone();
        let bell_flash = self.bell_flash.clone();
        let config_ref = self.config.clone();
        let alive_ref = self.alive.clone();
        let view_for_bell = self.clone();
        let on_shell = self.on_shell.clone();
        let last_output = self.last_output.clone();
        let attention = self.attention.clone();

        glib::MainContext::default().spawn_local(async move {
            use futures_util::StreamExt;
            while let Some(first) = rx.next().await {
                if !alive_ref.get() {
                    return;
                }
                let mut batch = vec![first];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                let mut need_render = false;
                for ev in batch {
                    match ev {
                        TerminalEvent::Shell(ev) => {
                            if let Some(cb) = on_shell.borrow().as_ref() {
                                cb(ev);
                            }
                        }
                        TerminalEvent::Wakeup => {
                            last_output.set(std::time::Instant::now());
                            need_render = true;
                        }
                        TerminalEvent::Title(title) => {
                            if let Some(cb) = on_title.borrow().as_ref() {
                                cb(&title);
                            }
                        }
                        TerminalEvent::ResetTitle => {
                            if let Some(cb) = on_title.borrow().as_ref() {
                                cb("LTerm");
                            }
                        }
                        TerminalEvent::Bell => {
                            attention.set(true);
                            if config_ref.borrow().visual_bell {
                                bell_flash.set(1.0);
                                view_for_bell.start_bell_timer();
                                need_render = true;
                            }
                            if let Some(cb) = on_bell.borrow().as_ref() {
                                cb();
                            }
                        }
                        TerminalEvent::ClipboardStore(text) => {
                            if let Some(display) = gdk::Display::default() {
                                display.clipboard().set_text(&text);
                            }
                        }
                        TerminalEvent::Exit => {
                            if let Some(cb) = on_exit.borrow().as_ref() {
                                cb();
                            }
                            return;
                        }
                    }
                }
                if need_render {
                    gl_area.queue_render();
                }
            }
        });
    }

    fn setup_input(&self) {
        // Focus tracking
        let focus_ctrl = gtk4::EventControllerFocus::new();
        let is_focused = self.is_focused.clone();
        let gl_area = self.gl_area.clone();
        let on_focused = self.on_focused.clone();
        focus_ctrl.connect_enter(move |_| {
            is_focused.set(true);
            if let Some(cb) = on_focused.borrow().as_ref() {
                cb();
            }
            gl_area.queue_render();
        });
        let is_focused = self.is_focused.clone();
        let gl_area = self.gl_area.clone();
        focus_ctrl.connect_leave(move |_| {
            is_focused.set(false);
            gl_area.queue_render();
        });
        self.gl_area.add_controller(focus_ctrl);

        // Keyboard controller
        let key_ctrl = gtk4::EventControllerKey::new();
        let session = self.session.clone();
        let cursor_phase = self.cursor_phase.clone();
        let gl_area = self.gl_area.clone();
        let ctrl_held = self.ctrl_held.clone();
        let hovered_link = self.hovered_link.clone();
        let view_clone = self.clone();

        {
            let ctrl_held_rel = ctrl_held.clone();
            let hovered_rel = hovered_link.clone();
            let area_rel = gl_area.clone();
            key_ctrl.connect_key_released(move |_, keyval, _, _| {
                if matches!(keyval, gdk::Key::Control_L | gdk::Key::Control_R) {
                    ctrl_held_rel.set(false);
                    if hovered_rel.borrow_mut().take().is_some() {
                        area_rel.set_cursor_from_name(Some("text"));
                        area_rel.queue_render();
                    }
                }
            });
        }

        key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
            if matches!(keyval, gdk::Key::Control_L | gdk::Key::Control_R) {
                ctrl_held.set(true);
            }
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            let alt = state.contains(gdk::ModifierType::ALT_MASK);

            // Copy / Paste / Select All
            if ctrl && shift {
                match keyval {
                    gdk::Key::C | gdk::Key::c => {
                        view_clone.copy_selection();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::V | gdk::Key::v => {
                        view_clone.paste_clipboard();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::A | gdk::Key::a => {
                        view_clone.select_all();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Up => {
                        view_clone.jump_prompt(true);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Down => {
                        view_clone.jump_prompt(false);
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }

            // Shift+PageUp / PageDown scrollback
            if shift && !ctrl && !alt {
                if keyval == gdk::Key::Page_Up {
                    session.scroll_display(12);
                    gl_area.queue_render();
                    return glib::Propagation::Stop;
                }
                if keyval == gdk::Key::Page_Down {
                    session.scroll_display(-12);
                    gl_area.queue_render();
                    return glib::Propagation::Stop;
                }
            }

            let app_cursor = {
                let term = session.term.lock();
                term.mode().contains(TermMode::APP_CURSOR)
            };

            if let Some(bytes) = encode_key(keyval, state, app_cursor) {
                cursor_phase.set(true);
                session.write_bytes(&bytes);
                gl_area.queue_render();
                return glib::Propagation::Stop;
            }

            glib::Propagation::Proceed
        });
        self.gl_area.add_controller(key_ctrl);

        // Mouse click, SGR 1006 reporting & selection
        let click = gtk4::GestureClick::builder().button(0).build();
        let session = self.session.clone();
        let renderer = self.renderer.clone();
        let config = self.config.clone();
        let gl_area = self.gl_area.clone();
        let ctrl_held_click = self.ctrl_held.clone();
        let hovered_click = self.hovered_link.clone();
        let mouse_btn_click = self.mouse_btn_down.clone();
        let view_for_press = self.clone();

        click.connect_pressed(move |gesture, n_press, x, y| {
            gl_area.grab_focus();
            let button = gesture.current_button();
            let shift = gesture
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);

            let mouse_mode = {
                let term = session.term.lock();
                term.mode().intersects(TermMode::MOUSE_MODE)
            };
            if mouse_mode && !shift {
                if let Some((col, row)) = pixel_to_cell_1based(&gl_area, &renderer, &config, &session, x, y) {
                    let btn: Option<u8> = match button {
                        gdk::BUTTON_PRIMARY => Some(0),
                        gdk::BUTTON_MIDDLE => Some(1),
                        gdk::BUTTON_SECONDARY => Some(2),
                        _ => None,
                    };
                    if let Some(b) = btn {
                        mouse_btn_click.set(Some(b));
                        let seq = format!("\x1b[<{b};{col};{row}M");
                        session.write_bytes(seq.as_bytes());
                        return;
                    }
                }
            }

            if button == gdk::BUTTON_MIDDLE {
                view_for_press.paste_clipboard();
                return;
            }
            if button != gdk::BUTTON_PRIMARY {
                return;
            }
            if ctrl_held_click.get() {
                if let Some((_, _, _, target)) = hovered_click.borrow().clone() {
                    open_link(&target, session.current_working_dir().as_deref(), &config.borrow().editor_command);
                    return;
                }
            }
            if let Some(point) = pixel_to_point(&gl_area, &renderer, &config, &session, x, y) {
                let sel_ty = match n_press {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ => SelectionType::Simple,
                };
                session.start_selection(point, sel_ty, Side::Left);
                gl_area.queue_render();
            }
        });

        let session_rel = self.session.clone();
        let renderer_rel = self.renderer.clone();
        let config_rel = self.config.clone();
        let gl_area_rel = self.gl_area.clone();
        let mouse_btn_rel = self.mouse_btn_down.clone();
        let view_rel = self.clone();
        click.connect_released(move |gesture, _n_press, x, y| {
            if let Some(b) = mouse_btn_rel.take() {
                let mouse_mode = {
                    let term = session_rel.term.lock();
                    term.mode().intersects(TermMode::MOUSE_MODE)
                };
                if mouse_mode {
                    if let Some((col, row)) = pixel_to_cell_1based(&gl_area_rel, &renderer_rel, &config_rel, &session_rel, x, y) {
                        let seq = format!("\x1b[<{b};{col};{row}m");
                        session_rel.write_bytes(seq.as_bytes());
                    }
                }
                return;
            }
            if gesture.current_button() == gdk::BUTTON_PRIMARY && config_rel.borrow().copy_on_select {
                view_rel.copy_selection();
            }
        });
        self.gl_area.add_controller(click);

        // Drag selection (with auto-scroll when dragging past top/bottom edge)
        let drag = gtk4::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).build();
        let drag_pos: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
        let drag_scroll_active = Rc::new(Cell::new(false));
        {
            let session = self.session.clone();
            let renderer = self.renderer.clone();
            let config = self.config.clone();
            let gl_area = self.gl_area.clone();
            let drag_pos_u = drag_pos.clone();
            let drag_active_u = drag_scroll_active.clone();
            let scroll_off_u = self.scroll_pixel_offset.clone();
            drag.connect_drag_update(move |gesture, offset_x, offset_y| {
                if let Some((start_x, start_y)) = gesture.start_point() {
                    let cx = start_x + offset_x;
                    let cy = start_y + offset_y;
                    drag_pos_u.set(Some((cx, cy)));

                    let h = gl_area.height() as f64;
                    if (cy < 8.0 || cy > h - 8.0) && !drag_active_u.get() {
                        drag_active_u.set(true);
                        let session_t = session.clone();
                        let renderer_t = renderer.clone();
                        let config_t = config.clone();
                        let gl_area_t = gl_area.clone();
                        let drag_pos_t = drag_pos_u.clone();
                        let drag_active_t = drag_active_u.clone();
                        let scroll_off_t = scroll_off_u.clone();
                        glib::timeout_add_local(Duration::from_millis(28), move || {
                            let Some((px, py)) = drag_pos_t.get() else {
                                drag_active_t.set(false);
                                return glib::ControlFlow::Break;
                            };
                            let vh = gl_area_t.height() as f64;
                            let delta_lines = if py < 8.0 {
                                let dist = (8.0 - py).min(120.0);
                                (1 + (dist / 28.0) as i32).min(5)
                            } else if py > vh - 8.0 {
                                let dist = (py - (vh - 8.0)).min(120.0);
                                -(1 + (dist / 28.0) as i32).min(5)
                            } else {
                                drag_active_t.set(false);
                                return glib::ControlFlow::Break;
                            };

                            scroll_off_t.set(0.0);
                            session_t.scroll_display(delta_lines);
                            let clamped_y = py.clamp(2.0, (vh - 2.0).max(2.0));
                            if let Some(pt) = pixel_to_point(
                                &gl_area_t,
                                &renderer_t,
                                &config_t,
                                &session_t,
                                px,
                                clamped_y,
                            ) {
                                session_t.update_selection(pt, Side::Right);
                            }
                            gl_area_t.queue_render();
                            glib::ControlFlow::Continue
                        });
                    }

                    if let Some(point) = pixel_to_point(
                        &gl_area,
                        &renderer,
                        &config,
                        &session,
                        cx,
                        cy,
                    ) {
                        session.update_selection(point, Side::Right);
                        gl_area.queue_render();
                    }
                }
            });
        }
        {
            let drag_pos_e = drag_pos.clone();
            drag.connect_drag_end(move |_, _, _| {
                drag_pos_e.set(None);
            });
        }
        self.gl_area.add_controller(drag);

        // Motion for Ctrl+Hover link detection & SGR mouse motion reporting
        let motion = gtk4::EventControllerMotion::new();
        {
            let session = self.session.clone();
            let renderer = self.renderer.clone();
            let config = self.config.clone();
            let gl_area = self.gl_area.clone();
            let ctrl_held = self.ctrl_held.clone();
            let hovered_link = self.hovered_link.clone();
            let mouse_btn_mot = self.mouse_btn_down.clone();
            let last_cell_mot = self.last_pointer_cell.clone();
            motion.connect_motion(move |_, x, y| {
                if let Some((col, row)) = pixel_to_cell_1based(&gl_area, &renderer, &config, &session, x, y) {
                    let prev = last_cell_mot.get();
                    last_cell_mot.set((col, row));
                    if prev != (col, row) {
                        let mode = {
                            let term = session.term.lock();
                            *term.mode()
                        };
                        if let Some(b) = mouse_btn_mot.get() {
                            if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                                let seq = format!("\x1b[<{};{};{}M", b + 32, col, row);
                                session.write_bytes(seq.as_bytes());
                            }
                        } else if mode.contains(TermMode::MOUSE_MOTION) {
                            let seq = format!("\x1b[<35;{col};{row}M");
                            session.write_bytes(seq.as_bytes());
                        }
                    }
                }
                if !ctrl_held.get() {
                    if hovered_link.borrow_mut().take().is_some() {
                        gl_area.set_cursor_from_name(Some("text"));
                        gl_area.queue_render();
                    }
                    return;
                }
                let found = pixel_to_point(&gl_area, &renderer, &config, &session, x, y)
                    .and_then(|pt| detect_link_at(&session, pt));
                let changed = *hovered_link.borrow() != found;
                if changed {
                    if found.is_some() {
                        gl_area.set_cursor_from_name(Some("pointer"));
                    } else {
                        gl_area.set_cursor_from_name(Some("text"));
                    }
                    *hovered_link.borrow_mut() = found;
                    gl_area.queue_render();
                }
            });
        }
        self.gl_area.add_controller(motion);

        // Scroll wheel & touchpad (kinetic + GdkFrameClock smooth scrolling + ALT_SCREEN accumulator)
        #[derive(Default)]
        struct ScrollPhysics {
            target_px: f32,
            velocity_px: f32,
            alt_acc: f64,
            tick_active: bool,
            last_frame_us: i64,
        }

        let scroll = gtk4::EventControllerScroll::new(
            gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::KINETIC,
        );
        let phys = Rc::new(RefCell::new(ScrollPhysics::default()));

        let apply_scroll_px = |px: f32,
                               cell_h: f32,
                               session: &Rc<TerminalSession>,
                               scroll_off: &Rc<Cell<f32>>|
         -> bool {
            let mut acc = scroll_off.get() + px;
            let whole_lines = (acc / cell_h).trunc() as i32;
            acc -= whole_lines as f32 * cell_h;
            if whole_lines != 0 {
                session.scroll_display(whole_lines);
            }
            let (at_bottom, at_top) = {
                let term = session.term.lock();
                let g = term.grid();
                (g.display_offset() == 0, g.display_offset() >= g.history_size())
            };
            if (at_bottom && acc < 0.0) || (at_top && acc > 0.0) {
                scroll_off.set(0.0);
                return false;
            }
            scroll_off.set(acc);
            true
        };

        let kick_scroll_tick = {
            let phys = phys.clone();
            let session = self.session.clone();
            let renderer_scroll = self.renderer.clone();
            let gl_area = self.gl_area.clone();
            let scroll_off = self.scroll_pixel_offset.clone();
            move || {
                let mut st = phys.borrow_mut();
                if st.tick_active {
                    return;
                }
                st.tick_active = true;
                st.last_frame_us = 0;
                drop(st);

                let phys_c = phys.clone();
                let session_c = session.clone();
                let renderer_c = renderer_scroll.clone();
                let scroll_off_c = scroll_off.clone();
                gl_area.add_tick_callback(move |area, clock| {
                    let now_us = clock.frame_time();
                    let mut st = phys_c.borrow_mut();
                    let dt = if st.last_frame_us == 0 {
                        1.0 / 120.0
                    } else {
                        ((now_us - st.last_frame_us) as f32 * 1e-6).clamp(0.001, 0.05)
                    };
                    st.last_frame_us = now_us;

                    let cell_h = renderer_c
                        .borrow()
                        .as_ref()
                        .map(|r| r.cell_metrics().height)
                        .unwrap_or(18.0)
                        .max(6.0);

                    let alpha = 1.0 - (-24.0 * dt).exp();
                    let target_step = st.target_px * alpha;
                    st.target_px -= target_step;

                    let kin_step = st.velocity_px * dt;
                    st.velocity_px *= (-7.5 * dt).exp();

                    let step = target_step + kin_step;
                    let keep_going = apply_scroll_px(step, cell_h, &session_c, &scroll_off_c);
                    if !keep_going {
                        st.target_px = 0.0;
                        st.velocity_px = 0.0;
                    }
                    area.queue_render();

                    if st.target_px.abs() <= 0.15 && st.velocity_px.abs() <= 4.0 {
                        if st.target_px.abs() > 0.001 {
                            let rem = st.target_px;
                            st.target_px = 0.0;
                            apply_scroll_px(rem, cell_h, &session_c, &scroll_off_c);
                            area.queue_render();
                        }
                        st.velocity_px = 0.0;
                        st.tick_active = false;
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
        };

        let session = self.session.clone();
        let renderer_scroll = self.renderer.clone();
        let config = self.config.clone();
        let gl_area = self.gl_area.clone();
        let scroll_off = self.scroll_pixel_offset.clone();
        let phys_scroll = phys.clone();
        let last_cell_scr = self.last_pointer_cell.clone();
        let kick_for_scroll = kick_scroll_tick.clone();
        scroll.connect_scroll(move |ctrl, _dx, dy| {
            let cfg = config.borrow();
            let mult = cfg.scroll_multiplier;
            let smooth = cfg.smooth_scroll;
            drop(cfg);

            let is_surface = ctrl.unit() == gtk4::gdk::ScrollUnit::Surface;
            let shift = ctrl
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);

            let (alt_screen, mouse_mode) = {
                let term = session.term.lock();
                let m = term.mode();
                (m.contains(TermMode::ALT_SCREEN), m.intersects(TermMode::MOUSE_MODE))
            };

            if mouse_mode && !shift {
                let (col, row) = last_cell_scr.get();
                let btn = if dy < 0.0 { 64 } else { 65 };
                let lines = if is_surface {
                    let mut st = phys_scroll.borrow_mut();
                    st.alt_acc += -dy * mult * 0.06;
                    let w = st.alt_acc.trunc() as i32;
                    st.alt_acc -= w as f64;
                    w.abs()
                } else {
                    1
                };
                for _ in 0..lines.min(8) {
                    let seq = format!("\x1b[<{btn};{col};{row}M");
                    session.write_bytes(seq.as_bytes());
                }
                return glib::Propagation::Stop;
            }

            if alt_screen {
                scroll_off.set(0.0);
                {
                    let mut st = phys_scroll.borrow_mut();
                    st.target_px = 0.0;
                    st.velocity_px = 0.0;
                }
                let lines = if is_surface {
                    let mut st = phys_scroll.borrow_mut();
                    st.alt_acc += -dy * mult * 0.06;
                    let w = st.alt_acc.trunc() as i32;
                    st.alt_acc -= w as f64;
                    w
                } else {
                    let l = (-dy * mult).round() as i32;
                    if l == 0 {
                        if dy < 0.0 { 1 } else { -1 }
                    } else {
                        l
                    }
                };
                if lines != 0 {
                    let seq = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
                    for _ in 0..lines.abs().min(8) {
                        session.write_bytes(seq);
                    }
                }
            } else if smooth {
                let cell_h = renderer_scroll
                    .borrow()
                    .as_ref()
                    .map(|r| r.cell_metrics().height)
                    .unwrap_or(18.0)
                    .max(6.0);
                let delta_px = if is_surface {
                    (-dy * mult * 0.55) as f32
                } else {
                    (-dy * mult) as f32 * (cell_h * 0.85)
                };
                let (at_bottom, at_top) = {
                    let term = session.term.lock();
                    let g = term.grid();
                    (g.display_offset() == 0, g.display_offset() >= g.history_size())
                };
                if (at_bottom && delta_px < 0.0 && scroll_off.get() <= 0.0)
                    || (at_top && delta_px > 0.0 && scroll_off.get() >= 0.0)
                {
                    let mut st = phys_scroll.borrow_mut();
                    st.target_px = 0.0;
                    st.velocity_px = 0.0;
                    scroll_off.set(0.0);
                } else {
                    {
                        let mut st = phys_scroll.borrow_mut();
                        st.velocity_px = 0.0;
                        st.target_px += delta_px;
                    }
                    kick_for_scroll();
                }
            } else {
                scroll_off.set(0.0);
                let lines = if is_surface {
                    (-dy * mult * 0.08).round() as i32
                } else {
                    let l = (-dy * mult).round() as i32;
                    if l == 0 {
                        if dy < 0.0 { 1 } else { -1 }
                    } else {
                        l
                    }
                };
                if lines != 0 {
                    session.scroll_display(lines);
                    gl_area.queue_render();
                }
            }
            glib::Propagation::Stop
        });

        let config_dec = self.config.clone();
        let session_dec = self.session.clone();
        let phys_dec = phys.clone();
        scroll.connect_decelerate(move |_ctrl, _vx, vy| {
            let cfg = config_dec.borrow();
            let smooth = cfg.smooth_scroll;
            let mult = cfg.scroll_multiplier;
            drop(cfg);
            if !smooth {
                return;
            }
            let alt_screen = {
                let term = session_dec.term.lock();
                term.mode().contains(TermMode::ALT_SCREEN)
            };
            if alt_screen {
                return;
            }
            phys_dec.borrow_mut().velocity_px = (-vy * mult * 0.55) as f32;
            kick_scroll_tick();
        });

        self.gl_area.add_controller(scroll);
    }

    fn setup_timers(&self) {
        let alive_destroy = self.alive.clone();
        let timer_ids_destroy = self.timer_ids.clone();
        self.gl_area.connect_destroy(move |_| {
            alive_destroy.set(false);
            for id in timer_ids_destroy.borrow_mut().drain(..) {
                id.remove();
            }
        });

        let cursor_phase = self.cursor_phase.clone();
        let gl_area = self.gl_area.clone();
        let config = self.config.clone();
        let is_focused = self.is_focused.clone();
        let alive_blink = self.alive.clone();
        let interval = config.borrow().cursor_blink_ms;

        let blink_id = glib::timeout_add_local(Duration::from_millis(interval.max(150)), move || {
            if !alive_blink.get() {
                return glib::ControlFlow::Break;
            }
            if config.borrow().cursor_blink && is_focused.get() {
                cursor_phase.set(!cursor_phase.get());
                gl_area.queue_render();
            }
            glib::ControlFlow::Continue
        });
        self.timer_ids.borrow_mut().push(blink_id);

        // Monitor foreground process completion for notifications using Weak ref
        let session_weak = Rc::downgrade(&self.session);
        let is_focused_mon = self.is_focused.clone();
        let config_mon = self.config.clone();
        let on_done_mon = self.on_command_done.clone();
        let alive_mon = self.alive.clone();
        let was_running = Rc::new(Cell::new(false));
        let mon_id = glib::timeout_add_local(Duration::from_millis(600), move || {
            if !alive_mon.get() {
                return glib::ControlFlow::Break;
            }
            let Some(session_mon) = session_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let running = session_mon.has_foreground_process();
            if was_running.get() && !running && !is_focused_mon.get() && config_mon.borrow().notify_command_done {
                if let Some(cb) = on_done_mon.borrow().as_ref() {
                    cb();
                }
            }
            was_running.set(running);
            glib::ControlFlow::Continue
        });
        self.timer_ids.borrow_mut().push(mon_id);
    }

    fn setup_drag_drop(&self) {
        let drop_target = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let session = self.session.clone();
        drop_target.connect_drop(move |_, value, _, _| {
            if let Ok(file_list) = value.get::<gdk::FileList>() {
                let mut quoted = Vec::new();
                for file in file_list.files() {
                    if let Some(path) = file.path() {
                        let s = path.to_string_lossy();
                        let escaped = s.replace('\'', "'\\''");
                        quoted.push(format!("'{escaped}'"));
                    }
                }
                if !quoted.is_empty() {
                    let payload = format!("{} ", quoted.join(" "));
                    session.write_bytes(payload.as_bytes());
                    return true;
                }
            }
            false
        });
        self.gl_area.add_controller(drop_target);
    }

    fn setup_context_menu(&self) {
        let menu = gtk4::gio::Menu::new();
        menu.append(Some("Kopiuj"), Some("term.copy"));
        menu.append(Some("Wklej"), Some("term.paste"));
        menu.append(Some("Zaznacz wszystko"), Some("term.select-all"));

        let extra = gtk4::gio::Menu::new();
        extra.append(Some("Podziel w prawo"), Some("win.split-horizontal"));
        extra.append(Some("Podziel w dół"), Some("win.split-vertical"));
        extra.append(Some("Nowa karta"), Some("win.new-tab"));
        extra.append(Some("Ustawienia"), Some("win.preferences"));
        menu.append_section(None, &extra);

        let popover = gtk4::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&self.container);
        popover.set_has_arrow(false);

        let actions = gtk4::gio::SimpleActionGroup::new();
        let v = self.clone();
        let copy_act = gtk4::gio::SimpleAction::new("copy", None);
        copy_act.connect_activate(move |_, _| v.copy_selection());
        actions.add_action(&copy_act);

        let v = self.clone();
        let paste_act = gtk4::gio::SimpleAction::new("paste", None);
        paste_act.connect_activate(move |_, _| v.paste_clipboard());
        actions.add_action(&paste_act);

        let v = self.clone();
        let sel_act = gtk4::gio::SimpleAction::new("select-all", None);
        sel_act.connect_activate(move |_, _| v.select_all());
        actions.add_action(&sel_act);

        self.container.insert_action_group("term", Some(&actions));

        let right_click = gtk4::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        right_click.connect_pressed(move |_, _, x, y| {
            popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            popover.popup();
        });
        self.gl_area.add_controller(right_click);
    }
}

fn pixel_to_cell_1based(
    gl_area: &gtk4::GLArea,
    renderer: &Rc<RefCell<Option<GpuRenderer>>>,
    config: &Rc<RefCell<Config>>,
    session: &Rc<TerminalSession>,
    x: f64,
    y: f64,
) -> Option<(usize, usize)> {
    let r_borrow = renderer.borrow();
    let r = r_borrow.as_ref()?;
    let scale = gl_area.scale_factor() as f32;
    let cfg = config.borrow();
    let m = r.cell_metrics();
    let px = (x as f32 * scale - cfg.padding_x * scale).max(0.0);
    let py = (y as f32 * scale - cfg.padding_y * scale).max(0.0);
    let col = (px / m.width).floor() as usize;
    let row = (py / m.height).floor() as usize;

    let term = session.term.lock();
    let max_col = term.columns().saturating_sub(1);
    let max_row = term.screen_lines().saturating_sub(1);
    Some((col.min(max_col) + 1, row.min(max_row) + 1))
}

fn pixel_to_point(
    gl_area: &gtk4::GLArea,
    renderer: &Rc<RefCell<Option<GpuRenderer>>>,
    config: &Rc<RefCell<Config>>,
    session: &Rc<TerminalSession>,
    x: f64,
    y: f64,
) -> Option<Point> {
    let r_borrow = renderer.borrow();
    let r = r_borrow.as_ref()?;
    let scale = gl_area.scale_factor() as f32;
    let cfg = config.borrow();
    let m = r.cell_metrics();
    let px = (x as f32 * scale - cfg.padding_x * scale).max(0.0);
    let py = (y as f32 * scale - cfg.padding_y * scale).max(0.0);
    let col = (px / m.width).floor() as usize;
    let row = (py / m.height).floor() as i32;

    let term = session.term.lock();
    let max_col = term.columns().saturating_sub(1);
    let max_line = term.screen_lines() as i32 - 1;
    let display_offset = term.grid().display_offset() as i32;
    let line = Line((row - display_offset).clamp(-(term.history_size() as i32), max_line));
    Some(Point::new(line, Column(col.min(max_col))))
}

fn encode_key(keyval: gdk::Key, state: gdk::ModifierType, app_cursor: bool) -> Option<Vec<u8>> {
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let alt = state.contains(gdk::ModifierType::ALT_MASK);
    let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
    let has_mod = ctrl || alt || shift;
    let mod_code = 1
        + if shift { 1 } else { 0 }
        + if alt { 2 } else { 0 }
        + if ctrl { 4 } else { 0 };

    // Cursor & Home/End keys (CSI 1;<mod><final> when modified)
    let csi_final = match keyval {
        gdk::Key::Up => Some(('A', app_cursor)),
        gdk::Key::Down => Some(('B', app_cursor)),
        gdk::Key::Right => Some(('C', app_cursor)),
        gdk::Key::Left => Some(('D', app_cursor)),
        gdk::Key::Home => Some(('H', app_cursor)),
        gdk::Key::End => Some(('F', app_cursor)),
        _ => None,
    };
    if let Some((final_ch, use_ss3)) = csi_final {
        if has_mod {
            return Some(format!("\x1b[1;{mod_code}{final_ch}").into_bytes());
        }
        let prefix = if use_ss3 { 'O' } else { '[' };
        return Some(format!("\x1b{prefix}{final_ch}").into_bytes());
    }

    // F1-F4 keys (SS3 when unmodified, CSI 1;<mod>P..S when modified)
    let f14_final = match keyval {
        gdk::Key::F1 => Some('P'),
        gdk::Key::F2 => Some('Q'),
        gdk::Key::F3 => Some('R'),
        gdk::Key::F4 => Some('S'),
        _ => None,
    };
    if let Some(final_ch) = f14_final {
        if has_mod {
            return Some(format!("\x1b[1;{mod_code}{final_ch}").into_bytes());
        }
        return Some(format!("\x1bO{final_ch}").into_bytes());
    }

    // Tilde keys: Insert, Delete, PageUp, PageDown, F5-F12 (CSI <n>;<mod>~ when modified)
    let tilde_code = match keyval {
        gdk::Key::Insert => Some(2),
        gdk::Key::Delete => Some(3),
        gdk::Key::Page_Up => Some(5),
        gdk::Key::Page_Down => Some(6),
        gdk::Key::F5 => Some(15),
        gdk::Key::F6 => Some(17),
        gdk::Key::F7 => Some(18),
        gdk::Key::F8 => Some(19),
        gdk::Key::F9 => Some(20),
        gdk::Key::F10 => Some(21),
        gdk::Key::F11 => Some(23),
        gdk::Key::F12 => Some(24),
        _ => None,
    };
    if let Some(n) = tilde_code {
        if has_mod {
            return Some(format!("\x1b[{n};{mod_code}~").into_bytes());
        }
        return Some(format!("\x1b[{n}~").into_bytes());
    }

    // Basic special keys
    match keyval {
        gdk::Key::Return | gdk::Key::KP_Enter => return Some(b"\r".to_vec()),
        gdk::Key::BackSpace => return Some(if alt { b"\x1b\x7f".to_vec() } else { b"\x7f".to_vec() }),
        gdk::Key::Tab => return Some(if shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }),
        gdk::Key::ISO_Left_Tab => return Some(b"\x1b[Z".to_vec()),
        gdk::Key::Escape => return Some(b"\x1b".to_vec()),
        _ => {}
    }

    if let Some(ch) = keyval.to_unicode() {
        if ctrl {
            let byte = match ch {
                '@' | ' ' => Some(0x00),
                'a'..='z' => Some((ch as u8) - b'a' + 1),
                'A'..='Z' => Some((ch as u8) - b'A' + 1),
                '[' => Some(0x1b),
                '\\' => Some(0x1c),
                ']' => Some(0x1d),
                '^' => Some(0x1e),
                '_' | '/' => Some(0x1f),
                _ => None,
            };
            if let Some(b) = byte {
                return if alt {
                    Some(vec![0x1b, b])
                } else {
                    Some(vec![b])
                };
            }
        }

        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        // Only treat Alt as ESC prefix for ASCII keys (so AltGr / Polish diacritics work!)
        if alt && ch.is_ascii() {
            let mut out = Vec::with_capacity(1 + s.len());
            out.push(0x1b);
            out.extend_from_slice(s.as_bytes());
            return Some(out);
        }
        return Some(s.as_bytes().to_vec());
    }

    None
}

fn detect_link_at(session: &TerminalSession, point: Point) -> Option<(i32, usize, usize, String)> {
    let term = session.term.lock();
    let grid = term.grid();
    let cols = grid.columns();
    if point.column.0 >= cols {
        return None;
    }

    // Check explicit OSC 8 hyperlink first
    if let Some(hl) = grid[point.line][point.column].hyperlink() {
        let uri = hl.uri().to_string();
        let mut start = point.column.0;
        while start > 0 {
            if grid[point.line][Column(start - 1)]
                .hyperlink()
                .is_some_and(|h| h.uri() == uri)
            {
                start -= 1;
            } else {
                break;
            }
        }
        let mut end = point.column.0;
        while end + 1 < cols {
            if grid[point.line][Column(end + 1)]
                .hyperlink()
                .is_some_and(|h| h.uri() == uri)
            {
                end += 1;
            } else {
                break;
            }
        }
        return Some((point.line.0, start, end, uri));
    }

    let mut row_chars = Vec::with_capacity(cols);
    for col in 0..cols {
        let c = grid[point.line][Column(col)].c;
        row_chars.push(if c == '\0' { ' ' } else { c });
    }
    let col = point.column.0;
    if row_chars[col].is_whitespace() {
        return None;
    }
    let mut start = col;
    while start > 0 && !row_chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = col;
    while end + 1 < cols && !row_chars[end + 1].is_whitespace() {
        end += 1;
    }
    let raw: String = row_chars[start..=end].iter().collect();
    let trimmed = raw.trim_matches(|c: char| matches!(c, ',' | ';' | ')' | ']' | '}' | '\'' | '"' | '<' | '>'));
    let trimmed = trimmed.trim_end_matches('.');
    if trimmed.is_empty() {
        return None;
    }

    let is_url = trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://");
    let has_line_suffix = trimmed
        .rsplit_once(':')
        .is_some_and(|(lhs, rhs)| !lhs.is_empty() && !rhs.is_empty() && rhs.chars().all(|c| c.is_ascii_digit()));
    let is_rel_file = !is_url
        && trimmed.contains('/')
        && !trimmed.contains("://")
        && trimmed.len() > 3
        && (has_line_suffix || trimmed.rsplit('/').next().is_some_and(|f| f.contains('.')));
    let is_path = !is_url
        && ((trimmed.starts_with('/') || trimmed.starts_with("./") || trimmed.starts_with("~/")) && trimmed.len() > 2
            || is_rel_file);

    if is_url || is_path {
        let trim_start = raw.find(trimmed).unwrap_or(0);
        let final_start = start + trim_start;
        let final_end = final_start + trimmed.chars().count().saturating_sub(1);
        Some((point.line.0, final_start, final_end, trimmed.to_string()))
    } else {
        None
    }
}

/// Edytor okienkowy z obsługą numeru wiersza, jeśli któryś jest.
fn default_editor() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    [("code", "code -g {file}:{line}"), ("kate", "kate -l {line} {file}"), ("zed", "zed {file}:{line}")]
        .iter()
        .find(|(p, _)| std::env::split_paths(&path).any(|d| d.join(p).is_file()))
        .map(|(_, t)| t.to_string())
}

fn strip_line_col_suffix(s: &str) -> &str {
    let mut cur = s;
    for _ in 0..2 {
        if let Some((lhs, rhs)) = cur.rsplit_once(':')
            && !lhs.is_empty()
            && !rhs.is_empty()
            && rhs.chars().all(|c| c.is_ascii_digit())
        {
            cur = lhs;
        } else {
            break;
        }
    }
    cur
}

pub fn open_link(target: &str, cwd: Option<&std::path::Path>, editor: &str) {
    if target.starts_with("http://") || target.starts_with("https://") || target.starts_with("file://") {
        let _ = gtk4::gio::AppInfo::launch_default_for_uri(
            target,
            None::<&gtk4::gio::AppLaunchContext>,
        );
    } else {
        let clean = strip_line_col_suffix(target);
        let path_str = if let Some(rest) = clean.strip_prefix("~/") {
            if let Some(home) = dirs::home_dir() {
                home.join(rest).to_string_lossy().to_string()
            } else {
                clean.to_string()
            }
        } else if clean.starts_with('/') {
            clean.to_string()
        } else if let Some(dir) = cwd {
            dir.join(clean.trim_start_matches("./")).to_string_lossy().to_string()
        } else {
            clean.to_string()
        };
        let line = target[clean.len()..].split(':').nth(1).and_then(|n| n.parse().ok());
        let template = if !editor.trim().is_empty() {
            editor.to_string()
        } else {
            line.and_then(|_| default_editor()).unwrap_or_default()
        };
        let argv = crate::extras::editor_command(&template, &path_str, line)
            .unwrap_or_else(|| vec!["xdg-open".into(), path_str.clone()]);
        if let Some((program, args)) = argv.split_first() {
            // czekamy w tle, żeby nie zostawiać procesów zombie
            if let Ok(mut child) = std::process::Command::new(program).args(args).spawn() {
                std::thread::spawn(move || child.wait());
            }
        }
    }
}
