use adw::prelude::*;
use libadwaita as adw;

pub fn show_shortcuts_dialog(parent: &adw::ApplicationWindow) {
    let dialog = adw::PreferencesDialog::builder()
        .title("Keyboard Shortcuts")
        .search_enabled(true)
        .build();

    let page = adw::PreferencesPage::builder()
        .title("Shortcuts")
        .icon_name("preferences-desktop-keyboard-shortcuts-symbolic")
        .build();

    let sections: &[(&str, &[(&str, &str)])] = &[
        (
            "Tabs & Windows",
            &[
                ("New Tab", "Ctrl+Shift+T"),
                ("Close Tab", "Ctrl+Shift+W"),
                ("New Window", "Ctrl+Shift+N"),
                ("Next / Previous Tab", "Ctrl+Tab / Ctrl+Shift+Tab"),
                ("Jump to Tab 1–9", "Alt+1 … Alt+9"),
                ("Toggle Fullscreen", "F11"),
            ],
        ),
        (
            "Split Panes",
            &[
                ("Split Right (Horizontal)", "Ctrl+Shift+D"),
                ("Split Down (Vertical)", "Ctrl+Shift+E"),
                ("Close Active Pane", "Ctrl+Shift+X"),
                ("Cycle / Switch Pane", "Ctrl+Shift+O / Alt+Arrows"),
            ],
        ),
        (
            "Terminal & Clipboard",
            &[
                ("Copy Selection", "Ctrl+Shift+C"),
                ("Paste Clipboard", "Ctrl+Shift+V"),
                ("Select All", "Ctrl+Shift+A"),
                ("Find in Terminal", "Ctrl+Shift+F"),
                ("Save Scrollback Log", "Ctrl+Shift+S"),
                ("Open Link / File", "Ctrl+Click"),
            ],
        ),
        (
            "Appearance & App",
            &[
                ("Command Palette", "Ctrl+Shift+P"),
                ("Preferences", "Ctrl+,"),
                ("Keyboard Shortcuts", "Ctrl+?"),
                ("Zoom In / Out / Reset", "Ctrl++ / Ctrl+- / Ctrl+0"),
            ],
        ),
    ];

    for (group_title, items) in sections {
        let group = adw::PreferencesGroup::builder()
            .title(*group_title)
            .build();
        for (label, accel) in *items {
            let row = adw::ActionRow::builder()
                .title(*label)
                .build();
            let badge = gtk4::Label::builder()
                .label(*accel)
                .valign(gtk4::Align::Center)
                .css_classes(["dim-label", "monospace"])
                .build();
            row.add_suffix(&badge);
            group.add(&row);
        }
        page.add(&group);
    }

    dialog.add(&page);
    dialog.present(Some(parent));
}
