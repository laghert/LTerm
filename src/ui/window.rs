//! Okno: pasek kart po lewej, nagłówek, szukanie i obszar kart z podziałami.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, pango};

use crate::agents;
use crate::ask::{self, Answer};
use crate::config::Config;
use crate::extras::{self, Layout};
use crate::input::{self, History};
use crate::themes::Theme;
use crate::ui::pane::{Pane, Request};
use crate::ui::sheet::{Sheets, card};
use crate::ui::sidebar::{self, Status};
use crate::ui::terminal_view::TerminalView;
use crate::ui::{dialogs, palette, preferences, style};

#[derive(Clone)]
pub struct LaunchOptions {
    pub working_dir: Option<PathBuf>,
    pub command: Option<Vec<String>>,
    pub title: Option<String>,
    pub dropdown: bool,
}

struct Tab {
    id: u32,
    root: gtk4::Box,
    panes: Vec<(u32, Rc<Pane>)>,
    active: u32,
    title: String,
    agent: Option<&'static str>,
    /// Agent skończył, a karta nie była oglądana.
    done: bool,
}

impl Tab {
    fn pane(&self) -> Option<&Rc<Pane>> {
        self.panes.iter().find(|p| p.0 == self.active).or(self.panes.first()).map(|p| &p.1)
    }
}

pub struct LTermWindow {
    pub window: gtk4::ApplicationWindow,
    app: gtk4::Application,
    config: Rc<RefCell<Config>>,
    history: Rc<RefCell<History>>,
    tabs: RefCell<Vec<Tab>>,
    selected: Cell<u32>,
    next_id: Cell<u32>,
    css: gtk4::CssProvider,
    stack: gtk4::Stack,
    sidebar: gtk4::Box,
    tab_list: gtk4::Box,
    shown: RefCell<Vec<sidebar::Item>>,
    header_controls: gtk4::WindowControls,
    header_title: gtk4::Label,
    search: gtk4::Revealer,
    search_entry: gtk4::SearchEntry,
    search_count: gtk4::Label,
    sheets: Sheets,
}

fn icon_button(icon: &str, tip: &str, action: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .action_name(action)
        .focus_on_click(false)
        .css_classes(["lt-icon"])
        .build()
}

fn controls() -> gtk4::WindowControls {
    let c = gtk4::WindowControls::new(gtk4::PackType::Start);
    c.set_decoration_layout(Some("close,minimize,maximize:"));
    c.set_valign(gtk4::Align::Center);
    c
}

/// Nazwa, klawisze (puste = brak) i akcja okna.
const ACTIONS: &[(&str, &[&str], &str)] = &[
    ("Nowa karta", &["<Ctrl><Shift>t"], "new-tab"),
    ("Zamknij kartę", &["<Ctrl><Shift>w"], "close-tab"),
    ("Nowe okno", &["<Ctrl><Shift>n"], "new-window"),
    ("Podziel w prawo", &["<Ctrl><Shift>d"], "split-horizontal"),
    ("Podziel w dół", &["<Ctrl><Shift>e"], "split-vertical"),
    ("Zamknij okienko", &["<Ctrl><Shift>x"], "close-pane"),
    ("Następne okienko", &["<Ctrl><Shift>o"], "cycle-pane"),
    ("Następna karta", &["<Ctrl>Tab"], "next-tab"),
    ("Poprzednia karta", &["<Ctrl><Shift>Tab", "<Ctrl><Shift>ISO_Left_Tab"], "prev-tab"),
    ("Pokaż lub ukryj pasek kart", &["<Ctrl><Shift>b"], "toggle-sidebar"),
    ("Szukaj", &["<Ctrl><Shift>f"], "search"),
    ("Wyczyść bloki", &["<Ctrl><Shift>k"], "clear-blocks"),
    ("Zapisz historię terminala…", &["<Ctrl><Shift>s"], "save-scrollback"),
    ("Historia poleceń…", &["<Ctrl><Shift>h"], "history"),
    ("Zmiany w repozytorium…", &["<Ctrl><Shift>g"], "git-changes"),
    ("Paleta poleceń", &["<Ctrl><Shift>p"], "command-palette"),
    ("Ustawienia", &["<Ctrl>comma"], "preferences"),
    ("Powiększ", &["<Ctrl>plus", "<Ctrl>equal", "<Ctrl>KP_Add"], "zoom-in"),
    ("Pomniejsz", &["<Ctrl>minus", "<Ctrl>KP_Subtract"], "zoom-out"),
    ("Domyślny rozmiar", &["<Ctrl>0", "<Ctrl>KP_0"], "zoom-reset"),
    ("Pełny ekran", &["F11"], "fullscreen"),
];

impl LTermWindow {
    pub fn new(app: &gtk4::Application, config: Rc<RefCell<Config>>, opts: LaunchOptions) -> Rc<Self> {
        let cfg = config.borrow().clone();
        let (w, h) = if opts.dropdown { (1160, 420) } else { (cfg.window_width.max(900), cfg.window_height.max(560)) };
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title(opts.title.as_deref().unwrap_or("LTerm"))
            .default_width(w)
            .default_height(h)
            .decorated(!opts.dropdown)
            .css_classes(["lterm"])
            .build();
        // Pusty pasek tytułu: dekoracje po stronie klienta, kropki rysujemy sami.
        let none = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        none.add_css_class("lt-titlebar-none");
        none.set_visible(false);
        window.set_titlebar(Some(&none));

        let display = gdk::Display::default().expect("display");
        calcite::style::install(&display);
        let css = gtk4::CssProvider::new();
        gtk4::style_context_add_provider_for_display(&display, &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
        if let Some(s) = gtk4::Settings::default() {
            s.set_property("gtk-application-prefer-dark-theme", cfg.active_theme().is_dark);
        }

        // Pasek boczny.
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        top.append(&controls());
        let name = gtk4::Label::builder().label("LTerm").xalign(0.0).hexpand(true).margin_start(8).css_classes(["heading"]).build();
        top.append(&name);
        top.append(&icon_button("view-dual-symbolic", "Podziel w prawo (Ctrl+Shift+D)", "win.split-horizontal"));
        top.append(&icon_button("list-add-symbolic", "Nowa karta (Ctrl+Shift+T)", "win.new-tab"));
        let tab_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let tab_scroll = gtk4::ScrolledWindow::builder()
            .child(&tab_list)
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        let find = gtk4::Button::builder().label("Paleta poleceń   Ctrl+Shift+P").action_name("win.command-palette").focus_on_click(false).css_classes(["lt-button"]).build();
        let prefs = gtk4::Button::builder().label("Ustawienia").action_name("win.preferences").focus_on_click(false).css_classes(["lt-button"]).build();
        let side = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        side.add_css_class("lt-sidebar");
        side.set_hexpand(false);
        side.append(&gtk4::WindowHandle::builder().child(&top).build());
        side.append(&find);
        side.append(&tab_scroll);
        side.append(&prefs);

        // Nagłówek.
        let header_controls = controls();
        header_controls.set_visible(false);
        let header_title = gtk4::Label::builder().xalign(0.0).hexpand(true).ellipsize(pango::EllipsizeMode::Start).css_classes(["lt-dim"]).build();
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("lt-header");
        header.append(&header_controls);
        header.append(&icon_button("sidebar-show-symbolic", "Pasek kart (Ctrl+Shift+B)", "win.toggle-sidebar"));
        header.append(&header_title);
        header.append(&icon_button("system-search-symbolic", "Szukaj (Ctrl+Shift+F)", "win.search"));

        let search_entry = gtk4::SearchEntry::builder().placeholder_text("Szukaj w blokach i terminalu…").hexpand(true).build();
        let search_count = gtk4::Label::builder().css_classes(["lt-dim"]).build();
        let search_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        search_box.add_css_class("lt-header");
        search_box.append(&search_entry);
        search_box.append(&search_count);
        let search = gtk4::Revealer::builder().child(&search_box).build();

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(true);
        let main = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        main.append(&gtk4::WindowHandle::builder().child(&header).build());
        main.append(&search);
        main.append(&stack);

        let body = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        body.append(&side);
        body.append(&main);

        let sheets = Sheets::new();
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&body));
        overlay.add_overlay(&sheets.layer);
        window.set_child(Some(&overlay));

        let win = Rc::new(Self {
            window,
            app: app.clone(),
            config,
            history: Rc::new(RefCell::new(History::load())),
            tabs: RefCell::new(Vec::new()),
            selected: Cell::new(0),
            next_id: Cell::new(1),
            css,
            stack,
            sidebar: side,
            tab_list,
            shown: RefCell::new(Vec::new()),
            header_controls,
            header_title,
            search,
            search_entry,
            search_count,
            sheets,
        });
        if opts.dropdown {
            win.toggle_sidebar();
        }
        win.apply();
        win.setup_actions();
        win.setup_search();
        let w = Rc::downgrade(&win);
        win.sheets.set_on_close(move || {
            if let Some(w) = w.upgrade() {
                w.focus_active();
            }
        });

        let restored = if cfg.restore_session && opts.command.is_none() && opts.working_dir.is_none() {
            extras::load_session()
        } else {
            Vec::new()
        };
        if restored.is_empty() {
            win.add_tab(opts.working_dir, opts.command);
        } else {
            for layout in restored {
                win.restore_tab(layout);
            }
        }

        let w = Rc::downgrade(&win);
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(w) = w.upgrade() else { return glib::ControlFlow::Break };
            w.refresh();
            glib::ControlFlow::Continue
        });

        // Zapis rozmiaru i sesji; okno trzyma przy życiu własny stan.
        let keep = RefCell::new(Some(win.clone()));
        let dropdown = opts.dropdown;
        win.window.connect_close_request(move |_| {
            if let Some(win) = keep.borrow_mut().take() {
                if !dropdown && !win.window.is_maximized() {
                    let mut cfg = win.config.borrow_mut();
                    cfg.window_width = win.window.width();
                    cfg.window_height = win.window.height();
                    let _ = cfg.save();
                }
                win.save_session();
                win.tabs.borrow_mut().clear();
            }
            glib::Propagation::Proceed
        });
        win
    }

    fn alloc_id(&self) -> u32 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    fn active_pane(&self) -> Option<Rc<Pane>> {
        let id = self.selected.get();
        self.tabs.borrow().iter().find(|t| t.id == id)?.pane().cloned()
    }

    fn focus_active(&self) {
        if let Some(p) = self.active_pane() {
            p.focus();
        }
    }

    fn create_pane(
        self: &Rc<Self>,
        tab_id: u32,
        cwd: Option<PathBuf>,
        command: Option<Vec<String>>,
        theme: Option<String>,
    ) -> Option<(u32, Rc<Pane>)> {
        let view = match TerminalView::new_with_theme(self.config.clone(), cwd, command, theme) {
            Ok(v) => v,
            Err(e) => {
                log::error!("Nie udało się uruchomić terminala: {e}");
                return None;
            }
        };
        let id = self.alloc_id();
        let pane = Pane::new(view, self.history.clone());

        let w = Rc::downgrade(self);
        pane.view.set_on_focused(move || {
            if let Some(w) = w.upgrade() {
                if let Ok(mut tabs) = w.tabs.try_borrow_mut() {
                    if let Some(t) = tabs.iter_mut().find(|t| t.id == tab_id) {
                        t.active = id;
                    }
                }
            }
        });
        let w = Rc::downgrade(self);
        pane.view.set_on_title_changed(move |title| {
            if let Some(w) = w.upgrade() {
                if let Some(t) = w.tabs.borrow_mut().iter_mut().find(|t| t.id == tab_id) {
                    t.title = title.to_string();
                }
            }
        });
        let w = Rc::downgrade(self);
        let integrated = pane.view.session.integrated;
        pane.view.set_on_command_done(move || {
            if let Some(w) = w.upgrade() {
                // przy blokach powiadamiamy po nich, z nazwą polecenia
                if !integrated && !w.window.is_active() {
                    let n = gio::Notification::new("Polecenie zakończone");
                    w.app.send_notification(Some("lterm-done"), &n);
                }
            }
        });
        let w = Rc::downgrade(self);
        pane.view.set_on_risky_paste(move |text, reason, send| {
            if let Some(w) = w.upgrade() {
                let focus = w.clone();
                dialogs::confirm(&w.sheets, &format!("Wkleić? Uwaga: {reason}."), &text, "Wklej", move || {
                    send();
                    focus.focus_active();
                });
            }
        });
        let w = Rc::downgrade(self);
        pane.view.set_on_exit(move || {
            if let Some(w) = w.upgrade() {
                w.close_pane(tab_id, id);
            }
        });
        let w = Rc::downgrade(self);
        pane.set_on_request(move |request| {
            if let Some(w) = w.upgrade() {
                w.handle(tab_id, request);
            }
        });
        Some((id, pane))
    }

    fn handle(self: &Rc<Self>, tab_id: u32, request: Request) {
        match request {
            Request::AskAgent(cwd, prompt) => {
                let Some(agent) = agents::installed() else { return };
                self.add_tab(Some(cwd), None);
                if let Some(p) = self.active_pane() {
                    let quoted = format!("'{}'", prompt.replace('\'', "'\\''"));
                    if p.view.session.integrated {
                        p.queue(format!("{agent} {quoted}"));
                    }
                }
            }
            Request::Confirm { question, detail, yes } => {
                let w = Rc::downgrade(self);
                dialogs::confirm(&self.sheets, &question, &detail, "Uruchom", move || {
                    yes();
                    if let Some(w) = w.upgrade() {
                        w.focus_active();
                    }
                });
            }
            Request::SaveSnippet(cmd) => dialogs::save_snippet(&self.sheets, cmd),
            Request::Open(target, cwd) => {
                let editor = self.config.borrow().editor_command.clone();
                crate::ui::terminal_view::open_link(&target, Some(&cwd), &editor);
            }
            Request::Finished { cmd, exit, took } => {
                let seen = self.window.is_active() && self.selected.get() == tab_id;
                if !seen && self.config.borrow().notify_command_done {
                    let title = if exit == 0 { "Polecenie zakończone" } else { "Polecenie zakończone błędem" };
                    let n = gio::Notification::new(title);
                    let first: String = cmd.lines().next().unwrap_or_default().chars().take(80).collect();
                    n.set_body(Some(&format!("{first} · {}", input::duration(took))));
                    self.app.send_notification(Some("lterm-done"), &n);
                }
            }
        }
    }

    fn layout(&self, widget: &gtk4::Widget, tab: &Tab) -> Option<Layout> {
        if let Some(paned) = widget.downcast_ref::<gtk4::Paned>() {
            let a = self.layout(&paned.start_child()?, tab)?;
            let b = self.layout(&paned.end_child()?, tab)?;
            let vertical = paned.orientation() == gtk4::Orientation::Vertical;
            return Some(Layout::Split { vertical, a: Box::new(a), b: Box::new(b) });
        }
        let pane = &tab.panes.iter().find(|p| p.1.root.upcast_ref::<gtk4::Widget>() == widget)?.1;
        let blocks = if self.config.borrow().restore_session { pane.saved_blocks() } else { Vec::new() };
        Some(Layout::Pane { cwd: pane.cwd(), blocks })
    }

    fn save_session(&self) {
        let tabs: Vec<Layout> = self
            .tabs
            .borrow()
            .iter()
            .filter_map(|t| self.layout(&t.root.first_child()?, t))
            .collect();
        extras::save_session(&tabs);
    }

    fn restore_tab(self: &Rc<Self>, layout: Layout) {
        let dir = |p: &std::path::Path| p.is_dir().then(|| p.to_path_buf());
        self.add_tab(dir(layout.first_cwd()), None);
        if let Some(pane) = self.active_pane() {
            self.restore_layout(layout, pane);
        }
    }

    fn restore_layout(self: &Rc<Self>, layout: Layout, pane: Rc<Pane>) {
        match layout {
            Layout::Pane { blocks, .. } => pane.restore_blocks(blocks),
            Layout::Split { vertical, a, b } => {
                let orientation = if vertical { gtk4::Orientation::Vertical } else { gtk4::Orientation::Horizontal };
                let cwd = b.first_cwd().to_path_buf();
                let cwd = if cwd.is_dir() { cwd } else { pane.cwd() };
                let other = self.split_pane(&pane, orientation, cwd);
                self.restore_layout(*a, pane);
                if let Some(other) = other {
                    self.restore_layout(*b, other);
                }
            }
        }
    }

    pub fn add_tab(self: &Rc<Self>, cwd: Option<PathBuf>, command: Option<Vec<String>>) {
        self.add_tab_with_theme(cwd, command, None);
    }

    fn add_tab_with_theme(self: &Rc<Self>, cwd: Option<PathBuf>, command: Option<Vec<String>>, theme: Option<String>) {
        let cwd = cwd.or_else(|| self.active_pane().map(|p| p.cwd()));
        let tab_id = self.alloc_id();
        let Some((pane_id, pane)) = self.create_pane(tab_id, cwd, command, theme) else { return };
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.append(&pane.root);
        self.stack.add_child(&root);
        self.tabs.borrow_mut().push(Tab {
            id: tab_id,
            root,
            panes: vec![(pane_id, pane)],
            active: pane_id,
            title: String::new(),
            agent: None,
            done: false,
        });
        self.select(tab_id);
    }

    fn select(self: &Rc<Self>, id: u32) {
        let root = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(t) = tabs.iter_mut().find(|t| t.id == id) else { return };
            t.done = false;
            for (_, p) in &t.panes {
                p.view.attention.set(false);
            }
            t.root.clone()
        };
        self.selected.set(id);
        self.stack.set_visible_child(&root);
        calcite::motion::fade_in(&root);
        self.focus_active();
        self.refresh();
    }

    fn step_tab(self: &Rc<Self>, step: isize) {
        let next = {
            let tabs = self.tabs.borrow();
            let n = tabs.len() as isize;
            let Some(i) = tabs.iter().position(|t| t.id == self.selected.get()) else { return };
            tabs[((i as isize + step + n) % n) as usize].id
        };
        self.select(next);
    }

    fn split(self: &Rc<Self>, orientation: gtk4::Orientation) {
        let Some(active) = self.active_pane() else { return };
        self.split_pane(&active, orientation, active.cwd());
    }

    fn split_pane(self: &Rc<Self>, active: &Rc<Pane>, orientation: gtk4::Orientation, cwd: PathBuf) -> Option<Rc<Pane>> {
        let tab_id = self.selected.get();
        let (id, pane) = self.create_pane(tab_id, Some(cwd), None, None)?;
        let old = active.root.clone().upcast::<gtk4::Widget>();
        let parent = old.parent()?;
        let paned = gtk4::Paned::new(orientation);
        paned.set_hexpand(true);
        paned.set_vexpand(true);
        paned.set_shrink_start_child(false);
        paned.set_shrink_end_child(false);
        let size = if orientation == gtk4::Orientation::Horizontal { old.width() } else { old.height() };

        if let Some(b) = parent.downcast_ref::<gtk4::Box>() {
            b.remove(&old);
            b.append(&paned);
        } else if let Some(p) = parent.downcast_ref::<gtk4::Paned>() {
            if p.start_child().is_some_and(|c| c == old) {
                p.set_start_child(Some(&paned));
            } else {
                p.set_end_child(Some(&paned));
            }
        }
        paned.set_start_child(Some(&old));
        paned.set_end_child(Some(&pane.root));
        if size > 40 {
            paned.set_position(size / 2);
        }
        if let Some(t) = self.tabs.borrow_mut().iter_mut().find(|t| t.id == tab_id) {
            t.panes.push((id, pane.clone()));
            t.active = id;
        }
        pane.focus();
        Some(pane)
    }

    fn close_pane(self: &Rc<Self>, tab_id: u32, pane_id: u32) {
        let removed = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(t) = tabs.iter_mut().find(|t| t.id == tab_id) else { return };
            if t.panes.len() <= 1 {
                None
            } else {
                let Some(i) = t.panes.iter().position(|p| p.0 == pane_id) else { return };
                let (_, pane) = t.panes.remove(i);
                t.active = t.panes[0].0;
                Some(pane)
            }
        };
        let Some(pane) = removed else {
            self.remove_tab(tab_id);
            return;
        };
        let w = pane.root.clone().upcast::<gtk4::Widget>();
        if let Some(paned) = w.parent().and_downcast::<gtk4::Paned>() {
            let sibling = if paned.start_child().is_some_and(|c| c == w) { paned.end_child() } else { paned.start_child() };
            paned.set_start_child(None::<&gtk4::Widget>);
            paned.set_end_child(None::<&gtk4::Widget>);
            if let (Some(sib), Some(up)) = (sibling, paned.parent()) {
                if let Some(b) = up.downcast_ref::<gtk4::Box>() {
                    b.remove(&paned);
                    b.append(&sib);
                } else if let Some(g) = up.downcast_ref::<gtk4::Paned>() {
                    if g.start_child().is_some_and(|c| c == *paned.upcast_ref::<gtk4::Widget>()) {
                        g.set_start_child(Some(&sib));
                    } else {
                        g.set_end_child(Some(&sib));
                    }
                }
            }
        }
        self.focus_active();
    }

    fn remove_tab(self: &Rc<Self>, id: u32) {
        let (root, next, empty) = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(i) = tabs.iter().position(|t| t.id == id) else { return };
            let tab = tabs.remove(i);
            let next = tabs.get(i.min(tabs.len().saturating_sub(1))).map(|t| t.id);
            (tab.root, next, tabs.is_empty())
        };
        self.stack.remove(&root);
        if empty {
            self.window.close();
        } else if id == self.selected.get() {
            if let Some(next) = next {
                self.select(next);
            }
        } else {
            self.refresh();
        }
    }

    /// Zamyka kartę; przy działającym procesie najpierw pyta.
    fn request_close(self: &Rc<Self>, id: u32) {
        let busy = self
            .tabs
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .is_some_and(|t| t.panes.iter().any(|p| p.1.view.session.has_foreground_process()));
        if !busy || !self.config.borrow().confirm_close_running {
            self.remove_tab(id);
            return;
        }
        let c = card(380);
        c.append(&gtk4::Label::builder().label("W tej karcie coś jeszcze działa. Zamknąć?").wrap(true).build());
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        row.set_halign(gtk4::Align::End);
        let no = gtk4::Button::builder().label("Zostaw").css_classes(["lt-button"]).build();
        let yes = gtk4::Button::builder().label("Zamknij").css_classes(["lt-button", "lt-primary"]).build();
        row.append(&no);
        row.append(&yes);
        c.append(&row);
        let s = self.sheets.clone();
        no.connect_clicked(move |_| s.close());
        let w = Rc::downgrade(self);
        yes.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                w.sheets.close();
                w.remove_tab(id);
            }
        });
        self.sheets.open(&c);
        no.grab_focus();
    }

    /// Odświeża pasek boczny i nagłówek.
    fn refresh(self: &Rc<Self>) {
        let selected = self.selected.get();
        let asks = ask::pending();
        let side_visible = self.sidebar.is_visible();
        let items: Vec<sidebar::Item> = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.iter_mut()
                .filter_map(|t| {
                    let pane = t.pane()?.clone();
                    for (_, p) in &t.panes {
                        let host = p.view.session.foreground_pid().and_then(|pid| extras::ssh_host(&extras::process_args(pid)));
                        match &host {
                            Some(host) => {
                                let cfg = self.config.borrow();
                                let color = cfg.ssh_hosts.iter().find(|h| &h.host == host).map_or("#f5a97f", |h| h.color.as_str());
                                p.show_ssh(Some((host, color)));
                            }
                            None => p.show_ssh(None),
                        }
                    }
                    let session = &pane.view.session;
                    let agent = session.foreground_pid().and_then(agents::detect);
                    if t.agent.is_some() && agent.is_none() && t.id != selected {
                        t.done = true;
                    }
                    t.agent = agent;
                    let (summary, failed) = pane.summary();
                    let quiet = Instant::now().duration_since(pane.view.last_output.get()) > Duration::from_secs(3);
                    let mut request = None;
                    for (_, p) in &t.panes {
                        let Some((id, text, complete)) = asks.iter().find(|a| a.0 == p.view.id) else { continue };
                        // Kartę widać, więc pytanie ma się pokazać w samym Claude Code.
                        if t.id == selected || !side_visible {
                            ask::answer(*id, None, Answer::Skip);
                        } else {
                            request = Some((*id, text.clone(), *complete));
                        }
                    }
                    let status = match agent {
                        _ if request.is_some() => Status::Waiting,
                        Some(_) if pane.view.attention.get() || quiet => Status::Waiting,
                        Some(_) => Status::Working,
                        None if t.done => Status::Done,
                        None if failed => Status::Error,
                        None if session.has_foreground_process() => Status::Working,
                        None => Status::None,
                    };
                    let dir = pane.cwd();
                    let dir_name = dir.file_name().map_or_else(|| input::short_path(&dir), |n| n.to_string_lossy().into_owned());
                    let subtitle = match (agent, status) {
                        (Some(_), Status::Waiting) => format!("{dir_name} · czeka na Ciebie"),
                        (Some(_), _) => format!("{dir_name} · pracuje…"),
                        _ => summary,
                    };
                    Some(sidebar::Item {
                        id: t.id,
                        title: agent.map_or(dir_name, str::to_string),
                        subtitle,
                        agent: agent.is_some(),
                        status,
                        selected: t.id == selected,
                        ask: request,
                    })
                })
                .collect()
        };
        if let Some(p) = self.active_pane() {
            self.header_title.set_label(&input::short_path(&p.cwd()));
        }
        if let Some(t) = items.iter().find(|i| i.selected) {
            self.window.set_title(Some(&format!("{} — LTerm", t.title)));
        }
        let waiting = items.iter().any(|i| {
            i.agent
                && i.status == Status::Waiting
                && i.ask.is_none()
                && self.shown.borrow().iter().any(|o| o.id == i.id && o.status == Status::Working)
        });
        if waiting && !self.window.is_active() && self.config.borrow().notify_command_done {
            let n = gio::Notification::new("Agent czeka na Ciebie");
            self.app.send_notification(Some("lterm-agent"), &n);
        }
        if *self.shown.borrow() == items {
            return;
        }
        let new_ask = items.iter().any(|i| i.ask.is_some() && !self.shown.borrow().iter().any(|o| o.ask == i.ask));
        if new_ask && !self.window.is_active() {
            let n = gio::Notification::new("Claude czeka na zgodę");
            self.app.send_notification(Some("lterm-ask"), &n);
        }
        let (w1, w2, w3, w4) = (Rc::downgrade(self), Rc::downgrade(self), Rc::downgrade(self), Rc::downgrade(self));
        let cb = Rc::new(sidebar::Callbacks {
            // Po powrocie z obsługi kliknięcia: lista zaraz się przebuduje.
            select: Box::new(move |id| {
                let w = w1.clone();
                glib::idle_add_local_once(move || {
                    if let Some(w) = w.upgrade() {
                        w.select(id);
                    }
                });
            }),
            close: Box::new(move |id| {
                let w = w2.clone();
                glib::idle_add_local_once(move || {
                    if let Some(w) = w.upgrade() {
                        w.request_close(id);
                    }
                });
            }),
            answer: Box::new(move |pane, text, answer| {
                let w = w3.clone();
                glib::idle_add_local_once(move || {
                    ask::answer(pane, Some(&text), answer);
                    if let Some(w) = w.upgrade() {
                        w.refresh();
                    }
                });
            }),
            changes: Box::new(move |id| {
                let Some(w) = w4.upgrade() else { return };
                let dir = w.tabs.borrow().iter().find(|t| t.id == id).and_then(|t| Some(t.pane()?.cwd()));
                if let Some(dir) = dir {
                    dialogs::changes(&w.sheets, dir);
                }
            }),
        });
        sidebar::fill(&self.tab_list, &items, &cb);
        *self.shown.borrow_mut() = items;
    }

    fn apply(&self) {
        let cfg = self.config.borrow().clone();
        self.css.load_from_string(&style::css(&cfg));
        if let Some(s) = gtk4::Settings::default() {
            s.set_property("gtk-application-prefer-dark-theme", cfg.active_theme().is_dark);
        }
        let panes: Vec<Rc<Pane>> = self.tabs.borrow().iter().flat_map(|t| t.panes.iter().map(|p| p.1.clone())).collect();
        for p in panes {
            p.view.apply_config();
        }
    }

    fn change_config(&self, f: impl FnOnce(&mut Config)) {
        {
            let mut cfg = self.config.borrow_mut();
            f(&mut cfg);
            let _ = cfg.save();
        }
        self.apply();
    }

    fn toggle_sidebar(&self) {
        let show = !self.sidebar.is_visible();
        self.sidebar.set_visible(show);
        self.header_controls.set_visible(!show);
    }

    fn setup_search(self: &Rc<Self>) {
        let run = {
            let w = Rc::downgrade(self);
            move |forward: bool, step: bool| {
                let Some(w) = w.upgrade() else { return };
                let Some(p) = w.active_pane() else { return };
                let q = w.search_entry.text();
                let text = if p.showing_blocks() {
                    let n = p.filter(&q);
                    if q.is_empty() { String::new() } else { format!("bloki: {n}") }
                } else {
                    match p.view.search_and_highlight(&q, forward, step) {
                        Some((i, n)) => format!("{i} / {n}"),
                        None if q.is_empty() => String::new(),
                        None => "brak".into(),
                    }
                };
                w.search_count.set_label(&text);
            }
        };
        let r = run.clone();
        self.search_entry.connect_search_changed(move |_| r(true, false));
        let r = run.clone();
        self.search_entry.connect_activate(move |_| r(true, true));
        self.search_entry.connect_previous_match(move |_| run(false, true));
        let w = Rc::downgrade(self);
        self.search_entry.connect_stop_search(move |_| {
            if let Some(w) = w.upgrade() {
                w.toggle_search();
            }
        });
    }

    fn toggle_search(&self) {
        let open = !self.search.reveals_child();
        self.search.set_reveal_child(open);
        if open {
            self.search_entry.grab_focus();
        } else {
            self.search_entry.set_text("");
            self.search_count.set_label("");
            if let Some(p) = self.active_pane() {
                p.filter("");
                p.view.clear_search();
                p.focus();
            }
        }
    }

    fn open_palette(self: &Rc<Self>) {
        let mut entries = Vec::new();
        for &(title, keys, action) in ACTIONS {
            if action == "command-palette" {
                continue;
            }
            let hint = keys.first().map_or_else(String::new, |k| {
                k.replace("<Ctrl>", "Ctrl+").replace("<Shift>", "Shift+").replace("comma", ",")
            });
            let w = Rc::downgrade(self);
            entries.push(palette::Entry {
                title: title.to_string(),
                hint,
                run: Rc::new(move || {
                    if let Some(w) = w.upgrade() {
                        let _ = WidgetExt::activate_action(&w.window, &format!("win.{action}"), None);
                    }
                }),
            });
        }
        for item in self.shown.borrow().iter() {
            let (w, id) = (Rc::downgrade(self), item.id);
            entries.push(palette::Entry {
                title: format!("Karta: {} — {}", item.title, item.subtitle),
                hint: String::new(),
                run: Rc::new(move || {
                    if let Some(w) = w.upgrade() {
                        w.select(id);
                    }
                }),
            });
        }
        for (i, profile) in self.config.borrow().profiles.iter().enumerate().skip(1) {
            let (w, profile) = (Rc::downgrade(self), profile.clone());
            entries.push(palette::Entry {
                title: format!("Nowa karta z profilem: {}", profile.name),
                hint: format!("profil {}", i + 1),
                run: Rc::new(move || {
                    let Some(w) = w.upgrade() else { return };
                    let some = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_string());
                    let cmd = some(&profile.shell).map(|shell| {
                        let mut v = vec![shell];
                        v.extend(profile.command.split_whitespace().map(str::to_string));
                        v
                    });
                    w.add_tab_with_theme(some(&profile.working_dir).map(PathBuf::from), cmd, some(&profile.theme_id));
                }),
            });
        }
        for snippet in extras::load_snippets() {
            let w = Rc::downgrade(self);
            entries.push(palette::Entry {
                title: format!("Snippet: {}", snippet.name),
                hint: String::new(),
                run: Rc::new(move || {
                    let Some(w) = w.upgrade() else { return };
                    let Some(p) = w.active_pane() else { return };
                    dialogs::use_snippet(&w.sheets, snippet.clone(), move |cmd| p.insert(cmd));
                }),
            });
        }
        for theme in Theme::all_themes() {
            let (w, id) = (Rc::downgrade(self), theme.id.clone());
            entries.push(palette::Entry {
                title: format!("Motyw: {}", theme.name),
                hint: String::new(),
                run: Rc::new(move || {
                    if let Some(w) = w.upgrade() {
                        w.change_config(|c| c.set_theme_id(id.clone()));
                    }
                }),
            });
        }
        palette::show(&self.sheets, entries);
    }

    fn run_action(self: &Rc<Self>, name: &str) {
        match name {
            "new-tab" => self.add_tab(None, None),
            "close-tab" => self.request_close(self.selected.get()),
            "new-window" => {
                let cwd = self.active_pane().map(|p| p.cwd());
                let opts = LaunchOptions { working_dir: cwd, command: None, title: None, dropdown: false };
                LTermWindow::new(&self.app, self.config.clone(), opts).window.present();
            }
            "split-horizontal" => self.split(gtk4::Orientation::Horizontal),
            "split-vertical" => self.split(gtk4::Orientation::Vertical),
            "close-pane" => {
                let id = self.selected.get();
                let pane = self.tabs.borrow().iter().find(|t| t.id == id).map(|t| (t.panes.len(), t.active));
                match pane {
                    Some((1, _)) => self.request_close(id),
                    Some((_, p)) => self.close_pane(id, p),
                    None => {}
                }
            }
            "cycle-pane" => {
                let next = {
                    let tabs = self.tabs.borrow();
                    tabs.iter().find(|t| t.id == self.selected.get()).and_then(|t| {
                        let i = t.panes.iter().position(|p| p.0 == t.active)?;
                        Some(t.panes[(i + 1) % t.panes.len()].clone())
                    })
                };
                if let Some((id, pane)) = next {
                    if let Some(t) = self.tabs.borrow_mut().iter_mut().find(|t| t.id == self.selected.get()) {
                        t.active = id;
                    }
                    pane.focus();
                }
            }
            "next-tab" => self.step_tab(1),
            "prev-tab" => self.step_tab(-1),
            "toggle-sidebar" => self.toggle_sidebar(),
            "search" => self.toggle_search(),
            "clear-blocks" => {
                if let Some(p) = self.active_pane() {
                    p.clear_blocks();
                }
            }
            "save-scrollback" => {
                let Some(p) = self.active_pane() else { return };
                let text = p.view.session.dump_scrollback_text();
                let dialog = gtk4::FileDialog::builder().title("Zapisz historię terminala").initial_name("lterm.log").build();
                dialog.save(Some(&self.window), None::<&gio::Cancellable>, move |res| {
                    if let Some(path) = res.ok().and_then(|f| f.path()) {
                        if let Err(e) = std::fs::write(&path, text.as_bytes()) {
                            log::error!("Nie zapisano {}: {e}", path.display());
                        }
                    }
                });
            }
            "command-palette" => self.open_palette(),
            "history" => {
                let Some(p) = self.active_pane() else { return };
                let target = p.clone();
                dialogs::history(&self.sheets, p.cwd(), move |cmd| target.insert(cmd));
            }
            "git-changes" => {
                if let Some(p) = self.active_pane() {
                    dialogs::changes(&self.sheets, p.cwd());
                }
            }
            "preferences" => {
                let w = Rc::downgrade(self);
                preferences::show(&self.sheets, self.config.clone(), Rc::new(move || {
                    if let Some(w) = w.upgrade() {
                        w.apply();
                    }
                }));
            }
            "zoom-in" => self.change_config(|c| c.font_size = (c.font_size + 1.0).min(48.0)),
            "zoom-out" => self.change_config(|c| c.font_size = (c.font_size - 1.0).max(6.0)),
            "zoom-reset" => self.change_config(|c| c.font_size = Config::default().font_size),
            "fullscreen" => self.window.set_fullscreened(!self.window.is_fullscreen()),
            _ => {}
        }
    }

    fn setup_actions(self: &Rc<Self>) {
        let shortcuts = gtk4::ShortcutController::new();
        shortcuts.set_propagation_phase(gtk4::PropagationPhase::Capture);
        for &(_, keys, name) in ACTIONS {
            let action = gio::SimpleAction::new(name, None);
            let w = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(w) = w.upgrade() {
                    w.run_action(name);
                }
            });
            self.window.add_action(&action);
            for key in keys {
                shortcuts.add_shortcut(gtk4::Shortcut::new(
                    gtk4::ShortcutTrigger::parse_string(key),
                    Some(gtk4::NamedAction::new(&format!("win.{name}"))),
                ));
            }
        }
        self.window.add_controller(shortcuts);

        // Alt+1..9 skacze do karty, Alt+strzałki między okienkami.
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(w) = w.upgrade() else { return glib::Propagation::Proceed };
            if !mods.contains(gdk::ModifierType::ALT_MASK) || mods.contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            if let Some(d) = key.to_unicode().and_then(|c| c.to_digit(10)).filter(|&d| d > 0) {
                let id = w.shown.borrow().get(d as usize - 1).map(|i| i.id);
                if let Some(id) = id {
                    w.select(id);
                    return glib::Propagation::Stop;
                }
            }
            let many = w.tabs.borrow().iter().any(|t| t.id == w.selected.get() && t.panes.len() > 1);
            if many && matches!(key, gdk::Key::Left | gdk::Key::Right | gdk::Key::Up | gdk::Key::Down) {
                w.run_action("cycle-pane");
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(keys);
    }
}
