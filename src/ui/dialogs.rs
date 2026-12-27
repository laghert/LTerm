//! Karty dodatków: potwierdzenie, historia poleceń, snippety i zmiany w repozytorium.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use crate::extras::{self, Filter, Snippet};
use crate::ui::sheet::{Sheets, card};

fn heading(text: &str) -> gtk4::Label {
    gtk4::Label::builder().label(text).xalign(0.0).wrap(true).css_classes(["heading"]).build()
}

fn button(label: &str, class: &str) -> gtk4::Button {
    let b = gtk4::Button::builder().label(label).css_classes(["lt-button"]).build();
    if !class.is_empty() {
        b.add_css_class(class);
    }
    b
}

/// Pytanie przed ryzykownym krokiem; `yes` tylko po kliknięciu.
pub fn confirm(sheets: &Sheets, question: &str, detail: &str, action: &str, yes: impl Fn() + 'static) {
    let c = card(460);
    c.append(&heading(question));
    let shown: String = detail.lines().take(12).collect::<Vec<_>>().join("\n");
    let code = gtk4::Label::builder()
        .label(shown.chars().take(800).collect::<String>())
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .css_classes(["lt-mono"])
        .build();
    c.append(&code);
    let more = detail.lines().count().saturating_sub(12);
    if more > 0 {
        c.append(&gtk4::Label::builder().label(format!("… i jeszcze wierszy: {more}")).xalign(0.0).css_classes(["lt-dim"]).build());
    }
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.set_halign(gtk4::Align::End);
    let no = button("Anuluj", "");
    let ok = button(action, "lt-primary");
    row.append(&no);
    row.append(&ok);
    c.append(&row);
    let s = sheets.clone();
    no.connect_clicked(move |_| s.close());
    let s = sheets.clone();
    ok.connect_clicked(move |_| {
        s.close();
        yes();
    });
    sheets.open(&c);
    no.grab_focus();
}

/// Historia z filtrami; wybrane polecenie trafia do `pick`.
pub fn history(sheets: &Sheets, cwd: PathBuf, pick: impl Fn(&str) + 'static) {
    let log = Rc::new(extras::load_log());
    let c = card(640);
    c.append(&heading("Historia poleceń"));
    let search = gtk4::SearchEntry::builder().placeholder_text("Polecenie, katalog albo gałąź…").build();
    let here = gtk4::CheckButton::with_label("Tylko ten katalog");
    let failed = gtk4::CheckButton::with_label("Tylko błędy");
    let filters = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    filters.append(&here);
    filters.append(&failed);
    let list = gtk4::ListBox::new();
    let scroll = gtk4::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .min_content_height(380)
        .build();
    c.append(&search);
    c.append(&filters);
    c.append(&scroll);

    let shown: Rc<RefCell<Vec<String>>> = Rc::default();
    let fill: Rc<dyn Fn()> = {
        let (log, list, search, here, failed, shown) =
            (log, list.clone(), search.clone(), here.clone(), failed.clone(), shown.clone());
        Rc::new(move || {
            while let Some(row) = list.first_child() {
                list.remove(&row);
            }
            let text = search.text();
            let cwd = cwd.display().to_string();
            let filter = Filter {
                text: &text,
                cwd: here.is_active().then_some(cwd.as_str()),
                failed_only: failed.is_active(),
            };
            let mut cmds = shown.borrow_mut();
            cmds.clear();
            for e in extras::filter_log(&log, &filter).into_iter().take(200) {
                let row = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                row.append(&gtk4::Label::builder().label(&e.cmd).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["lt-mono"]).build());
                let mut meta = crate::input::short_path(Path::new(&e.cwd));
                if !e.branch.is_empty() {
                    meta.push_str(&format!("  ⎇ {}", e.branch));
                }
                if e.exit != 0 {
                    meta.push_str(&format!("  ·  kod {}", e.exit));
                }
                row.append(&gtk4::Label::builder().label(&meta).xalign(0.0).css_classes(["lt-dim"]).build());
                list.append(&row);
                cmds.push(e.cmd.clone());
            }
            list.select_row(list.row_at_index(0).as_ref());
        })
    };
    fill();
    let f = fill.clone();
    search.connect_search_changed(move |_| f());
    let f = fill.clone();
    here.connect_toggled(move |_| f());
    failed.connect_toggled(move |_| fill());

    let choose = {
        let sheets = sheets.clone();
        Rc::new(move |i: i32| {
            let cmd = shown.borrow().get(i as usize).cloned();
            if let Some(cmd) = cmd {
                sheets.close();
                pick(&cmd);
            }
        })
    };
    let ch = choose.clone();
    list.connect_row_activated(move |_, row| ch(row.index()));
    let l = list.clone();
    search.connect_activate(move |_| {
        if let Some(row) = l.selected_row() {
            choose(row.index());
        }
    });
    sheets.open(&c);
    search.grab_focus();
}

/// Snippet z parametrami: najpierw pyta o wartości.
pub fn use_snippet(sheets: &Sheets, snippet: Snippet, insert: impl Fn(&str) + 'static) {
    let names = extras::params(&snippet.command);
    if names.is_empty() {
        insert(&snippet.command);
        return;
    }
    let c = card(460);
    c.append(&heading(&snippet.name));
    c.append(&gtk4::Label::builder().label(&snippet.command).xalign(0.0).wrap(true).css_classes(["lt-mono", "lt-dim"]).build());
    let entries: Vec<(String, gtk4::Entry)> = names
        .into_iter()
        .map(|n| {
            let e = gtk4::Entry::builder().placeholder_text(&n).activates_default(false).build();
            c.append(&e);
            (n, e)
        })
        .collect();
    let ok = button("Wstaw", "lt-primary");
    ok.set_halign(gtk4::Align::End);
    c.append(&ok);
    let entries = Rc::new(entries);
    let done = {
        let (sheets, entries) = (sheets.clone(), entries.clone());
        Rc::new(move || {
            let values: Vec<(String, String)> =
                entries.iter().map(|(n, e)| (n.clone(), e.text().to_string())).collect();
            sheets.close();
            insert(&extras::fill_params(&snippet.command, &values));
        })
    };
    let d = done.clone();
    ok.connect_clicked(move |_| d());
    for (_, e) in entries.iter() {
        let d = done.clone();
        e.connect_activate(move |_| d());
    }
    sheets.open(&c);
    if let Some((_, e)) = entries.first() {
        e.grab_focus();
    }
}

pub fn save_snippet(sheets: &Sheets, command: String) {
    let c = card(460);
    c.append(&heading("Zapisz jako snippet"));
    let name = gtk4::Entry::builder().placeholder_text("Nazwa").build();
    let cmd = gtk4::Entry::builder().text(&command).css_classes(["lt-mono"]).build();
    c.append(&name);
    c.append(&cmd);
    c.append(&gtk4::Label::builder().label("Parametry wpisz jako {{nazwa}}.").xalign(0.0).css_classes(["lt-dim"]).build());
    let ok = button("Zapisz", "lt-primary");
    ok.set_halign(gtk4::Align::End);
    c.append(&ok);
    let (s, n) = (sheets.clone(), name.clone());
    ok.connect_clicked(move |_| {
        let snippet = Snippet { name: n.text().trim().to_string(), command: cmd.text().to_string() };
        if snippet.name.is_empty() {
            n.grab_focus();
            return;
        }
        match extras::add_snippet(snippet) {
            Ok(()) => s.close(),
            Err(e) => log::error!("Nie zapisano snippetu: {e}"),
        }
    });
    sheets.open(&c);
    name.grab_focus();
}

fn diff_markup(text: &str) -> String {
    text.lines()
        .take(600)
        .map(|l| {
            let e = glib::markup_escape_text(l);
            match l.chars().next() {
                Some('+') => format!("<span foreground='#78dc96'>{e}</span>"),
                Some('-') => format!("<span foreground='#f7768e'>{e}</span>"),
                Some('@') => format!("<span foreground='#c4b5fd'>{e}</span>"),
                _ => e.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Niezapisane w gicie zmiany w katalogu karty. Tylko odczyt.
pub fn changes(sheets: &Sheets, dir: PathBuf) {
    let c = card(720);
    c.append(&heading("Niezatwierdzone zmiany w repozytorium"));
    let body = gtk4::Label::builder().label("Czytam…").xalign(0.0).yalign(0.0).selectable(true).css_classes(["lt-mono"]).build();
    let scroll = gtk4::ScrolledWindow::builder().child(&body).min_content_height(420).build();
    c.append(&scroll);
    sheets.open(&c);
    glib::spawn_future_local(async move {
        let text = gio::spawn_blocking(move || {
            let git = |args: &[&str]| {
                std::process::Command::new("git")
                    // repozytorium nie może przy okazji uruchomić własnych programów
                    .args(["-c", "core.fsmonitor=false"])
                    .arg("-C")
                    .arg(&dir)
                    .args(args)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            };
            match git(&["status", "--short"]) {
                None => "To nie jest repozytorium git.".to_string(),
                Some(s) if s.is_empty() => "Brak zmian.".to_string(),
                Some(s) => format!(
                    "{s}\n{}",
                    git(&["diff", "--no-ext-diff", "--no-textconv", "HEAD"]).unwrap_or_default()
                ),
            }
        })
        .await
        .unwrap_or_else(|_| "Nie udało się odczytać.".to_string());
        body.set_markup(&diff_markup(&text));
    });
}
