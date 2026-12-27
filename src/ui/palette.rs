//! Paleta poleceń: akcje, karty i motywy w jednej liście.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};

use crate::ui::sheet::{Sheets, card};

pub struct Entry {
    pub title: String,
    pub hint: String,
    pub run: Rc<dyn Fn()>,
}

pub fn show(sheets: &Sheets, entries: Vec<Entry>) {
    let entries = Rc::new(entries);
    let search = gtk4::SearchEntry::builder().placeholder_text("Szukaj poleceń, kart i motywów…").build();
    let list = gtk4::ListBox::new();
    for e in entries.iter() {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        row.append(&gtk4::Label::builder().label(&e.title).xalign(0.0).hexpand(true).build());
        row.append(&gtk4::Label::builder().label(&e.hint).css_classes(["lt-dim"]).build());
        list.append(&row);
    }
    let scroll = gtk4::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .min_content_height(360)
        .build();
    let c = card(520);
    c.append(&search);
    c.append(&scroll);

    let query = Rc::new(std::cell::RefCell::new(String::new()));
    let matches = {
        let (entries, query) = (entries.clone(), query.clone());
        move |i: i32| {
            entries.get(i as usize).is_some_and(|e| e.title.to_lowercase().contains(&*query.borrow()))
        }
    };
    let m = matches.clone();
    list.set_filter_func(move |row| m(row.index()));

    let first_match = {
        let (list, n, m) = (list.clone(), entries.len() as i32, matches.clone());
        move || (0..n).find(|&i| m(i)).and_then(|i| list.row_at_index(i))
    };
    list.select_row(first_match().as_ref());

    let (l, first) = (list.clone(), first_match.clone());
    search.connect_search_changed(move |s| {
        *query.borrow_mut() = s.text().to_lowercase();
        l.invalidate_filter();
        l.select_row(first().as_ref());
    });

    let activate = {
        let (sheets, entries) = (sheets.clone(), entries.clone());
        move |i: i32| {
            if let Some(run) = entries.get(i as usize).map(|e| e.run.clone()) {
                sheets.close();
                run();
            }
        }
    };
    let a = activate.clone();
    list.connect_row_activated(move |_, row| a(row.index()));
    let l = list.clone();
    search.connect_activate(move |_| {
        if let Some(row) = l.selected_row() {
            activate(row.index());
        }
    });

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let (l, n) = (list.clone(), entries.len() as i32);
    keys.connect_key_pressed(move |_, key, _, _| {
        let step = match key {
            gdk::Key::Down => 1,
            gdk::Key::Up => -1,
            _ => return glib::Propagation::Proceed,
        };
        let mut i = l.selected_row().map_or(-1, |r| r.index()) + step;
        while (0..n).contains(&i) {
            if matches(i) {
                l.select_row(l.row_at_index(i).as_ref());
                break;
            }
            i += step;
        }
        glib::Propagation::Stop
    });
    search.add_controller(keys);

    sheets.open(&c);
    search.grab_focus();
}
