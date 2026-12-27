//! Ustawienia na jednej karcie; każda zmiana działa od razu.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::config::Config;
use crate::themes::Theme;
use crate::ui::sheet::{Sheets, card};

type Apply = Rc<dyn Fn()>;

fn row(title: &str, control: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let b = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    b.append(&gtk4::Label::builder().label(title).xalign(0.0).hexpand(true).build());
    control.set_valign(gtk4::Align::Center);
    b.append(control);
    b
}

pub fn show(sheets: &Sheets, config: Rc<RefCell<Config>>, apply: Apply) {
    let now = config.borrow().clone();
    let change = {
        let config = config.clone();
        move |f: &dyn Fn(&mut Config)| {
            {
                let mut cfg = config.borrow_mut();
                f(&mut cfg);
                let _ = cfg.save();
            }
            apply();
        }
    };
    let change = Rc::new(change);
    let c = card(460);
    c.append(&gtk4::Label::builder().label("Ustawienia").xalign(0.0).css_classes(["heading"]).build());

    let themes = Theme::all_themes();
    let names: Vec<&str> = themes.iter().map(|t| t.name.as_str()).collect();
    let dd = gtk4::DropDown::from_strings(&names);
    dd.set_selected(themes.iter().position(|t| t.id == now.theme_id).unwrap_or(0) as u32);
    let (ch, ids) = (change.clone(), themes.iter().map(|t| t.id.clone()).collect::<Vec<_>>());
    dd.connect_selected_notify(move |d| {
        if let Some(id) = ids.get(d.selected() as usize) {
            ch(&|cfg| cfg.set_theme_id(id.clone()));
        }
    });
    c.append(&row("Motyw", &dd));

    let font = gtk4::Entry::builder().text(&now.font_family).build();
    let ch = change.clone();
    font.connect_activate(move |e| {
        let v = e.text().to_string();
        ch(&|cfg| cfg.font_family = v.clone());
    });
    c.append(&row("Czcionka (Enter zatwierdza)", &font));

    let size = gtk4::SpinButton::with_range(6.0, 48.0, 0.5);
    size.set_digits(1);
    size.set_value(now.font_size as f64);
    let ch = change.clone();
    size.connect_value_changed(move |s| {
        let v = s.value() as f32;
        ch(&|cfg| cfg.font_size = v);
    });
    c.append(&row("Rozmiar czcionki", &size));

    let opacity = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.3, 1.0, 0.01);
    opacity.set_value(now.background_opacity as f64);
    opacity.set_size_request(180, -1);
    let ch = change.clone();
    opacity.connect_value_changed(move |s| {
        let v = s.value() as f32;
        ch(&|cfg| cfg.background_opacity = v);
    });
    c.append(&row("Krycie tła", &opacity));

    let shell = gtk4::Entry::builder().text(&now.custom_shell).placeholder_text("domyślna").build();
    let ch = change.clone();
    shell.connect_changed(move |e| {
        let v = e.text().to_string();
        ch(&|cfg| cfg.custom_shell = v.clone());
    });
    c.append(&row("Powłoka (dla nowych kart)", &shell));

    let toggles: [(&str, bool, fn(&mut Config, bool)); 5] = [
        ("Przywracaj karty, podziały i bloki (zapisuje wyjście)", now.restore_session, |c, v| c.restore_session = v),
        ("Pytaj przed zamknięciem działającej karty", now.confirm_close_running, |c, v| c.confirm_close_running = v),
        ("Powiadom o zakończeniu długiego polecenia", now.notify_command_done, |c, v| c.notify_command_done = v),
        ("Przyciski zgody dla Claude Code (nowe karty)", now.claude_buttons, |c, v| c.claude_buttons = v),
        ("Migający kursor", now.cursor_blink, |c, v| c.cursor_blink = v),
    ];
    for (title, value, set) in toggles {
        let sw = gtk4::Switch::builder().active(value).build();
        let ch = change.clone();
        sw.connect_active_notify(move |s| {
            let v = s.is_active();
            ch(&|cfg| set(cfg, v));
        });
        c.append(&row(title, &sw));
    }

    sheets.open(&c);
    dd.grab_focus();
}
