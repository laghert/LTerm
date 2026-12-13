use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use libadwaita as adw;

use crate::config::Config;
use crate::themes::Theme;

struct PaletteItem {
    title: String,
    subtitle: String,
    shortcut: String,
    action: Box<dyn Fn()>,
}

pub fn show_command_palette(
    parent: &adw::ApplicationWindow,
    config: Rc<RefCell<Config>>,
    on_apply: Rc<dyn Fn()>,
) {
    let dialog = adw::Dialog::builder()
        .title("Command Palette")
        .content_width(540)
        .content_height(440)
        .build();

    let items: Rc<Vec<PaletteItem>> = Rc::new(build_items(parent, &config, &on_apply));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    root.set_margin_start(12);
    root.set_margin_end(12);
    root.set_margin_top(12);
    root.set_margin_bottom(12);

    let search_entry = gtk4::SearchEntry::builder()
        .placeholder_text("Type a command, theme, or profile...")
        .hexpand(true)
        .build();
    root.append(&search_entry);

    let list_box = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::Single)
        .css_classes(["boxed-list"])
        .build();

    let scroller = gtk4::ScrolledWindow::builder()
        .child(&list_box)
        .vexpand(true)
        .hexpand(true)
        .build();
    root.append(&scroller);

    let populate = {
        let list_box = list_box.clone();
        let items = items.clone();
        Rc::new(move |query: &str| {
            while let Some(child) = list_box.first_child() {
                list_box.remove(&child);
            }
            let q = query.trim().to_lowercase();
            let mut first = true;
            for (idx, item) in items.iter().enumerate() {
                if !q.is_empty()
                    && !item.title.to_lowercase().contains(&q)
                    && !item.subtitle.to_lowercase().contains(&q)
                {
                    continue;
                }
                let row = adw::ActionRow::builder()
                    .title(&item.title)
                    .subtitle(&item.subtitle)
                    .activatable(true)
                    .build();
                row.set_widget_name(&format!("pal-{idx}"));
                if !item.shortcut.is_empty() {
                    let badge = gtk4::Label::builder()
                        .label(&item.shortcut)
                        .valign(gtk4::Align::Center)
                        .css_classes(["dim-label", "monospace"])
                        .build();
                    row.add_suffix(&badge);
                }
                list_box.append(&row);
                if first {
                    list_box.select_row(Some(&row));
                    first = false;
                }
            }
        })
    };

    populate("");

    {
        let pop = populate.clone();
        search_entry.connect_search_changed(move |entry| {
            pop(&entry.text());
        });
    }

    {
        let items = items.clone();
        let dlg = dialog.clone();
        list_box.connect_row_activated(move |_, row| {
            if let Some(idx) = row
                .widget_name()
                .strip_prefix("pal-")
                .and_then(|s| s.parse::<usize>().ok())
            {
                if let Some(item) = items.get(idx) {
                    dlg.close();
                    (item.action)();
                }
            }
        });
    }

    {
        let list_box = list_box.clone();
        search_entry.connect_activate(move |_| {
            if let Some(row) = list_box.selected_row() {
                row.activate();
            }
        });
    }

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&root));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(parent));
    search_entry.grab_focus();
}

fn win_action(win: &adw::ApplicationWindow, name: &str) {
    gtk4::prelude::WidgetExt::activate_action(win, name, None).ok();
}

fn build_items(
    parent: &adw::ApplicationWindow,
    config: &Rc<RefCell<Config>>,
    on_apply: &Rc<dyn Fn()>,
) -> Vec<PaletteItem> {
    let mut out = Vec::new();

    let simple_actions = [
        ("New Tab", "Open a new terminal tab", "Ctrl+Shift+T", "win.new-tab"),
        ("New Window", "Open a new LTerm window", "Ctrl+Shift+N", "win.new-window"),
        ("Split Right", "Split active pane horizontally", "Ctrl+Shift+D", "win.split-horizontal"),
        ("Split Down", "Split active pane vertically", "Ctrl+Shift+E", "win.split-vertical"),
        ("Close Pane", "Close the active terminal pane", "Ctrl+Shift+X", "win.close-pane"),
        ("Close Tab", "Close the current tab", "Ctrl+Shift+W", "win.close-tab"),
        ("Tab Overview", "Show grid of all open tabs", "", "win.tab-overview"),
        ("Save Scrollback Log", "Export terminal history to file", "Ctrl+Shift+S", "win.save-scrollback"),
        ("Preferences", "Open LTerm settings", "Ctrl+,", "win.preferences"),
        ("Keyboard Shortcuts", "View all keyboard shortcuts", "Ctrl+?", "win.shortcuts"),
        ("Zoom In", "Increase font size", "Ctrl++", "win.zoom-in"),
        ("Zoom Out", "Decrease font size", "Ctrl+-", "win.zoom-out"),
        ("Reset Zoom", "Restore default font size", "Ctrl+0", "win.zoom-reset"),
    ];

    for (title, sub, sc, act) in simple_actions {
        let w = parent.clone();
        let act_name = act.to_string();
        out.push(PaletteItem {
            title: title.to_string(),
            subtitle: sub.to_string(),
            shortcut: sc.to_string(),
            action: Box::new(move || win_action(&w, &act_name)),
        });
    }

    // Toggles
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        out.push(PaletteItem {
            title: "Toggle CRT Scanlines".to_string(),
            subtitle: "Enable or disable GPU CRT scanline shader".to_string(),
            shortcut: String::new(),
            action: Box::new(move || {
                {
                    let mut c = cfg.borrow_mut();
                    c.crt_effect = !c.crt_effect;
                    let _ = c.save();
                }
                apply();
            }),
        });
    }
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        out.push(PaletteItem {
            title: "Toggle Crystal Background Shader".to_string(),
            subtitle: "Enable or disable subtle GPU grid shader".to_string(),
            shortcut: String::new(),
            action: Box::new(move || {
                {
                    let mut c = cfg.borrow_mut();
                    c.bg_shader = !c.bg_shader;
                    let _ = c.save();
                }
                apply();
            }),
        });
    }
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        out.push(PaletteItem {
            title: "Toggle Font Ligatures".to_string(),
            subtitle: "Enable or disable JetBrains Mono ligatures".to_string(),
            shortcut: String::new(),
            action: Box::new(move || {
                {
                    let mut c = cfg.borrow_mut();
                    c.enable_ligatures = !c.enable_ligatures;
                    let _ = c.save();
                }
                apply();
            }),
        });
    }

    // Themes
    for theme in Theme::all_themes() {
        let w = parent.clone();
        let id = theme.id.clone();
        out.push(PaletteItem {
            title: format!("Theme: {}", theme.name),
            subtitle: format!("Switch color palette to {}", theme.id),
            shortcut: String::new(),
            action: Box::new(move || {
                gtk4::prelude::WidgetExt::activate_action(
                    &w,
                    "win.set-theme",
                    Some(&id.to_variant()),
                )
                .ok();
            }),
        });
    }

    // Profiles
    for (idx, prof) in config.borrow().profiles.iter().enumerate() {
        let w = parent.clone();
        let i = idx as i32;
        out.push(PaletteItem {
            title: format!("Profile: {}", prof.name),
            subtitle: if prof.shell.is_empty() {
                "Default shell".to_string()
            } else {
                format!("{} {}", prof.shell, prof.command)
            },
            shortcut: String::new(),
            action: Box::new(move || {
                gtk4::prelude::WidgetExt::activate_action(
                    &w,
                    "win.new-tab-profile",
                    Some(&i.to_variant()),
                )
                .ok();
            }),
        });
    }

    out
}
