use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use libadwaita as adw;

use crate::config::{ColorSchemePreference, Config};
use crate::themes::Theme;
use crate::ui::palette::show_command_palette;
use crate::ui::preferences::show_preferences;
use crate::ui::shortcuts::show_shortcuts_dialog;
use crate::ui::terminal_view::TerminalView;

#[derive(Clone)]
pub struct LaunchOptions {
    pub working_dir: Option<PathBuf>,
    pub command: Option<Vec<String>>,
    pub title: Option<String>,
    pub dropdown: bool,
}

pub struct TabState {
    pub root: gtk4::Box,
    pub panes: HashMap<u32, TerminalView>,
    pub active_pane_id: u32,
}

pub struct LTermWindow {
    pub window: adw::ApplicationWindow,
    app: adw::Application,
    tab_view: adw::TabView,
    tab_bar: adw::TabBar,
    tab_overview: adw::TabOverview,
    search_bar: gtk4::SearchBar,
    search_entry: gtk4::SearchEntry,
    config: Rc<RefCell<Config>>,
    tabs: Rc<RefCell<HashMap<u32, TabState>>>,
    next_id: Rc<RefCell<u32>>,
    css_provider: gtk4::CssProvider,
}

impl LTermWindow {
    pub fn new(
        app: &adw::Application,
        config: Rc<RefCell<Config>>,
        opts: LaunchOptions,
    ) -> Rc<Self> {
        let cfg = config.borrow().clone();

        let (def_w, def_h) = if opts.dropdown {
            (1160, 420)
        } else {
            (cfg.window_width, cfg.window_height)
        };

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(opts.title.as_deref().unwrap_or("LTerm"))
            .default_width(def_w)
            .default_height(def_h)
            .decorated(!opts.dropdown)
            .build();
        window.add_css_class("lterm-window");
        if opts.dropdown {
            window.add_css_class("lterm-dropdown");
        }

        let css_provider = gtk4::CssProvider::new();
        gtk4::style_context_add_provider_for_display(
            &gdk::Display::default().expect("Display"),
            &css_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let tab_view = adw::TabView::new();
        let tab_bar = adw::TabBar::builder()
            .view(&tab_view)
            .autohide(!cfg.show_tab_bar_single)
            .expand_tabs(true)
            .build();

        let header = adw::HeaderBar::new();
        let new_tab_btn = gtk4::Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text("New Tab (Ctrl+Shift+T)")
            .action_name("win.new-tab")
            .build();
        header.pack_start(&new_tab_btn);

        let split_h_btn = gtk4::Button::builder()
            .icon_name("view-dual-symbolic")
            .tooltip_text("Split Right (Ctrl+Shift+D)")
            .action_name("win.split-horizontal")
            .build();
        header.pack_start(&split_h_btn);

        let overview_btn = gtk4::Button::builder()
            .icon_name("view-grid-symbolic")
            .tooltip_text("Tab Overview")
            .action_name("win.tab-overview")
            .build();
        header.pack_end(&overview_btn);

        let search_btn = gtk4::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Find in Terminal (Ctrl+Shift+F)")
            .build();
        header.pack_end(&search_btn);

        let menu = Self::build_menu(&cfg);
        let menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .tooltip_text("Main Menu")
            .build();
        header.pack_end(&menu_btn);

        // Search bar
        let search_entry = gtk4::SearchEntry::builder()
            .placeholder_text("Search terminal...")
            .hexpand(true)
            .build();
        let prev_btn = gtk4::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text("Previous Match")
            .build();
        let next_btn = gtk4::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text("Next Match")
            .build();

        let search_count_label = gtk4::Label::builder()
            .label("")
            .css_classes(["dim-label", "caption", "numeric"])
            .margin_start(4)
            .margin_end(4)
            .build();
        let search_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        search_box.set_margin_start(12);
        search_box.set_margin_end(12);
        search_box.set_margin_top(4);
        search_box.set_margin_bottom(4);
        search_box.append(&search_entry);
        search_box.append(&search_count_label);
        search_box.append(&prev_btn);
        search_box.append(&next_btn);

        let search_bar = gtk4::SearchBar::builder()
            .child(&search_box)
            .show_close_button(true)
            .build();
        search_bar.connect_entry(&search_entry);
        search_btn
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header);
        toolbar_view.add_top_bar(&tab_bar);
        toolbar_view.add_top_bar(&search_bar);
        toolbar_view.set_content(Some(&tab_view));

        let tab_overview = adw::TabOverview::builder()
            .view(&tab_view)
            .child(&toolbar_view)
            .enable_new_tab(true)
            .build();

        window.set_content(Some(&tab_overview));

        let win = Rc::new(Self {
            window,
            app: app.clone(),
            tab_view,
            tab_bar,
            tab_overview,
            search_bar,
            search_entry,
            config,
            tabs: Rc::new(RefCell::new(HashMap::new())),
            next_id: Rc::new(RefCell::new(1)),
            css_provider,
        });

        win.apply_theme_and_config();
        win.setup_actions(app);
        win.setup_tab_signals();
        win.setup_search_signals(&prev_btn, &next_btn, &search_count_label);
        win.setup_shortcuts();

        // Restore session or spawn initial tab
        let restored = if cfg.restore_session && opts.command.is_none() && opts.working_dir.is_none() {
            Config::load_session()
        } else {
            Vec::new()
        };

        if restored.is_empty() {
            win.add_tab(opts.working_dir, opts.command);
        } else {
            for dir in restored {
                win.add_tab(Some(dir), None);
            }
        }

        // Save window size + session on close and keep Rc<LTermWindow> alive while window is open
        {
            let cfg_ref = win.config.clone();
            let w_ref = win.window.clone();
            let tabs_ref = win.tabs.clone();
            let is_dropdown = opts.dropdown;
            let keep_alive: Rc<RefCell<Option<Rc<LTermWindow>>>> =
                Rc::new(RefCell::new(Some(win.clone())));
            win.window.connect_close_request(move |_| {
                if !is_dropdown {
                    let (w, h) = (w_ref.width(), w_ref.height());
                    if w > 100 && h > 100 {
                        let mut cfg = cfg_ref.borrow_mut();
                        cfg.window_width = w;
                        cfg.window_height = h;
                        let _ = cfg.save();
                    }
                }
                let cwds: Vec<PathBuf> = tabs_ref
                    .borrow()
                    .values()
                    .filter_map(|t| {
                        t.panes
                            .get(&t.active_pane_id)
                            .and_then(|p| p.session.current_working_dir())
                    })
                    .collect();
                Config::save_session(&cwds);

                keep_alive.borrow_mut().take();
                glib::Propagation::Proceed
            });
        }

        win
    }

    fn build_menu(cfg: &Config) -> gio::Menu {
        let menu = gio::Menu::new();

        let win_sec = gio::Menu::new();
        win_sec.append(Some("New Tab"), Some("win.new-tab"));
        win_sec.append(Some("New Window"), Some("win.new-window"));
        win_sec.append(Some("Split Right"), Some("win.split-horizontal"));
        win_sec.append(Some("Split Down"), Some("win.split-vertical"));
        menu.append_section(None, &win_sec);

        if !cfg.profiles.is_empty() {
            let prof_menu = gio::Menu::new();
            for (idx, prof) in cfg.profiles.iter().enumerate() {
                let item = gio::MenuItem::new(Some(&prof.name), None);
                item.set_action_and_target_value(
                    Some("win.new-tab-profile"),
                    Some(&(idx as i32).to_variant()),
                );
                prof_menu.append_item(&item);
            }
            menu.append_submenu(Some("New Tab with Profile"), &prof_menu);
        }

        let theme_menu = gio::Menu::new();
        for theme in Theme::all_themes() {
            let item = gio::MenuItem::new(Some(&theme.name), None);
            item.set_action_and_target_value(
                Some("win.set-theme"),
                Some(&theme.id.to_variant()),
            );
            theme_menu.append_item(&item);
        }
        menu.append_submenu(Some("Theme"), &theme_menu);

        let zoom_sec = gio::Menu::new();
        zoom_sec.append(Some("Zoom In"), Some("win.zoom-in"));
        zoom_sec.append(Some("Zoom Out"), Some("win.zoom-out"));
        zoom_sec.append(Some("Reset Zoom"), Some("win.zoom-reset"));
        menu.append_section(None, &zoom_sec);

        let prefs_sec = gio::Menu::new();
        prefs_sec.append(Some("Command Palette"), Some("win.command-palette"));
        prefs_sec.append(Some("Save Scrollback Log…"), Some("win.save-scrollback"));
        prefs_sec.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
        prefs_sec.append(Some("Preferences"), Some("win.preferences"));
        prefs_sec.append(Some("About LTerm"), Some("win.about"));
        menu.append_section(None, &prefs_sec);

        menu
    }

    fn alloc_id(&self) -> u32 {
        let mut n = self.next_id.borrow_mut();
        let cur = *n;
        *n += 1;
        cur
    }

    fn create_pane_view(
        self: &Rc<Self>,
        tab_id: u32,
        pane_id: u32,
        working_dir: Option<PathBuf>,
        command: Option<Vec<String>>,
        local_theme_id: Option<String>,
    ) -> anyhow::Result<TerminalView> {
        let view = TerminalView::new_with_theme(self.config.clone(), working_dir, command, local_theme_id)?;
        view.container.set_widget_name(&format!("pane-{pane_id}"));

        // Focus tracking -> updates active_pane_id
        {
            let tabs = self.tabs.clone();
            view.set_on_focused(move || {
                if let Some(tab) = tabs.borrow_mut().get_mut(&tab_id) {
                    tab.active_pane_id = pane_id;
                }
            });
        }

        // Title updates
        {
            let tab_view = self.tab_view.clone();
            let win_clone = self.window.clone();
            let tabs = self.tabs.clone();
            view.set_on_title_changed(move |title| {
                let target_root = tabs.borrow().get(&tab_id).map(|t| t.root.clone());
                if let Some(root) = target_root {
                    let page = tab_view.page(&root);
                    page.set_title(title);
                    if tab_view.selected_page().as_ref() == Some(&page) {
                        win_clone.set_title(Some(title));
                    }
                }
            });
        }

        // Command-done notification
        {
            let app = self.app.clone();
            let tabs = self.tabs.clone();
            let tab_view = self.tab_view.clone();
            view.set_on_command_done(move || {
                let title = tabs
                    .borrow()
                    .get(&tab_id)
                    .map(|t| tab_view.page(&t.root).title().to_string())
                    .unwrap_or_else(|| "LTerm".to_string());
                let notif = gio::Notification::new("Command Finished");
                notif.set_body(Some(&format!("Process completed in \"{title}\"")));
                app.send_notification(Some("lterm-cmd-done"), &notif);
            });
        }

        // Pane exit -> remove pane or close tab
        {
            let w_weak = Rc::downgrade(self);
            view.set_on_exit(move || {
                if let Some(win) = w_weak.upgrade() {
                    win.close_pane(tab_id, pane_id);
                }
            });
        }

        Ok(view)
    }

    pub fn add_tab(self: &Rc<Self>, working_dir: Option<PathBuf>, command: Option<Vec<String>>) {
        self.add_tab_with_theme(working_dir, command, None);
    }

    pub fn add_tab_with_theme(
        self: &Rc<Self>,
        working_dir: Option<PathBuf>,
        command: Option<Vec<String>>,
        local_theme_id: Option<String>,
    ) {
        let cwd = working_dir.or_else(|| self.active_terminal_cwd());
        let tab_id = self.alloc_id();
        let pane_id = self.alloc_id();

        let view = match self.create_pane_view(tab_id, pane_id, cwd, command, local_theme_id) {
            Ok(v) => v,
            Err(e) => {
                log::error!("Failed to spawn terminal: {e}");
                return;
            }
        };

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_widget_name(&format!("tab-{tab_id}"));
        root.append(&view.container);

        let mut panes = HashMap::new();
        panes.insert(pane_id, view.clone());
        self.tabs.borrow_mut().insert(
            tab_id,
            TabState {
                root: root.clone(),
                panes,
                active_pane_id: pane_id,
            },
        );

        let page = self.tab_view.append(&root);
        page.set_title("LTerm");
        self.tab_view.set_selected_page(&page);
        view.focus();
    }

    pub fn split_active_pane(self: &Rc<Self>, orientation: gtk4::Orientation) {
        let Some((tab_id, active_pane_id, active_view)) = self.active_tab_and_pane() else {
            return;
        };
        let cwd = active_view.session.current_working_dir();
        let new_pane_id = self.alloc_id();
        let new_view = match self.create_pane_view(tab_id, new_pane_id, cwd, None, None) {
            Ok(v) => v,
            Err(e) => {
                log::error!("Failed to split pane: {e}");
                return;
            }
        };

        let target_widget = active_view.container.clone();
        let Some(parent) = target_widget.parent() else {
            return;
        };

        let alloc_w = target_widget.width();
        let alloc_h = target_widget.height();

        let paned = gtk4::Paned::new(orientation);
        paned.set_hexpand(true);
        paned.set_vexpand(true);
        paned.set_resize_start_child(true);
        paned.set_resize_end_child(true);
        paned.set_shrink_start_child(false);
        paned.set_shrink_end_child(false);
        paned.set_wide_handle(true);

        if let Some(box_parent) = parent.downcast_ref::<gtk4::Box>() {
            box_parent.remove(&target_widget);
            paned.set_start_child(Some(&target_widget));
            paned.set_end_child(Some(&new_view.container));
            box_parent.append(&paned);
        } else if let Some(paned_parent) = parent.downcast_ref::<gtk4::Paned>() {
            let is_start = paned_parent
                .start_child()
                .is_some_and(|c| c == target_widget);
            if is_start {
                paned_parent.set_start_child(None::<&gtk4::Widget>);
                paned.set_start_child(Some(&target_widget));
                paned.set_end_child(Some(&new_view.container));
                paned_parent.set_start_child(Some(&paned));
            } else {
                paned_parent.set_end_child(None::<&gtk4::Widget>);
                paned.set_start_child(Some(&target_widget));
                paned.set_end_child(Some(&new_view.container));
                paned_parent.set_end_child(Some(&paned));
            }
        }

        let pos = if orientation == gtk4::Orientation::Horizontal {
            alloc_w / 2
        } else {
            alloc_h / 2
        };
        if pos > 20 {
            paned.set_position(pos);
        }

        if let Some(tab) = self.tabs.borrow_mut().get_mut(&tab_id) {
            let _ = active_pane_id;
            tab.panes.insert(new_pane_id, new_view.clone());
            tab.active_pane_id = new_pane_id;
        }
        new_view.focus();
    }

    pub fn close_pane(self: &Rc<Self>, tab_id: u32, pane_id: u32) {
        let pane_count = self
            .tabs
            .borrow()
            .get(&tab_id)
            .map(|t| t.panes.len())
            .unwrap_or(0);

        if pane_count <= 1 {
            let root_opt = self.tabs.borrow_mut().remove(&tab_id).map(|t| t.root);
            if let Some(root) = root_opt {
                let page = self.tab_view.page(&root);
                self.tab_view.close_page(&page);
            }
            return;
        }

        let removed_view = self
            .tabs
            .borrow_mut()
            .get_mut(&tab_id)
            .and_then(|t| t.panes.remove(&pane_id));
        let Some(view) = removed_view else {
            return;
        };

        let closing_widget = view.container.clone();
        if let Some(parent) = closing_widget.parent() {
            if let Some(paned) = parent.downcast_ref::<gtk4::Paned>() {
                let is_start = paned
                    .start_child()
                    .is_some_and(|c| c == closing_widget);
                let sibling = if is_start {
                    paned.end_child()
                } else {
                    paned.start_child()
                };
                paned.set_start_child(None::<&gtk4::Widget>);
                paned.set_end_child(None::<&gtk4::Widget>);

                if let (Some(sib), Some(grandparent)) = (sibling, paned.parent()) {
                    if let Some(gp_box) = grandparent.downcast_ref::<gtk4::Box>() {
                        gp_box.remove(paned);
                        gp_box.append(&sib);
                    } else if let Some(gp_paned) = grandparent.downcast_ref::<gtk4::Paned>() {
                        let paned_is_start = gp_paned
                            .start_child()
                            .is_some_and(|c| c == *paned.upcast_ref::<gtk4::Widget>());
                        if paned_is_start {
                            gp_paned.set_start_child(Some(&sib));
                        } else {
                            gp_paned.set_end_child(Some(&sib));
                        }
                    }
                }
            }
        }

        // Focus another remaining pane in the tab
        let next_focus = self.tabs.borrow_mut().get_mut(&tab_id).and_then(|t| {
            let (&next_id, next_view) = t.panes.iter().next()?;
            t.active_pane_id = next_id;
            Some(next_view.clone())
        });
        if let Some(nv) = next_focus {
            nv.focus();
        }
    }

    pub fn focus_pane_direction(&self, dx: f32, dy: f32) {
        let Some(page) = self.tab_view.selected_page() else {
            return;
        };
        let Some(tab_id) = page
            .child()
            .widget_name()
            .strip_prefix("tab-")
            .and_then(|s| s.parse::<u32>().ok())
        else {
            return;
        };

        let target = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(&tab_id) else {
                return;
            };
            if tab.panes.len() <= 1 {
                return;
            }
            let Some(active_view) = tab.panes.get(&tab.active_pane_id) else {
                return;
            };
            let Some(active_bounds) = active_view.container.compute_bounds(&tab.root) else {
                return;
            };
            let ax = active_bounds.x() + active_bounds.width() * 0.5;
            let ay = active_bounds.y() + active_bounds.height() * 0.5;

            let mut best: Option<(u32, f32)> = None;
            for (&id, view) in &tab.panes {
                if id == tab.active_pane_id {
                    continue;
                }
                let Some(b) = view.container.compute_bounds(&tab.root) else {
                    continue;
                };
                let cx = b.x() + b.width() * 0.5;
                let cy = b.y() + b.height() * 0.5;
                let vx = cx - ax;
                let vy = cy - ay;

                // Projection along requested direction must be strictly positive
                let primary = vx * dx + vy * dy;
                if primary <= 1.0 {
                    continue;
                }
                // Secondary axis distance penalized to favor aligned panes
                let secondary = (vx * dy - vy * dx).abs();
                let score = primary + secondary * 2.5;
                if best.is_none_or(|(_, best_score)| score < best_score) {
                    best = Some((id, score));
                }
            }

            if let Some((next_id, _)) = best {
                tab.active_pane_id = next_id;
                tab.panes.get(&next_id).cloned()
            } else {
                None
            }
        };

        if let Some(v) = target {
            v.focus();
        }
    }

    pub fn cycle_pane(&self, forward: bool) {
        let Some(page) = self.tab_view.selected_page() else {
            return;
        };
        let Some(tab_id) = page
            .child()
            .widget_name()
            .strip_prefix("tab-")
            .and_then(|s| s.parse::<u32>().ok())
        else {
            return;
        };
        let target = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(&tab_id) else {
                return;
            };
            if tab.panes.len() <= 1 {
                return;
            }
            let mut ids: Vec<u32> = tab.panes.keys().copied().collect();
            ids.sort_unstable();
            let cur_pos = ids
                .iter()
                .position(|&id| id == tab.active_pane_id)
                .unwrap_or(0);
            let next_pos = if forward {
                (cur_pos + 1) % ids.len()
            } else {
                (cur_pos + ids.len() - 1) % ids.len()
            };
            let next_id = ids[next_pos];
            tab.active_pane_id = next_id;
            tab.panes.get(&next_id).cloned()
        };
        if let Some(v) = target {
            v.focus();
        }
    }

    fn active_tab_and_pane(&self) -> Option<(u32, u32, TerminalView)> {
        let page = self.tab_view.selected_page()?;
        let tab_id: u32 = page.child().widget_name().strip_prefix("tab-")?.parse().ok()?;
        let tabs = self.tabs.borrow();
        let tab = tabs.get(&tab_id)?;
        let view = tab
            .panes
            .get(&tab.active_pane_id)
            .or_else(|| tab.panes.values().next())?
            .clone();
        Some((tab_id, tab.active_pane_id, view))
    }

    fn active_terminal(&self) -> Option<TerminalView> {
        self.active_tab_and_pane().map(|(_, _, v)| v)
    }

    fn active_terminal_cwd(&self) -> Option<PathBuf> {
        self.active_terminal()
            .and_then(|t| t.session.current_working_dir())
    }

    pub fn apply_theme_and_config(&self) {
        let cfg = self.config.borrow().clone();
        let theme = cfg.active_theme();

        let style_mgr = adw::StyleManager::default();
        match cfg.color_scheme {
            ColorSchemePreference::System => {
                style_mgr.set_color_scheme(adw::ColorScheme::Default);
            }
            ColorSchemePreference::Dark => {
                style_mgr.set_color_scheme(adw::ColorScheme::ForceDark);
            }
            ColorSchemePreference::Light => {
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);
            }
        }

        self.tab_bar.set_autohide(!cfg.show_tab_bar_single);

        let bg = theme.background;
        let fg = theme.foreground;
        let accent = theme.accent;
        let opacity = cfg.background_opacity;

        let css = if cfg.tint_window_with_theme {
            format!(
                "
                .lterm-window {{
                    background-color: rgba({}, {}, {}, {:.3});
                    color: {};
                }}
                .lterm-window headerbar,
                .lterm-window tabbar {{
                    background-color: rgba({}, {}, {}, {:.3});
                    color: {};
                    box-shadow: none;
                    border-bottom: 1px solid alpha(currentColor, 0.08);
                }}
                .lterm-window headerbar button {{
                    border-radius: 9999px;
                    min-height: 28px;
                    min-width: 28px;
                }}
                .lterm-window tabbar tab {{
                    border-radius: 10px;
                    margin: 4px 2px;
                    color: alpha(currentColor, 0.68);
                    background: transparent;
                }}
                .lterm-window tabbar tab:hover {{
                    background-color: alpha(currentColor, 0.08);
                    color: alpha(currentColor, 0.95);
                }}
                .lterm-window tabbar tab:selected,
                .lterm-window tabbar tab:checked {{
                    background-color: alpha(currentColor, 0.12);
                    color: currentColor;
                    box-shadow: inset 0 1px 0 alpha(currentColor, 0.14), inset 0 -2px 0 {};
                }}
                .lterm-window paned > separator {{
                    background-color: alpha(currentColor, 0.12);
                    min-width: 1px;
                    min-height: 1px;
                }}
                .lterm-window searchbar > revealer > box {{
                    background-color: @view_bg_color;
                    color: @window_fg_color;
                    border-bottom: 1px solid alpha(currentColor, 0.10);
                    padding: 4px 10px;
                }}
                .lterm-window scrollbar.lterm-scrollbar trough {{
                    background: transparent;
                    border: none;
                    min-width: 8px;
                }}
                .lterm-window scrollbar.lterm-scrollbar slider {{
                    min-width: 5px;
                    min-height: 28px;
                    border-radius: 999px;
                    background-color: alpha({}, 0.22);
                }}
                .lterm-window scrollbar.lterm-scrollbar slider:hover {{
                    min-width: 7px;
                    background-color: alpha({}, 0.40);
                }}
                ",
                bg.r, bg.g, bg.b, opacity,
                fg.to_css_hex(),
                bg.r, bg.g, bg.b, (opacity + 0.03).min(1.0),
                fg.to_css_hex(),
                accent.to_css_hex(),
                fg.to_css_hex(),
                fg.to_css_hex(),
            )
        } else {
            format!(
                "
                .lterm-window {{
                    background-color: rgba({}, {}, {}, {:.3});
                }}
                ",
                bg.r, bg.g, bg.b, opacity,
            )
        };
        self.css_provider.load_from_string(&css);

        for tab in self.tabs.borrow().values() {
            for pane in tab.panes.values() {
                pane.apply_config();
            }
        }
    }

    fn setup_actions(self: &Rc<Self>, app: &adw::Application) {
        let w = Rc::downgrade(self);
        let new_tab = gio::SimpleAction::new("new-tab", None);
        new_tab.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                win.add_tab(None, None);
            }
        });
        self.window.add_action(&new_tab);

        let w = Rc::downgrade(self);
        let new_tab_prof =
            gio::SimpleAction::new("new-tab-profile", Some(glib::VariantTy::INT32));
        new_tab_prof.connect_activate(move |_, param| {
            if let (Some(win), Some(idx)) = (w.upgrade(), param.and_then(|v| v.get::<i32>())) {
                let prof_opt = win.config.borrow().profiles.get(idx as usize).cloned();
                if let Some(prof) = prof_opt {
                    let cwd = if prof.working_dir.trim().is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(prof.working_dir.trim()))
                    };
                    let cmd = if prof.shell.trim().is_empty() {
                        None
                    } else {
                        let mut parts = vec![prof.shell.trim().to_string()];
                        if !prof.command.trim().is_empty() {
                            parts.extend(prof.command.split_whitespace().map(|s| s.to_string()));
                        }
                        Some(parts)
                    };
                    let local_theme = if prof.theme_id.trim().is_empty() {
                        None
                    } else {
                        Some(prof.theme_id.trim().to_string())
                    };
                    win.add_tab_with_theme(cwd, cmd, local_theme);
                }
            }
        });
        self.window.add_action(&new_tab_prof);

        let w = Rc::downgrade(self);
        let split_h = gio::SimpleAction::new("split-horizontal", None);
        split_h.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                win.split_active_pane(gtk4::Orientation::Horizontal);
            }
        });
        self.window.add_action(&split_h);

        let w = Rc::downgrade(self);
        let split_v = gio::SimpleAction::new("split-vertical", None);
        split_v.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                win.split_active_pane(gtk4::Orientation::Vertical);
            }
        });
        self.window.add_action(&split_v);

        let w = Rc::downgrade(self);
        let close_pane = gio::SimpleAction::new("close-pane", None);
        close_pane.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                if let Some((tab_id, pane_id, _)) = win.active_tab_and_pane() {
                    win.close_pane(tab_id, pane_id);
                }
            }
        });
        self.window.add_action(&close_pane);

        let w = Rc::downgrade(self);
        let close_tab = gio::SimpleAction::new("close-tab", None);
        close_tab.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                if let Some(page) = win.tab_view.selected_page() {
                    win.tab_view.close_page(&page);
                }
            }
        });
        self.window.add_action(&close_tab);

        let app_clone = app.clone();
        let cfg_clone = self.config.clone();
        let w = Rc::downgrade(self);
        let new_win = gio::SimpleAction::new("new-window", None);
        new_win.connect_activate(move |_, _| {
            let cwd = w.upgrade().and_then(|win| win.active_terminal_cwd());
            let new_w = LTermWindow::new(
                &app_clone,
                cfg_clone.clone(),
                LaunchOptions {
                    working_dir: cwd,
                    command: None,
                    title: None,
                    dropdown: false,
                },
            );
            new_w.window.present();
        });
        self.window.add_action(&new_win);

        let w = Rc::downgrade(self);
        let overview = gio::SimpleAction::new("tab-overview", None);
        overview.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                let open = win.tab_overview.is_open();
                win.tab_overview.set_open(!open);
            }
        });
        self.window.add_action(&overview);

        let w = Rc::downgrade(self);
        let set_theme = gio::SimpleAction::new("set-theme", Some(glib::VariantTy::STRING));
        set_theme.connect_activate(move |_, param| {
            if let (Some(win), Some(id)) = (w.upgrade(), param.and_then(|v| v.str())) {
                win.config.borrow_mut().set_theme_id(id.to_string());
                let _ = win.config.borrow().save();
                win.apply_theme_and_config();
            }
        });
        self.window.add_action(&set_theme);

        let w = Rc::downgrade(self);
        let zoom_in = gio::SimpleAction::new("zoom-in", None);
        zoom_in.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                {
                    let mut cfg = win.config.borrow_mut();
                    cfg.font_size = (cfg.font_size + 1.0).min(48.0);
                    let _ = cfg.save();
                }
                win.apply_theme_and_config();
            }
        });
        self.window.add_action(&zoom_in);

        let w = Rc::downgrade(self);
        let zoom_out = gio::SimpleAction::new("zoom-out", None);
        zoom_out.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                {
                    let mut cfg = win.config.borrow_mut();
                    cfg.font_size = (cfg.font_size - 1.0).max(6.0);
                    let _ = cfg.save();
                }
                win.apply_theme_and_config();
            }
        });
        self.window.add_action(&zoom_out);

        let w = Rc::downgrade(self);
        let zoom_reset = gio::SimpleAction::new("zoom-reset", None);
        zoom_reset.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                {
                    let mut cfg = win.config.borrow_mut();
                    cfg.font_size = Config::default().font_size;
                    let _ = cfg.save();
                }
                win.apply_theme_and_config();
            }
        });
        self.window.add_action(&zoom_reset);

        let w = Rc::downgrade(self);
        let prefs = gio::SimpleAction::new("preferences", None);
        prefs.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                let win_weak = Rc::downgrade(&win);
                show_preferences(
                    &win.window,
                    win.config.clone(),
                    Rc::new(move || {
                        if let Some(w) = win_weak.upgrade() {
                            w.apply_theme_and_config();
                        }
                    }),
                );
            }
        });
        self.window.add_action(&prefs);

        let w = Rc::downgrade(self);
        let cmd_palette = gio::SimpleAction::new("command-palette", None);
        cmd_palette.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                let win_weak = Rc::downgrade(&win);
                show_command_palette(
                    &win.window,
                    win.config.clone(),
                    Rc::new(move || {
                        if let Some(w) = win_weak.upgrade() {
                            w.apply_theme_and_config();
                        }
                    }),
                );
            }
        });
        self.window.add_action(&cmd_palette);

        let w = Rc::downgrade(self);
        let shortcuts = gio::SimpleAction::new("shortcuts", None);
        shortcuts.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                show_shortcuts_dialog(&win.window);
            }
        });
        self.window.add_action(&shortcuts);

        let w = Rc::downgrade(self);
        let save_sb = gio::SimpleAction::new("save-scrollback", None);
        save_sb.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                let Some(term) = win.active_terminal() else {
                    return;
                };
                let text = term.session.dump_scrollback_text();
                let dlg = gtk4::FileDialog::builder()
                    .title("Save Terminal Scrollback")
                    .initial_name("lterm-session.log")
                    .build();
                dlg.save(Some(&win.window), None::<&gio::Cancellable>, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let _ = std::fs::write(path, text.as_bytes());
                        }
                    }
                });
            }
        });
        self.window.add_action(&save_sb);

        let w = Rc::downgrade(self);
        let about = gio::SimpleAction::new("about", None);
        about.connect_activate(move |_, _| {
            if let Some(win) = w.upgrade() {
                let dialog = adw::AboutDialog::builder()
                    .application_name("LTerm")
                    .application_icon("utilities-terminal")
                    .version(env!("CARGO_PKG_VERSION"))
                    .developer_name("Laghert")
                    .comments("GPU-accelerated Libadwaita terminal emulator in Rust\nAlso invokable as crystal-term")
                    .website("https://github.com/laghert/LTerm")
                    .build();
                dialog.present(Some(&win.window));
            }
        });
        self.window.add_action(&about);
    }

    fn setup_tab_signals(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.tab_view.connect_selected_page_notify(move |tv| {
            if let Some(win) = w.upgrade() {
                if let Some(page) = tv.selected_page() {
                    win.window.set_title(Some(&page.title()));
                    if let Some(term) = win.active_terminal() {
                        term.focus();
                    }
                }
            }
        });

        let w = Rc::downgrade(self);
        self.tab_view.connect_close_page(move |tv, page| {
            let Some(win) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let name = page.child().widget_name();
            let id: Option<u32> = name.strip_prefix("tab-").and_then(|s| s.parse().ok());

            let has_running = id
                .and_then(|i| {
                    win.tabs
                        .borrow()
                        .get(&i)
                        .map(|t| t.panes.values().any(|p| p.session.has_foreground_process()))
                })
                .unwrap_or(false);

            if win.config.borrow().confirm_close_running && has_running {
                let dialog = adw::AlertDialog::builder()
                    .heading("Close Terminal?")
                    .body("A process is still running in this tab. Closing it will terminate the process.")
                    .build();
                dialog.add_response("cancel", "Cancel");
                dialog.add_response("close", "Close");
                dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
                dialog.set_default_response(Some("cancel"));
                dialog.set_close_response("cancel");

                let tv_clone = tv.clone();
                let page_clone = page.clone();
                let tabs_clone = win.tabs.clone();
                let win_clone = win.window.clone();
                dialog.choose(Some(&win.window), None::<&gio::Cancellable>, move |resp| {
                    let confirm = resp == "close";
                    if confirm {
                        if let Some(i) = id {
                            tabs_clone.borrow_mut().remove(&i);
                        }
                    }
                    tv_clone.close_page_finish(&page_clone, confirm);
                    if confirm && tv_clone.n_pages() == 0 {
                        win_clone.close();
                    }
                });
                return glib::Propagation::Stop;
            }

            if let Some(i) = id {
                win.tabs.borrow_mut().remove(&i);
            }
            tv.close_page_finish(page, true);
            if tv.n_pages() == 0 {
                win.window.close();
            }
            glib::Propagation::Stop
        });

        let w = Rc::downgrade(self);
        self.tab_overview.connect_create_tab(move |_| {
            let win = w.upgrade().expect("Window alive");
            win.add_tab(None, None);
            win.tab_view.selected_page().expect("Page created")
        });
    }

    fn setup_search_signals(
        self: &Rc<Self>,
        prev_btn: &gtk4::Button,
        next_btn: &gtk4::Button,
        count_label: &gtk4::Label,
    ) {
        let update_label = |label: &gtk4::Label, query: &str, res: Option<(usize, usize)>| {
            if query.is_empty() {
                label.set_label("");
            } else if let Some((idx, total)) = res {
                label.set_label(&format!("{idx} / {total}"));
            } else {
                label.set_label("0 / 0");
            }
        };

        let w = Rc::downgrade(self);
        let label_c = count_label.clone();
        self.search_entry.connect_search_changed(move |entry| {
            if let Some(win) = w.upgrade() {
                let q = entry.text();
                if let Some(term) = win.active_terminal() {
                    let res = term.search_and_highlight(&q, true, false);
                    update_label(&label_c, &q, res);
                }
            }
        });

        let w = Rc::downgrade(self);
        let entry_c = self.search_entry.clone();
        let label_c = count_label.clone();
        next_btn.connect_clicked(move |_| {
            if let Some(win) = w.upgrade() {
                let q = entry_c.text();
                if let Some(term) = win.active_terminal() {
                    let res = term.search_and_highlight(&q, true, true);
                    update_label(&label_c, &q, res);
                }
            }
        });

        let w = Rc::downgrade(self);
        let entry_c = self.search_entry.clone();
        let label_c = count_label.clone();
        prev_btn.connect_clicked(move |_| {
            if let Some(win) = w.upgrade() {
                let q = entry_c.text();
                if let Some(term) = win.active_terminal() {
                    let res = term.search_and_highlight(&q, false, true);
                    update_label(&label_c, &q, res);
                }
            }
        });

        // Handle Enter (next match) and Shift+Enter (previous match) in search entry
        let search_key = gtk4::EventControllerKey::new();
        let w = Rc::downgrade(self);
        let entry_c = self.search_entry.clone();
        let label_c = count_label.clone();
        search_key.connect_key_pressed(move |_, keyval, _, state| {
            if matches!(keyval, gdk::Key::Return | gdk::Key::KP_Enter) {
                let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
                if let Some(win) = w.upgrade() {
                    let q = entry_c.text();
                    if let Some(term) = win.active_terminal() {
                        let res = term.search_and_highlight(&q, !shift, true);
                        update_label(&label_c, &q, res);
                    }
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.search_entry.add_controller(search_key);

        let w = Rc::downgrade(self);
        let label_c = count_label.clone();
        self.search_bar.connect_search_mode_enabled_notify(move |bar| {
            if !bar.is_search_mode() {
                label_c.set_label("");
                if let Some(win) = w.upgrade() {
                    if let Some(term) = win.active_terminal() {
                        term.clear_search();
                        term.focus();
                    }
                }
            }
        });
    }

    fn setup_shortcuts(self: &Rc<Self>) {
        let ctrl = gtk4::EventControllerKey::new();
        ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let w = Rc::downgrade(self);

        ctrl.connect_key_pressed(move |_, keyval, _, state| {
            let Some(win) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let ctrl_down = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift_down = state.contains(gdk::ModifierType::SHIFT_MASK);
            let alt_down = state.contains(gdk::ModifierType::ALT_MASK);

            if keyval == gdk::Key::F11 {
                if win.window.is_fullscreen() {
                    win.window.unfullscreen();
                } else {
                    win.window.fullscreen();
                }
                return glib::Propagation::Stop;
            }

            if ctrl_down && shift_down {
                match keyval {
                    gdk::Key::T | gdk::Key::t => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.new-tab", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::D | gdk::Key::d => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.split-horizontal", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::E | gdk::Key::e => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.split-vertical", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::X | gdk::Key::x => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.close-pane", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::O | gdk::Key::o => {
                        win.cycle_pane(true);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::W | gdk::Key::w => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.close-tab", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::N | gdk::Key::n => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.new-window", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::F | gdk::Key::f => {
                        let active = win.search_bar.is_search_mode();
                        win.search_bar.set_search_mode(!active);
                        if !active {
                            win.search_entry.grab_focus();
                        }
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::P | gdk::Key::p => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.command-palette", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::S | gdk::Key::s => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.save-scrollback", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::question => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.shortcuts", None).ok();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }

            if ctrl_down && !shift_down && !alt_down {
                match keyval {
                    gdk::Key::comma => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.preferences", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.zoom-in", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::minus | gdk::Key::KP_Subtract => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.zoom-out", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::_0 | gdk::Key::KP_0 => {
                        gtk4::prelude::WidgetExt::activate_action(&win.window, "win.zoom-reset", None).ok();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Tab => {
                        win.tab_view.select_next_page();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }

            if ctrl_down && shift_down && (keyval == gdk::Key::ISO_Left_Tab || keyval == gdk::Key::Tab) {
                win.tab_view.select_previous_page();
                return glib::Propagation::Stop;
            }

            if alt_down && !ctrl_down {
                match keyval {
                    gdk::Key::Left => {
                        win.focus_pane_direction(-1.0, 0.0);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Right => {
                        win.focus_pane_direction(1.0, 0.0);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Up => {
                        win.focus_pane_direction(0.0, -1.0);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Down => {
                        win.focus_pane_direction(0.0, 1.0);
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
                let idx = match keyval {
                    gdk::Key::_1 => Some(0),
                    gdk::Key::_2 => Some(1),
                    gdk::Key::_3 => Some(2),
                    gdk::Key::_4 => Some(3),
                    gdk::Key::_5 => Some(4),
                    gdk::Key::_6 => Some(5),
                    gdk::Key::_7 => Some(6),
                    gdk::Key::_8 => Some(7),
                    gdk::Key::_9 => Some(8),
                    _ => None,
                };
                if let Some(i) = idx {
                    if i < win.tab_view.n_pages() {
                        let page = win.tab_view.nth_page(i);
                        win.tab_view.set_selected_page(&page);
                        return glib::Propagation::Stop;
                    }
                }
            }

            glib::Propagation::Proceed
        });

        self.window.add_controller(ctrl);
    }
}
