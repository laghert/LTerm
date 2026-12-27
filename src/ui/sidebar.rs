//! Pionowe karty po lewej: agenci osobno na górze, terminale niżej.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, pango};

use crate::ask::Answer;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    None,
    Working,
    Waiting,
    Error,
    Done,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub id: u32,
    pub title: String,
    pub subtitle: String,
    pub agent: bool,
    pub status: Status,
    pub selected: bool,
    /// Czekająca prośba o zgodę: treść i czy wolno ją zatwierdzić stąd.
    pub ask: Option<(u32, String, bool)>,
}

pub struct Callbacks {
    pub select: Box<dyn Fn(u32)>,
    pub close: Box<dyn Fn(u32)>,
    pub answer: Box<dyn Fn(u32, String, Answer)>,
    pub changes: Box<dyn Fn(u32)>,
}

/// Karta prośby o zgodę pod kartą agenta.
fn ask_card(tab: u32, pane: u32, text: &str, complete: bool, cb: &Rc<Callbacks>) -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    card.add_css_class("lt-askcard");
    card.append(&gtk4::Label::builder().label("Claude chce użyć:").xalign(0.0).css_classes(["lt-dim"]).build());
    card.append(
        &gtk4::Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .max_width_chars(24)
            .css_classes(["lt-asktext"])
            .build(),
    );
    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let button = |label: &str, class: &str| {
        let b = gtk4::Button::builder().label(label).focus_on_click(false).css_classes(["lt-button"]).build();
        if !class.is_empty() {
            b.add_css_class(class);
        }
        buttons.append(&b);
        b
    };
    let mut answers = Vec::new();
    if complete {
        answers.push((button("Zezwól", "lt-primary"), Answer::Allow));
    }
    answers.push((button("Odrzuć", ""), Answer::Deny));
    for (b, answer) in answers {
        let (c, text) = (cb.clone(), text.to_string());
        b.connect_clicked(move |_| (c.answer)(pane, text.clone(), answer));
    }
    let c = cb.clone();
    button("Zobacz", "").connect_clicked(move |_| (c.select)(tab));
    card.append(&buttons);
    card
}

fn row(item: &Item, cb: &Rc<Callbacks>) -> gtk4::Button {
    let icon = if item.agent {
        gtk4::Label::builder().label("✦").css_classes(["lt-accent"]).build().upcast::<gtk4::Widget>()
    } else {
        gtk4::Image::from_icon_name("utilities-terminal-symbolic").upcast()
    };
    let text = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    text.set_hexpand(true);
    for (s, class) in [(&item.title, ""), (&item.subtitle, "lt-dim")] {
        let l = gtk4::Label::builder().label(s).xalign(0.0).ellipsize(pango::EllipsizeMode::End).max_width_chars(20).build();
        if !class.is_empty() {
            l.add_css_class(class);
        }
        text.append(&l);
    }
    let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    line.append(&icon);
    line.append(&text);
    let (mark, class, tip) = match item.status {
        Status::None => ("", "lt-working", ""),
        Status::Working => ("●", "lt-working", "Pracuje"),
        Status::Waiting => ("●", "lt-waiting", "Czeka na Ciebie"),
        Status::Error => ("●", "lt-error", "Błąd"),
        Status::Done => ("✔", "lt-done", "Gotowe"),
    };
    let dot = gtk4::Label::builder().label(mark).css_classes(["lt-dot", class]).build();
    if !tip.is_empty() {
        dot.set_tooltip_text(Some(tip));
    }
    line.append(&dot);
    if item.agent {
        let changes = gtk4::Button::builder()
            .icon_name("document-properties-symbolic")
            .tooltip_text("Zmiany w repozytorium")
            .focus_on_click(false)
            .css_classes(["lt-icon"])
            .build();
        let (c, id) = (cb.clone(), item.id);
        changes.connect_clicked(move |_| (c.changes)(id));
        line.append(&changes);
    }
    let close = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text("Zamknij kartę")
        .focus_on_click(false)
        .css_classes(["lt-icon"])
        .opacity(0.0)
        .build();
    line.append(&close);

    let button = gtk4::Button::builder().child(&line).focus_on_click(false).css_classes(["lt-tab"]).build();
    if item.agent {
        button.add_css_class("lt-agent");
    }
    if item.selected {
        button.add_css_class("lt-selected");
    }
    let id = item.id;
    let c = cb.clone();
    button.connect_clicked(move |_| (c.select)(id));
    let c = cb.clone();
    close.connect_clicked(move |_| (c.close)(id));

    let hover = gtk4::EventControllerMotion::new();
    let x = close.clone();
    hover.connect_enter(move |_, _, _| x.set_opacity(1.0));
    let x = close.clone();
    hover.connect_leave(move |_| x.set_opacity(0.0));
    button.add_controller(hover);

    let middle = gtk4::GestureClick::builder().button(gdk::BUTTON_MIDDLE).build();
    let c = cb.clone();
    middle.connect_pressed(move |_, _, _, _| (c.close)(id));
    button.add_controller(middle);
    button
}

/// Przebudowuje listę. Wołane tylko, gdy coś się zmieniło.
pub fn fill(list: &gtk4::Box, items: &[Item], cb: &Rc<Callbacks>) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    for (agents, heading) in [(true, "AGENCI"), (false, "TERMINALE")] {
        let mut group = items.iter().filter(|i| i.agent == agents).peekable();
        if group.peek().is_none() {
            continue;
        }
        list.append(&gtk4::Label::builder().label(heading).xalign(0.0).css_classes(["lt-heading"]).build());
        for item in group {
            list.append(&row(item, cb));
            if let Some((pane, text, complete)) = &item.ask {
                list.append(&ask_card(item.id, *pane, text, *complete, cb));
            }
        }
    }
}
