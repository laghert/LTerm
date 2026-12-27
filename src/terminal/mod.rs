pub mod capture;
pub mod osc;
mod shell;
mod tee;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};

use alacritty_terminal::event::{Event as AlacEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, Notifier};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config as TermConfig, Term};
use alacritty_terminal::tty::{self, Options as PtyOptions, Shell};

#[derive(Debug, Clone)]
pub enum TerminalEvent {
    Wakeup,
    Title(String),
    ResetTitle,
    Bell,
    ClipboardStore(String),
    Exit,
    Shell(osc::ShellEvent),
}

#[derive(Clone)]
pub struct EventProxy {
    tx: UnboundedSender<TerminalEvent>,
}

impl EventListener for EventProxy {
    fn send_event(&self, event: AlacEvent) {
        let mapped = match event {
            AlacEvent::Wakeup => Some(TerminalEvent::Wakeup),
            AlacEvent::Title(t) => Some(TerminalEvent::Title(t)),
            AlacEvent::ResetTitle => Some(TerminalEvent::ResetTitle),
            AlacEvent::Bell => Some(TerminalEvent::Bell),
            AlacEvent::ClipboardStore(_, text) => Some(TerminalEvent::ClipboardStore(text)),
            AlacEvent::Exit | AlacEvent::ChildExit(_) => Some(TerminalEvent::Exit),
            _ => None,
        };
        if let Some(ev) = mapped {
            let _ = self.tx.unbounded_send(ev);
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TermDimensions {
    pub cols: usize,
    pub lines: usize,
}

impl Dimensions for TermDimensions {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct TerminalSession {
    pub term: Arc<FairMutex<Term<EventProxy>>>,
    /// Powłoka zgłasza granice poleceń, więc karta może pokazywać bloki.
    pub integrated: bool,
    notifier: Notifier,
    child_pid: u32,
    rx: RefCell<Option<UnboundedReceiver<TerminalEvent>>>,
    _io_thread: Option<std::thread::JoinHandle<(EventLoop<tee::TeePty, EventProxy>, alacritty_terminal::event_loop::State)>>,
}

impl TerminalSession {
    pub fn spawn(
        cols: usize,
        lines: usize,
        cell_width: u16,
        cell_height: u16,
        scrollback_lines: usize,
        shell: &str,
        working_dir: Option<PathBuf>,
        command: Option<&[String]>,
        extra_env: Vec<(String, String)>,
    ) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::unbounded();
        let proxy = EventProxy { tx };

        let term_config = TermConfig {
            scrolling_history: scrollback_lines,
            ..TermConfig::default()
        };

        let dims = TermDimensions {
            cols: cols.max(2),
            lines: lines.max(1),
        };

        let term = Term::new(term_config, &dims, proxy.clone());
        let term = Arc::new(FairMutex::new(term));

        let mut env: HashMap<String, String> = extra_env.into_iter().collect();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "LTerm".to_string());
        env.insert("TERM_PROGRAM_VERSION".to_string(), env!("CARGO_PKG_VERSION").to_string());

        let custom = command.and_then(|c| c.split_first());
        let (shell_cfg, integrated) = match custom {
            Some((prog, args)) => (Shell::new(prog.clone(), args.to_vec()), false),
            None => {
                let l = shell::prepare(shell, &mut env);
                (Shell::new(l.program, l.args), l.integrated)
            }
        };

        let pty_opts = PtyOptions {
            shell: Some(shell_cfg),
            working_directory: working_dir,
            drain_on_exit: true,
            env,
        };

        let window_size = WindowSize {
            num_lines: dims.lines as u16,
            num_cols: dims.cols as u16,
            cell_width: cell_width.max(1),
            cell_height: cell_height.max(1),
        };

        let pty = tty::new(&pty_opts, window_size, 0)?;
        let child_pid = pty.child().id();

        let pty = tee::TeePty::new(pty, proxy.tx.clone())?;
        let event_loop = EventLoop::new(term.clone(), proxy, pty, false, false)?;
        let sender: EventLoopSender = event_loop.channel();
        let notifier = Notifier(sender);
        let io_thread = event_loop.spawn();

        Ok(Self {
            term,
            integrated,
            notifier,
            child_pid,
            rx: RefCell::new(Some(rx)),
            _io_thread: Some(io_thread),
        })
    }

    pub fn take_receiver(&self) -> Option<UnboundedReceiver<TerminalEvent>> {
        self.rx.borrow_mut().take()
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.notifier.0.send(Msg::Input(Cow::Owned(bytes.to_vec())));
        }
    }

    pub fn resize(&self, cols: usize, lines: usize, cell_width: u16, cell_height: u16) {
        let cols = cols.max(2);
        let lines = lines.max(1);
        let size = WindowSize {
            num_lines: lines as u16,
            num_cols: cols as u16,
            cell_width: cell_width.max(1),
            cell_height: cell_height.max(1),
        };
        let _ = self.notifier.0.send(Msg::Resize(size));
        let dims = TermDimensions { cols, lines };
        let mut term = self.term.lock();
        term.resize(dims);
    }

    pub fn scroll_display(&self, delta_lines: i32) {
        let mut term = self.term.lock();
        term.scroll_display(alacritty_terminal::grid::Scroll::Delta(delta_lines));
    }

    pub fn start_selection(&self, point: Point, ty: SelectionType, side: Side) {
        let mut term = self.term.lock();
        term.selection = Some(Selection::new(ty, point, side));
    }

    pub fn update_selection(&self, point: Point, side: Side) {
        let mut term = self.term.lock();
        if let Some(sel) = term.selection.as_mut() {
            sel.update(point, side);
        }
    }

    pub fn clear_selection(&self) {
        let mut term = self.term.lock();
        term.selection = None;
    }

    pub fn selection_to_string(&self) -> Option<String> {
        let term = self.term.lock();
        term.selection_to_string()
    }

    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let start = Point::new(Line(-(term.history_size() as i32)), Column(0));
        let end = Point::new(Line(term.screen_lines() as i32 - 1), Column(term.columns().saturating_sub(1)));
        let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
        sel.update(end, Side::Right);
        term.selection = Some(sel);
    }

    pub fn current_working_dir(&self) -> Option<PathBuf> {
        let link = format!("/proc/{}/cwd", self.child_pid);
        std::fs::read_link(link).ok()
    }

    pub fn has_foreground_process(&self) -> bool {
        let stat_path = format!("/proc/{}/stat", self.child_pid);
        if let Ok(content) = std::fs::read_to_string(stat_path) {
            if let Some(rparen) = content.rfind(')') {
                let mut iter = content[rparen + 2..].split_whitespace();
                // field index 2 is pgrp, index 5 is tpgid
                if let (Some(pgrp_s), Some(tpgid_s)) = (iter.nth(2), iter.nth(2)) {
                    if let (Ok(pgrp), Ok(tpgid)) = (pgrp_s.parse::<i32>(), tpgid_s.parse::<i32>()) {
                        return tpgid > 0 && pgrp != tpgid;
                    }
                }
            }
        }
        false
    }

    pub fn update_scrollback(&self, lines: usize) {
        let mut term = self.term.lock();
        let mut cfg = TermConfig::default();
        cfg.scrolling_history = lines;
        term.set_options(cfg);
    }

    pub fn dump_scrollback_text(&self) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let screen = grid.screen_lines() as i32;
        let cols = grid.columns();
        let mut out = String::new();
        for line_idx in -history..screen {
            let line = Line(line_idx);
            let mut row = String::with_capacity(cols);
            for col in 0..cols {
                let c = grid[line][Column(col)].c;
                row.push(if c == '\0' { ' ' } else { c });
            }
            let trimmed = row.trim_end();
            out.push_str(trimmed);
            out.push('\n');
        }
        out.trim_end_matches('\n').to_string()
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

impl TerminalSession {
    /// PID procesu na pierwszym planie terminala.
    pub fn foreground_pid(&self) -> Option<i32> {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.child_pid)).ok()?;
        let rest = &stat[stat.rfind(')')? + 2..];
        rest.split_whitespace().nth(5)?.parse().ok().filter(|&p| p > 0)
    }

    pub fn columns(&self) -> usize {
        self.term.lock().columns()
    }
}
