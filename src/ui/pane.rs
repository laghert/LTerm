//! Jedno okienko: bloki poleceń, żywy terminal i pole poleceń.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, glib, pango};

use crate::extras;
use crate::input::{self, History};
use crate::terminal::capture;
use crate::terminal::osc::ShellEvent;
use crate::ui::terminal_view::TerminalView;

const MAX_BLOCKS: usize = 100;
/// Dłuższe wyjście zaczyna zwinięte.
const FOLD_LINES: usize = 40;
/// Tyle bloków z okienka trafia do zapisanej sesji.
const SAVED_BLOCKS: usize = 30;
/// Tyle czeka karta, zanim pokaże żywy terminal; szybkie polecenia nie migają.
const LIVE_DELAY: Duration = Duration::from_millis(150);

struct Running {
    cmd: String,
    cwd: PathBuf,
    since: Instant,
}

struct BlockEntry {
    widget: gtk4::Box,
    text: String,
    data: extras::Block,
}

/// Czego okienko chce od okna.
pub enum Request {
    AskAgent(PathBuf, String),
    Confirm { question: String, detail: String, yes: Box<dyn Fn()> },
    SaveSnippet(String),
    Open(String, PathBuf),
    /// Długie polecenie właśnie się skończyło.
    Finished { cmd: String, exit: i32, took: Duration },
}

struct State {
    running: Option<Running>,
    blocks: Vec<BlockEntry>,
    queued: Option<String>,
    history_pos: Option<usize>,
    draft: String,
    prompted: bool,
}

pub struct Pane {
    pub root: gtk4::Box,
    pub view: TerminalView,
    history: Rc<RefCell<History>>,
    state: RefCell<State>,
    scroller: gtk4::ScrolledWindow,
    list: gtk4::Box,
    pins: gtk4::Box,
    pins_scroll: gtk4::ScrolledWindow,
    ssh: gtk4::Label,
    bottom: gtk4::Stack,
    entry: gtk4::Entry,
    ghost: gtk4::Label,
    cwd_chip: gtk4::Label,
    branch_chip: gtk4::Label,
    running_label: gtk4::Label,
    serial: Cell<u64>,
    on_request: RefCell<Option<Box<dyn Fn(Request)>>>,
}

fn label(text: &str, classes: &[&str]) -> gtk4::Label {
    gtk4::Label::builder().label(text).xalign(0.0).css_classes(classes.to_vec()).build()
}

fn icon_button(icon: &str, tip: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .focus_on_click(false)
        .css_classes(["lt-icon"])
        .build()
}

impl Pane {
    pub fn new(view: TerminalView, history: Rc<RefCell<History>>) -> Rc<Self> {
        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        list.set_valign(gtk4::Align::End);
        let scroller = gtk4::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .css_classes(["lt-blocks"])
            .visible(false)
            .build();

        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&view.container));
        overlay.add_overlay(&scroller);
        overlay.set_vexpand(true);

        // Pole poleceń.
        let cwd_chip = label("", &["lt-chip"]);
        cwd_chip.set_ellipsize(pango::EllipsizeMode::Start);
        let branch_chip = label("", &["lt-chip", "lt-accent"]);
        let chips = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        chips.append(&cwd_chip);
        chips.append(&branch_chip);
        let hint = label("Tab: uzupełnij  ·  →: przyjmij podpowiedź  ·  ↑: historia", &["lt-dim"]);
        hint.set_hexpand(true);
        hint.set_xalign(1.0);
        hint.set_ellipsize(pango::EllipsizeMode::End);
        chips.append(&hint);

        let entry = gtk4::Entry::builder()
            .has_frame(false)
            .hexpand(true)
            .placeholder_text("Wpisz polecenie…")
            .css_classes(["lt-entry", "lt-mono"])
            .build();
        let ghost = label("", &["lt-ghost", "lt-mono"]);
        ghost.set_can_target(false);
        ghost.set_ellipsize(pango::EllipsizeMode::End);
        let field = gtk4::Overlay::new();
        field.set_child(Some(&entry));
        field.add_overlay(&ghost);
        field.set_hexpand(true);
        let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        line.append(&label("❯", &["lt-mono", "lt-accent"]));
        line.append(&field);

        let input_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        input_box.add_css_class("lt-input");
        input_box.append(&chips);
        input_box.append(&line);

        // Pasek działającego polecenia; ta sama wysokość co pole, więc terminal nie skacze.
        let running_label = label("", &["lt-mono"]);
        running_label.set_hexpand(true);
        running_label.set_ellipsize(pango::EllipsizeMode::End);
        let stop = gtk4::Button::builder()
            .label("Przerwij  Ctrl+C")
            .valign(gtk4::Align::Center)
            .focus_on_click(false)
            .css_classes(["lt-button"])
            .build();
        let running_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        running_box.add_css_class("lt-input");
        running_box.append(&label("●", &["lt-accent"]));
        running_box.append(&running_label);
        running_box.append(&stop);

        let bottom = gtk4::Stack::new();
        bottom.add_named(&input_box, Some("input"));
        bottom.add_named(&running_box, Some("running"));
        bottom.set_visible_child_name("running");
        bottom.set_visible(view.session.integrated);

        let pins = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let pins_scroll = gtk4::ScrolledWindow::builder()
            .child(&pins)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(220)
            .css_classes(["lt-blocks", "lt-pins"])
            .visible(false)
            .build();
        let ssh = label("", &["lt-ssh"]);
        ssh.set_visible(false);

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("lt-pane");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.append(&ssh);
        root.append(&pins_scroll);
        root.append(&overlay);
        root.append(&bottom);

        let pane = Rc::new(Self {
            root,
            view,
            history,
            state: RefCell::new(State {
                running: None,
                blocks: Vec::new(),
                queued: None,
                history_pos: None,
                draft: String::new(),
                prompted: false,
            }),
            scroller,
            list,
            pins,
            pins_scroll,
            ssh,
            bottom,
            entry,
            ghost,
            cwd_chip,
            branch_chip,
            running_label,
            serial: Cell::new(0),
            on_request: RefCell::new(None),
        });

        let w = Rc::downgrade(&pane);
        stop.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.view.session.write_bytes(b"\x03");
                p.view.focus();
            }
        });
        let w = Rc::downgrade(&pane);
        pane.view.set_on_shell(move |ev| {
            if let Some(p) = w.upgrade() {
                p.on_shell(ev);
            }
        });
        pane.setup_input();

        let w = Rc::downgrade(&pane);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(p) = w.upgrade() else { return glib::ControlFlow::Break };
            p.tick();
            glib::ControlFlow::Continue
        });
        pane
    }

    pub fn set_on_request(&self, f: impl Fn(Request) + 'static) {
        *self.on_request.borrow_mut() = Some(Box::new(f));
    }

    fn request(&self, r: Request) {
        if let Some(f) = self.on_request.borrow().as_ref() {
            f(r);
        }
    }

    /// Wpisuje tekst do pola poleceń, bez uruchamiania.
    pub fn insert(&self, text: &str) {
        if self.idle() {
            self.set_text(text);
            self.entry.grab_focus_without_selecting();
        } else {
            self.view.session.write_bytes(text.replace(['\n', '\r'], " ").as_bytes());
            self.view.focus();
        }
    }

    /// Pasek nad okienkiem, gdy działa w nim `ssh`.
    pub fn show_ssh(&self, host: Option<(&str, &str)>) {
        match host {
            Some((host, color)) => {
                self.ssh.set_markup(&format!(
                    "<span background='{}' foreground='#101014' weight='bold'>  SSH: {}  </span>",
                    glib::markup_escape_text(color),
                    glib::markup_escape_text(host)
                ));
                self.ssh.set_visible(true);
            }
            None => self.ssh.set_visible(false),
        }
    }

    /// Bloki do zapisania w sesji: przypięte i ostatnie.
    pub fn saved_blocks(&self) -> Vec<extras::Block> {
        let st = self.state.borrow();
        let skip = st.blocks.len().saturating_sub(SAVED_BLOCKS);
        st.blocks
            .iter()
            .enumerate()
            .filter(|(i, b)| *i >= skip || b.data.pinned)
            .map(|(_, b)| b.data.clone())
            .collect()
    }

    pub fn restore_blocks(self: &Rc<Self>, blocks: Vec<extras::Block>) {
        for data in blocks {
            self.push_block(data);
        }
    }

    pub fn cwd(&self) -> PathBuf {
        self.view.session.current_working_dir().unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Czy widać bloki i pole poleceń (a nie żywy terminal).
    fn idle(&self) -> bool {
        self.scroller.is_visible()
    }

    pub fn focus(&self) {
        if self.idle() {
            self.entry.grab_focus_without_selecting();
        } else {
            self.view.focus();
        }
    }

    pub fn has_focus(&self) -> bool {
        self.root.focus_child().is_some()
    }

    /// Polecenie do uruchomienia, gdy powłoka będzie gotowa.
    pub fn queue(&self, cmd: String) {
        self.state.borrow_mut().queued = Some(cmd);
    }

    /// Krótki opis do paska bocznego i czy ostatnie polecenie zawiodło.
    pub fn summary(&self) -> (String, bool) {
        let st = self.state.borrow();
        if let Some(r) = st.running.as_ref().filter(|r| !r.cmd.is_empty()) {
            return (r.cmd.clone(), false);
        }
        match st.blocks.last() {
            Some(b) if b.widget.has_css_class("lt-failed") => {
                (format!("{} · błąd", b.text.lines().next().unwrap_or_default()), true)
            }
            _ => (input::short_path(&self.cwd()), false),
        }
    }

    fn show_live(&self) {
        let had = self.has_focus();
        self.scroller.set_visible(false);
        self.pins_scroll.set_visible(false);
        self.bottom.set_visible_child_name("running");
        if had {
            self.view.focus();
        }
    }

    fn show_idle(&self) {
        let had = self.has_focus();
        self.scroller.set_visible(true);
        self.pins_scroll.set_visible(self.pins.first_child().is_some());
        self.bottom.set_visible_child_name("input");
        let cwd = self.cwd();
        self.cwd_chip.set_label(&input::short_path(&cwd));
        match input::git_branch(&cwd) {
            Some(b) => {
                self.branch_chip.set_label(&format!("⎇ {b}"));
                self.branch_chip.set_visible(true);
            }
            None => self.branch_chip.set_visible(false),
        }
        if had {
            self.entry.grab_focus_without_selecting();
        }
        self.scroll_to_end();
    }

    fn scroll_to_end(&self) {
        let adj = self.scroller.vadjustment();
        // Po ułożeniu nowego bloku.
        glib::timeout_add_local_once(Duration::from_millis(30), move || adj.set_value(adj.upper()));
    }

    fn tick(&self) {
        let st = self.state.borrow();
        if let Some(r) = &st.running {
            let name = r.cmd.lines().next().unwrap_or("polecenie");
            self.running_label.set_label(&format!("{name}   {}", input::duration(r.since.elapsed())));
        }
    }

    fn on_shell(self: &Rc<Self>, ev: ShellEvent) {
        match ev {
            ShellEvent::Start => {
                let cwd = self.cwd();
                let mut st = self.state.borrow_mut();
                let running = st.running.get_or_insert(Running { cmd: String::new(), cwd, since: Instant::now() });
                running.since = Instant::now();
            }
            ShellEvent::End { exit, output, truncated } => {
                let running = self.state.borrow_mut().running.take();
                if let Some(r) = running {
                    self.add_block(r, exit, &output, truncated);
                }
            }
            ShellEvent::Prompt => {
                self.serial.set(self.serial.get() + 1);
                let (queued, first) = {
                    let mut st = self.state.borrow_mut();
                    st.running = None;
                    (st.queued.take(), !std::mem::replace(&mut st.prompted, true))
                };
                self.show_idle();
                if first && self.view.gl_area.has_focus() {
                    self.entry.grab_focus_without_selecting();
                }
                if let Some(cmd) = queued {
                    self.submit(&cmd);
                }
            }
        }
    }

    /// Jak `submit`, ale o groźne polecenie najpierw pyta.
    fn submit_checked(self: &Rc<Self>, cmd: &str) {
        let reason = extras::dangerous(cmd)
            .or_else(|| cmd.trim().contains('\n').then_some("to kilka poleceń naraz"));
        let Some(reason) = reason else {
            self.set_text("");
            self.submit(cmd);
            return;
        };
        let (w, owned) = (Rc::downgrade(self), cmd.to_string());
        self.request(Request::Confirm {
            question: format!("Uruchomić? To polecenie {reason}."),
            detail: cmd.to_string(),
            yes: Box::new(move || {
                if let Some(p) = w.upgrade() {
                    p.set_text("");
                    p.submit(&owned);
                }
            }),
        });
    }

    pub fn submit(self: &Rc<Self>, cmd: &str) {
        if cmd.trim() == "clear" {
            self.clear_blocks();
            return;
        }
        self.history.borrow_mut().push(cmd);
        if cmd.trim().is_empty() {
            return;
        }
        {
            let cwd = self.cwd();
            let mut st = self.state.borrow_mut();
            st.history_pos = None;
            st.running = Some(Running { cmd: cmd.to_string(), cwd, since: Instant::now() });
        }
        let bracketed = self
            .view
            .session
            .term
            .lock()
            .mode()
            .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
        let mut bytes = Vec::new();
        if bracketed {
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(cmd.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
        } else {
            bytes.extend_from_slice(cmd.as_bytes());
        }
        bytes.push(b'\r');
        self.view.session.write_bytes(&bytes);
        self.tick();

        let serial = self.serial.get() + 1;
        self.serial.set(serial);
        let w = Rc::downgrade(self);
        glib::timeout_add_local_once(LIVE_DELAY, move || {
            if let Some(p) = w.upgrade() {
                // Numer się nie zmienił, więc prompt jeszcze nie wrócił.
                if p.serial.get() == serial {
                    p.show_live();
                }
            }
        });
    }

    fn add_block(self: &Rc<Self>, r: Running, exit: i32, output: &[u8], truncated: bool) {
        let theme = self.view.theme();
        let out = capture::render(output, self.view.session.columns(), &theme);
        let failed = exit != 0;
        let took = r.since.elapsed();
        let branch = input::git_branch(&r.cwd);

        let mut meta = input::short_path(&r.cwd);
        if let Some(b) = &branch {
            meta.push_str(&format!("  ⎇ {b}"));
        }
        meta.push_str(&format!("  ·  {}", input::duration(took)));
        if failed {
            meta.push_str(&format!("  ·  kod {exit}"));
        }
        if truncated || out.cut {
            meta.push_str("  ·  pokazana końcówka");
        }
        extras::append_log(&extras::LogEntry {
            time: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            cmd: r.cmd.clone(),
            cwd: r.cwd.display().to_string(),
            branch: branch.unwrap_or_default(),
            exit,
        });
        if took.as_secs() >= extras::LONG_COMMAND_SECS {
            self.request(Request::Finished { cmd: r.cmd.clone(), exit, took });
        }
        self.push_block(extras::Block {
            cmd: r.cmd,
            cwd: r.cwd,
            meta,
            plain: out.plain,
            markup: out.markup,
            failed,
            pinned: false,
        });
    }

    fn push_block(self: &Rc<Self>, data: extras::Block) {
        let block = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        block.add_css_class("lt-block");
        if data.failed {
            block.add_css_class("lt-failed");
        }
        let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let meta_label = label(&data.meta, &["lt-dim"]);
        meta_label.set_hexpand(true);
        meta_label.set_ellipsize(pango::EllipsizeMode::Middle);
        head.append(&meta_label);

        if data.failed && crate::agents::installed().is_some() {
            let ask = gtk4::Button::builder()
                .label("✦ Zapytaj agenta")
                .focus_on_click(false)
                .css_classes(["lt-button", "lt-ask"])
                .build();
            let lines: Vec<&str> = data.plain.lines().collect();
            let tail = lines[lines.len().saturating_sub(40)..].join("\n");
            let prompt = format!(
                "Polecenie `{}` zakończyło się błędem ({}). Wyjaśnij go i zaproponuj poprawkę. Wyjście:\n{tail}",
                data.cmd, data.meta
            );
            let (cwd, w) = (data.cwd.clone(), Rc::downgrade(self));
            ask.connect_clicked(move |_| {
                if let Some(p) = w.upgrade() {
                    p.request(Request::AskAgent(cwd.clone(), prompt.clone()));
                }
            });
            head.append(&ask);
        }

        let output = (!data.plain.is_empty()).then(|| {
            let o = gtk4::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::Char)
                .selectable(true)
                .css_classes(["lt-mono"])
                .build();
            let colored = extras::linkify(&data.markup, &data.cwd);
            o.set_markup(&colored);
            let (w, cwd) = (Rc::downgrade(self), data.cwd.clone());
            o.connect_activate_link(move |_, uri| {
                if let Some(p) = w.upgrade() {
                    p.request(Request::Open(uri.to_string(), cwd.clone()));
                }
                glib::Propagation::Stop
            });
            (o, colored)
        });

        let toggle = |icon: &str, tip: &str| {
            gtk4::ToggleButton::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .focus_on_click(false)
                .css_classes(["lt-icon"])
                .build()
        };
        let fold = toggle("pan-up-symbolic", "Zwiń wyjście");
        let find = toggle("edit-find-symbolic", "Filtruj wiersze");
        let pin = toggle("view-pin-symbolic", "Przypnij na górze");
        let save = icon_button("document-save-symbolic", "Zapisz jako snippet");
        let copy_cmd = icon_button("edit-copy-symbolic", "Kopiuj polecenie");
        let copy_out = icon_button("edit-paste-symbolic", "Kopiuj wyjście");
        let rerun = icon_button("view-refresh-symbolic", "Uruchom ponownie");
        for (button, text) in [(&copy_cmd, data.cmd.clone()), (&copy_out, data.plain.clone())] {
            button.connect_clicked(move |b| b.clipboard().set_text(&text));
        }
        let (w, cmd) = (Rc::downgrade(self), data.cmd.clone());
        rerun.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                if p.state.borrow().running.is_none() {
                    p.submit_checked(&cmd);
                }
            }
        });
        let (w, cmd) = (Rc::downgrade(self), data.cmd.clone());
        save.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.request(Request::SaveSnippet(cmd.clone()));
            }
        });
        if output.is_some() {
            head.append(&fold);
            head.append(&find);
        }
        for b in [pin.upcast_ref::<gtk4::Widget>(), save.upcast_ref(), copy_cmd.upcast_ref(), copy_out.upcast_ref(), rerun.upcast_ref()] {
            head.append(b);
        }
        block.append(&head);

        if !data.cmd.is_empty() {
            let c = label(&data.cmd, &["lt-mono", "lt-cmd"]);
            c.set_wrap(true);
            c.set_wrap_mode(pango::WrapMode::WordChar);
            c.set_selectable(true);
            block.append(&c);
        }
        if let Some((o, colored)) = output {
            let query = gtk4::SearchEntry::builder()
                .placeholder_text("Pokaż tylko wiersze z…")
                .visible(false)
                .build();
            block.append(&query);
            block.append(&o);
            let count = data.plain.lines().count();
            let hidden = label(&format!("Wyjście zwinięte, wierszy: {count}"), &["lt-dim"]);
            hidden.set_visible(false);
            block.append(&hidden);

            let (body, note) = (o.clone(), hidden.clone());
            fold.connect_toggled(move |b| {
                body.set_visible(!b.is_active());
                note.set_visible(b.is_active());
            });
            fold.set_active(count > FOLD_LINES);

            let (body, plain, fold2) = (o, data.plain.clone(), fold.clone());
            query.connect_search_changed(move |q| {
                let q = q.text().to_lowercase();
                if q.is_empty() {
                    body.set_markup(&colored);
                    return;
                }
                fold2.set_active(false);
                let lines: Vec<&str> = plain.lines().filter(|l| l.to_lowercase().contains(&q)).collect();
                body.set_text(&if lines.is_empty() { "brak pasujących wierszy".to_string() } else { lines.join("\n") });
            });
            let q = query.clone();
            find.connect_toggled(move |b| {
                q.set_visible(b.is_active());
                if b.is_active() {
                    q.grab_focus();
                } else {
                    q.set_text("");
                }
            });
        }

        let (w, widget) = (Rc::downgrade(self), block.clone());
        pin.connect_toggled(move |b| {
            if let Some(p) = w.upgrade() {
                p.set_pinned(&widget, b.is_active());
            }
        });

        let pinned = data.pinned;
        self.list.append(&block);
        calcite::motion::fade_in(&block);
        {
            let mut st = self.state.borrow_mut();
            let text = format!("{}\n{}", data.cmd, data.plain);
            st.blocks.push(BlockEntry { widget: block, text, data });
            // przypiętych nie wyrzucamy
            if st.blocks.len() > MAX_BLOCKS
                && let Some(i) = st.blocks.iter().position(|b| !b.data.pinned)
            {
                let old = st.blocks.remove(i);
                self.list.remove(&old.widget);
            }
        }
        pin.set_active(pinned);
    }

    fn set_pinned(&self, widget: &gtk4::Box, pinned: bool) {
        let mut st = self.state.borrow_mut();
        let Some(i) = st.blocks.iter().position(|b| &b.widget == widget) else { return };
        st.blocks[i].data.pinned = pinned;
        if let Some(parent) = widget.parent().and_downcast::<gtk4::Box>() {
            parent.remove(widget);
        }
        if pinned {
            self.pins.append(widget);
        } else {
            // wraca na swoje miejsce: za ostatnim wcześniejszym nieprzypiętym
            let before = st.blocks[..i].iter().rev().find(|b| !b.data.pinned).map(|b| b.widget.clone());
            self.list.insert_child_after(widget, before.as_ref());
        }
        self.pins_scroll.set_visible(st.blocks.iter().any(|b| b.data.pinned));
    }

    /// Czyści bloki; przypięte zostają.
    pub fn clear_blocks(&self) {
        self.state.borrow_mut().blocks.retain(|b| {
            if !b.data.pinned {
                self.list.remove(&b.widget);
            }
            b.data.pinned
        });
    }

    /// Szukanie w blokach: zostają te z pasującym tekstem. Zwraca ich liczbę.
    pub fn filter(&self, query: &str) -> usize {
        let q = query.to_lowercase();
        let st = self.state.borrow();
        let mut n = 0;
        for b in &st.blocks {
            let hit = q.is_empty() || b.text.to_lowercase().contains(&q);
            b.widget.set_visible(hit);
            n += usize::from(hit);
        }
        n
    }

    pub fn showing_blocks(&self) -> bool {
        self.idle()
    }

    fn update_ghost(&self) {
        let text = self.entry.text();
        let history = self.history.borrow();
        match history.suggest(&text) {
            Some(full) if self.entry.position() as usize == text.chars().count() => {
                self.ghost.set_markup(&format!(
                    "<span alpha='1'>{}</span>{}",
                    glib::markup_escape_text(&text),
                    glib::markup_escape_text(&full[text.len()..])
                ));
            }
            _ => self.ghost.set_label(""),
        }
    }

    fn set_text(&self, text: &str) {
        self.entry.set_text(text);
        self.entry.set_position(-1);
        self.update_ghost();
    }

    fn history_step(&self, older: bool) {
        let history = self.history.borrow();
        let items = history.items();
        let text = {
            let mut st = self.state.borrow_mut();
            let pos = match (st.history_pos, older) {
                (None, true) if !items.is_empty() => {
                    st.draft = self.entry.text().to_string();
                    Some(items.len() - 1)
                }
                (Some(p), true) => Some(p.saturating_sub(1)),
                (Some(p), false) if p + 1 < items.len() => Some(p + 1),
                (Some(_), false) => None,
                (None, _) => return,
            };
            st.history_pos = pos;
            pos.map_or_else(|| st.draft.clone(), |p| items[p].clone())
        };
        drop(history);
        self.set_text(&text);
    }

    fn setup_input(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.entry.connect_activate(move |e| {
            if let Some(p) = w.upgrade() {
                let cmd = e.text().to_string();
                p.submit_checked(&cmd);
            }
        });
        let w = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(p) = w.upgrade() {
                p.update_ghost();
            }
        });

        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(p) = w.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            let at_end = p.entry.position() as usize == p.entry.text().chars().count();
            match key {
                gdk::Key::Up => p.history_step(true),
                gdk::Key::Down => p.history_step(false),
                gdk::Key::Tab if !ctrl && !shift => {
                    let text = p.entry.text().to_string();
                    let done = input::complete_path(&text, &p.cwd())
                        .or_else(|| p.history.borrow().suggest(&text).map(str::to_string));
                    if let Some(t) = done {
                        p.set_text(&t);
                    }
                }
                gdk::Key::Right if at_end && !ctrl && !shift => {
                    let full = p.history.borrow().suggest(&p.entry.text()).map(str::to_string);
                    match full {
                        Some(t) => p.set_text(&t),
                        None => return glib::Propagation::Proceed,
                    }
                }
                gdk::Key::c if ctrl && !shift && p.entry.selection_bounds().is_none() => p.set_text(""),
                gdk::Key::d if ctrl && !shift && p.entry.text().is_empty() => {
                    p.view.session.write_bytes(b"\x04")
                }
                gdk::Key::l if ctrl && !shift => p.clear_blocks(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.entry.add_controller(keys);

        // Pisanie po kliknięciu w blok wraca do pola poleceń.
        let type_keys = gtk4::EventControllerKey::new();
        let w = Rc::downgrade(self);
        type_keys.connect_key_pressed(move |ctl, key, _, mods| {
            let Some(p) = w.upgrade() else { return glib::Propagation::Proceed };
            let modified = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
            let inside_entry = p.entry.focus_child().is_some() || p.entry.has_focus();
            match key.to_unicode() {
                Some(c) if p.idle() && !modified && !inside_entry && !c.is_control() => {
                    p.entry.grab_focus_without_selecting();
                    let mut text = p.entry.text().to_string();
                    text.push(c);
                    p.set_text(&text);
                    let _ = ctl;
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.root.add_controller(type_keys);
    }
}
