//! Karty nakładane na okno: paleta poleceń, ustawienia, potwierdzenie.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};

/// Warstwa z jedną kartą naraz. Kliknięcie w tło albo Esc ją zamyka.
#[derive(Clone)]
pub struct Sheets {
    pub layer: gtk4::Box,
    holder: gtk4::Box,
    on_close: Rc<RefCell<Option<Box<dyn Fn()>>>>,
}

impl Sheets {
    pub fn new() -> Self {
        let holder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        holder.set_halign(gtk4::Align::Center);
        holder.set_valign(gtk4::Align::Start);
        holder.set_hexpand(true);
        holder.set_margin_top(60);
        let layer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        layer.add_css_class("lt-scrim");
        layer.append(&holder);
        layer.set_visible(false);
        let sheets = Self { layer, holder, on_close: Rc::new(RefCell::new(None)) };

        let click = gtk4::GestureClick::new();
        let s = sheets.clone();
        click.connect_pressed(move |_, _, x, y| {
            let inside = s
                .holder
                .compute_bounds(&s.layer)
                .is_some_and(|b| b.contains_point(&gtk4::graphene::Point::new(x as f32, y as f32)));
            if !inside {
                s.close();
            }
        });
        sheets.layer.add_controller(click);

        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let s = sheets.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                s.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        sheets.layer.add_controller(keys);
        sheets
    }

    pub fn set_on_close(&self, f: impl Fn() + 'static) {
        *self.on_close.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_open(&self) -> bool {
        self.layer.is_visible()
    }

    pub fn open(&self, card: &impl IsA<gtk4::Widget>) {
        self.clear();
        self.holder.append(card);
        self.layer.set_visible(true);
        calcite::motion::fade_in(&self.layer);
    }

    fn clear(&self) {
        while let Some(c) = self.holder.first_child() {
            self.holder.remove(&c);
        }
    }

    pub fn close(&self) {
        if !self.is_open() {
            return;
        }
        self.layer.set_visible(false);
        self.clear();
        if let Some(f) = self.on_close.borrow().as_ref() {
            f();
        }
    }
}

pub fn card(width: i32) -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    card.add_css_class("lt-sheet");
    card.set_size_request(width, -1);
    card
}
