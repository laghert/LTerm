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
use crate::terminal::{TerminalEvent, TerminalSession};

#[derive(Clone)]
pub struct TerminalView {
    pub container: gtk4::Box,
    pub gl_area: gtk4::GLArea,
    pub session: Rc<TerminalSession>,
    renderer: Rc<RefCell<Option<GpuRenderer>>>,
    config: Rc<RefCell<Config>>,
    cursor_phase: Rc<Cell<bool>>,
    bell_flash: Rc<Cell<f32>>,
    scroll_pixel_offset: Rc<Cell<f32>>,
    hovered_link: Rc<RefCell<Option<(i32, usize, usize, String)>>>,
    ctrl_held: Rc<Cell<bool>>,
    last_size: Rc<Cell<(i32, i32)>>,
    is_focused: Rc<Cell<bool>>,
    on_title_changed: Rc<RefCell<Option<Box<dyn Fn(&str)>>>>,
    on_exit: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_bell: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_command_done: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_focused: Rc<RefCell<Option<Box<dyn Fn()>>>>,
}

impl TerminalView {
    pub fn new(
        config: Rc<RefCell<Config>>,
        working_dir: Option<PathBuf>,
        command: Option<Vec<String>>,
    ) -> anyhow::Result<Self> {
        let cfg = config.borrow().clone();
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
        )?);

        let gl_area = gtk4::GLArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .can_focus(true)
            .auto_render(false)
            .build();

        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        container.set_hexpand(true);
        container.set_vexpand(true);
        container.append(&gl_area);

        let view = Self {
            container,
            gl_area,
            session,
            renderer: Rc::new(RefCell::new(None)),
            config,
            cursor_phase: Rc::new(Cell::new(true)),
            bell_flash: Rc::new(Cell::new(0.0)),
            scroll_pixel_offset: Rc::new(Cell::new(0.0)),
            hovered_link: Rc::new(RefCell::new(None)),
            ctrl_held: Rc::new(Cell::new(false)),
            last_size: Rc::new(Cell::new((0, 0))),
            is_focused: Rc::new(Cell::new(true)),
            on_title_changed: Rc::new(RefCell::new(None)),
            on_exit: Rc::new(RefCell::new(None)),
            on_bell: Rc::new(RefCell::new(None)),
            on_command_done: Rc::new(RefCell::new(None)),
            on_focused: Rc::new(RefCell::new(None)),
        };

        view.setup_gl();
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
        if let Some(display) = gdk::Display::default() {
            display.clipboard().read_text_async(
                None::<&gtk4::gio::Cancellable>,
                move |res| {
                    if let Ok(Some(text)) = res {
                        let bracketed = {
                            let term = session.term.lock();
                            term.mode().contains(TermMode::BRACKETED_PASTE)
                        };
                        if bracketed {
                            let mut bytes = Vec::with_capacity(text.len() + 12);
                            bytes.extend_from_slice(b"\x1b[200~");
                            bytes.extend_from_slice(text.as_bytes());
                            bytes.extend_from_slice(b"\x1b[201~");
                            session.write_bytes(&bytes);
                        } else {
                            session.write_bytes(text.as_bytes());
                        }
                    }
                },
            );
        }
    }

    pub fn select_all(&self) {
        self.session.select_all();
        self.gl_area.queue_render();
    }

    pub fn focus(&self) {
        self.gl_area.grab_focus();
    }

    pub fn search_and_highlight(&self, query: &str, forward: bool) -> bool {
        if query.is_empty() {
            self.session.clear_selection();
            self.gl_area.queue_render();
            return false;
        }
        let mut term = self.session.term.lock();
        let grid = term.grid();
        let total = grid.total_lines();
        let history = grid.history_size() as i32;
        let screen = grid.screen_lines() as i32;
        let cols = grid.columns();
        let query_lower = query.to_lowercase();

        let mut lines_iter: Vec<i32> = (-history..screen).collect();
        if !forward {
            lines_iter.reverse();
        }

        for line_idx in lines_iter {
            let line = Line(line_idx);
            let mut row_str = String::with_capacity(cols);
            for col in 0..cols {
                let c = grid[line][Column(col)].c;
                row_str.push(if c == '\0' { ' ' } else { c });
            }
            if let Some(byte_pos) = row_str.to_lowercase().find(&query_lower) {
                let start_col = row_str[..byte_pos].chars().count();
                let end_col = start_col + query.chars().count().saturating_sub(1);
                let start = Point::new(line, Column(start_col));
                let end = Point::new(line, Column(end_col.min(cols.saturating_sub(1))));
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
                let _ = total;
                self.gl_area.queue_render();
                return true;
            }
        }
        false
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

    fn setup_gl(&self) {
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
        let session_ref = self.session.clone();
        let cursor_phase_ref = self.cursor_phase.clone();
        let bell_flash_ref = self.bell_flash.clone();
        let scroll_off_ref = self.scroll_pixel_offset.clone();
        let hovered_link_ref = self.hovered_link.clone();
        let is_focused_ref = self.is_focused.clone();
        self.gl_area.connect_render(move |area, _ctx| {
            let scale = area.scale_factor() as f32;
            let vw = area.width() * area.scale_factor();
            let vh = area.height() * area.scale_factor();
            let cfg = config_ref.borrow();
            let theme = cfg.active_theme();
            let link = hovered_link_ref
                .borrow()
                .as_ref()
                .map(|(l, sc, ec, _)| (*l, *sc, *ec));
            if let Some(r) = renderer_ref.borrow_mut().as_mut() {
                r.update_font(&cfg, scale);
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

        glib::MainContext::default().spawn_local(async move {
            use futures_util::StreamExt;
            while let Some(first) = rx.next().await {
                let mut batch = vec![first];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                let mut need_render = false;
                for ev in batch {
                    match ev {
                        TerminalEvent::Wakeup => {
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
                            if config_ref.borrow().visual_bell {
                                bell_flash.set(1.0);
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

        // Mouse click & selection
        let click = gtk4::GestureClick::builder().button(0).build();
        let session = self.session.clone();
        let renderer = self.renderer.clone();
        let config = self.config.clone();
        let gl_area = self.gl_area.clone();
        let ctrl_held_click = self.ctrl_held.clone();
        let hovered_click = self.hovered_link.clone();
        let view_for_press = self.clone();

        click.connect_pressed(move |gesture, n_press, x, y| {
            gl_area.grab_focus();
            let button = gesture.current_button();
            if button == gdk::BUTTON_MIDDLE {
                view_for_press.paste_clipboard();
                return;
            }
            if button != gdk::BUTTON_PRIMARY {
                return;
            }
            if ctrl_held_click.get() {
                if let Some((_, _, _, target)) = hovered_click.borrow().clone() {
                    open_link(&target, session.current_working_dir().as_deref());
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
        let config_rel = self.config.clone();
        let view_rel = self.clone();
        click.connect_released(move |gesture, _n_press, _x, _y| {
            if gesture.current_button() == gdk::BUTTON_PRIMARY && config_rel.borrow().copy_on_select {
                view_rel.copy_selection();
            }
            let _ = &session_rel;
        });
        self.gl_area.add_controller(click);

        // Drag selection
        let drag = gtk4::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).build();
        let session = self.session.clone();
        let renderer = self.renderer.clone();
        let config = self.config.clone();
        let gl_area = self.gl_area.clone();
        drag.connect_drag_update(move |gesture, offset_x, offset_y| {
            if let Some((start_x, start_y)) = gesture.start_point() {
                if let Some(point) = pixel_to_point(
                    &gl_area,
                    &renderer,
                    &config,
                    &session,
                    start_x + offset_x,
                    start_y + offset_y,
                ) {
                    session.update_selection(point, Side::Right);
                    gl_area.queue_render();
                }
            }
        });
        self.gl_area.add_controller(drag);

        // Motion for Ctrl+Hover link detection
        let motion = gtk4::EventControllerMotion::new();
        {
            let session = self.session.clone();
            let renderer = self.renderer.clone();
            let config = self.config.clone();
            let gl_area = self.gl_area.clone();
            let ctrl_held = self.ctrl_held.clone();
            let hovered_link = self.hovered_link.clone();
            motion.connect_motion(move |_, x, y| {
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

        // Scroll wheel (with optional pixel smooth scrolling)
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        let session = self.session.clone();
        let renderer_scroll = self.renderer.clone();
        let config = self.config.clone();
        let gl_area = self.gl_area.clone();
        let scroll_off = self.scroll_pixel_offset.clone();
        scroll.connect_scroll(move |_ctrl, _dx, dy| {
            let cfg = config.borrow();
            let mult = cfg.scroll_multiplier;
            let smooth = cfg.smooth_scroll;
            drop(cfg);

            let alt_screen = {
                let term = session.term.lock();
                term.mode().contains(TermMode::ALT_SCREEN)
            };

            if alt_screen {
                scroll_off.set(0.0);
                let lines = (-dy * mult).round() as i32;
                let lines = if lines == 0 {
                    if dy < 0.0 { 1 } else { -1 }
                } else {
                    lines
                };
                let seq = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
                for _ in 0..lines.abs().min(5) {
                    session.write_bytes(seq);
                }
            } else if smooth {
                let cell_h = renderer_scroll
                    .borrow()
                    .as_ref()
                    .map(|r| r.cell_metrics().height)
                    .unwrap_or(18.0)
                    .max(6.0);
                let delta_px = (-dy * mult) as f32 * (cell_h * 0.45);
                let mut acc = scroll_off.get() + delta_px;
                let whole_lines = (acc / cell_h).trunc() as i32;
                acc -= whole_lines as f32 * cell_h;
                if whole_lines != 0 {
                    session.scroll_display(whole_lines);
                }
                let at_bottom = session.term.lock().grid().display_offset() == 0;
                if at_bottom && acc < 0.0 {
                    acc = 0.0;
                }
                scroll_off.set(acc);
                gl_area.queue_render();
            } else {
                scroll_off.set(0.0);
                let lines = (-dy * mult).round() as i32;
                let lines = if lines == 0 {
                    if dy < 0.0 { 1 } else { -1 }
                } else {
                    lines
                };
                session.scroll_display(lines);
                gl_area.queue_render();
            }
            glib::Propagation::Stop
        });
        self.gl_area.add_controller(scroll);
    }

    fn setup_timers(&self) {
        let cursor_phase = self.cursor_phase.clone();
        let gl_area = self.gl_area.clone();
        let config = self.config.clone();
        let is_focused = self.is_focused.clone();
        let interval = config.borrow().cursor_blink_ms;

        glib::timeout_add_local(Duration::from_millis(interval.max(150)), move || {
            if gl_area.root().is_none() && !gl_area.is_realized() {
                // Continue until widget is destroyed
            }
            if config.borrow().cursor_blink && is_focused.get() {
                cursor_phase.set(!cursor_phase.get());
                gl_area.queue_render();
            }
            glib::ControlFlow::Continue
        });

        let bell_flash = self.bell_flash.clone();
        let gl_area = self.gl_area.clone();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let cur = bell_flash.get();
            if cur > 0.005 {
                bell_flash.set((cur - 0.08).max(0.0));
                gl_area.queue_render();
            }
            glib::ControlFlow::Continue
        });

        // Monitor foreground process completion for notifications
        let session_mon = self.session.clone();
        let is_focused_mon = self.is_focused.clone();
        let config_mon = self.config.clone();
        let on_done_mon = self.on_command_done.clone();
        let was_running = Rc::new(Cell::new(false));
        glib::timeout_add_local(Duration::from_millis(600), move || {
            let running = session_mon.has_foreground_process();
            if was_running.get() && !running && !is_focused_mon.get() && config_mon.borrow().notify_command_done {
                if let Some(cb) = on_done_mon.borrow().as_ref() {
                    cb();
                }
            }
            was_running.set(running);
            glib::ControlFlow::Continue
        });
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
        menu.append(Some("Copy"), Some("term.copy"));
        menu.append(Some("Paste"), Some("term.paste"));
        menu.append(Some("Select All"), Some("term.select-all"));

        let extra = gtk4::gio::Menu::new();
        extra.append(Some("Split Right"), Some("win.split-horizontal"));
        extra.append(Some("Split Down"), Some("win.split-vertical"));
        extra.append(Some("New Tab"), Some("win.new-tab"));
        extra.append(Some("Preferences"), Some("win.preferences"));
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

    // Special navigation & function keys
    let special: Option<&[u8]> = match keyval {
        gdk::Key::Return | gdk::Key::KP_Enter => Some(b"\r"),
        gdk::Key::BackSpace => Some(if alt { b"\x1b\x7f" } else { b"\x7f" }),
        gdk::Key::Tab => Some(if shift { b"\x1b[Z" } else { b"\t" }),
        gdk::Key::ISO_Left_Tab => Some(b"\x1b[Z"),
        gdk::Key::Escape => Some(b"\x1b"),
        gdk::Key::Up => Some(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }),
        gdk::Key::Down => Some(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }),
        gdk::Key::Right => Some(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }),
        gdk::Key::Left => Some(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }),
        gdk::Key::Home => Some(if app_cursor { b"\x1bOH" } else { b"\x1b[H" }),
        gdk::Key::End => Some(if app_cursor { b"\x1bOF" } else { b"\x1b[F" }),
        gdk::Key::Insert => Some(b"\x1b[2~"),
        gdk::Key::Delete => Some(b"\x1b[3~"),
        gdk::Key::Page_Up => Some(b"\x1b[5~"),
        gdk::Key::Page_Down => Some(b"\x1b[6~"),
        gdk::Key::F1 => Some(b"\x1bOP"),
        gdk::Key::F2 => Some(b"\x1bOQ"),
        gdk::Key::F3 => Some(b"\x1bOR"),
        gdk::Key::F4 => Some(b"\x1bOS"),
        gdk::Key::F5 => Some(b"\x1b[15~"),
        gdk::Key::F6 => Some(b"\x1b[17~"),
        gdk::Key::F7 => Some(b"\x1b[18~"),
        gdk::Key::F8 => Some(b"\x1b[19~"),
        gdk::Key::F9 => Some(b"\x1b[20~"),
        gdk::Key::F10 => Some(b"\x1b[21~"),
        gdk::Key::F11 => Some(b"\x1b[23~"),
        gdk::Key::F12 => Some(b"\x1b[24~"),
        _ => None,
    };

    if let Some(seq) = special {
        if (ctrl || alt || shift) && matches!(keyval, gdk::Key::Up | gdk::Key::Down | gdk::Key::Left | gdk::Key::Right) {
            let mod_code = 1
                + if shift { 1 } else { 0 }
                + if alt { 2 } else { 0 }
                + if ctrl { 4 } else { 0 };
            let dir = match keyval {
                gdk::Key::Up => 'A',
                gdk::Key::Down => 'B',
                gdk::Key::Right => 'C',
                gdk::Key::Left => 'D',
                _ => 'A',
            };
            return Some(format!("\x1b[1;{mod_code}{dir}").into_bytes());
        }
        return Some(seq.to_vec());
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
    let is_path = !is_url
        && (trimmed.starts_with('/') || trimmed.starts_with("./") || trimmed.starts_with("~/"))
        && trimmed.len() > 2;

    if is_url || is_path {
        let trim_start = raw.find(trimmed).unwrap_or(0);
        let final_start = start + trim_start;
        let final_end = final_start + trimmed.chars().count().saturating_sub(1);
        Some((point.line.0, final_start, final_end, trimmed.to_string()))
    } else {
        None
    }
}

fn open_link(target: &str, cwd: Option<&std::path::Path>) {
    if target.starts_with("http://") || target.starts_with("https://") || target.starts_with("file://") {
        let _ = gtk4::gio::AppInfo::launch_default_for_uri(
            target,
            None::<&gtk4::gio::AppLaunchContext>,
        );
    } else {
        let path_str = if let Some(rest) = target.strip_prefix("~/") {
            if let Some(home) = dirs::home_dir() {
                home.join(rest).to_string_lossy().to_string()
            } else {
                target.to_string()
            }
        } else if target.starts_with("./") {
            if let Some(dir) = cwd {
                dir.join(&target[2..]).to_string_lossy().to_string()
            } else {
                target.to_string()
            }
        } else {
            target.to_string()
        };
        let _ = std::process::Command::new("xdg-open").arg(path_str).spawn();
    }
}
