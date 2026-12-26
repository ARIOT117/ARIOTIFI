// La pastilla compacta: lo que suena cuando no se está en la Sala.

use super::Command;
use super::sala::{self, Sala};
use crate::paint;
use gtk::prelude::*;
use gtk::{accessible, cairo, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

struct Inner {
    root: gtk::Box,
    thumb: gtk::Image,
    blank: gtk::DrawingArea,
    title: gtk::Label,
    open: gtk::Button,
    play_face: gtk::DrawingArea,
    play: gtk::Button,
    next: gtk::Button,
    line: gtk::DrawingArea,
    sala: Sala,
    /// Se está en otro cuarto.
    away: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Canción, si suena y segundo pintados.
    drawn: RefCell<Option<(String, bool, u64)>>,
}

#[derive(Clone)]
pub struct Pastilla(Rc<Inner>);

impl Pastilla {
    pub fn new(sala: &Sala, go_to_sala: impl Fn() + 'static) -> Pastilla {
        let thumb = gtk::Image::builder().pixel_size(26).build();
        thumb.add_css_class("thumb");
        thumb.set_overflow(gtk::Overflow::Hidden);
        let blank = gtk::DrawingArea::builder().content_width(26).content_height(26).build();
        blank.set_draw_func(|_, cr, width, height| {
            let _ = paint::note(cr, width.into(), height.into());
        });
        let art = gtk::Overlay::builder().child(&blank).build();
        art.add_overlay(&thumb);
        let title = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(22)
            .xalign(0.0)
            .build();
        title.add_css_class("pill-title");
        let face = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        face.append(&art);
        face.append(&title);
        let open = gtk::Button::builder().child(&face).build();
        open.add_css_class("title-link");
        open.connect_clicked(move |_| go_to_sala());

        let play_face = gtk::DrawingArea::builder().content_width(26).content_height(26).build();
        let play = gtk::Button::builder().child(&play_face).valign(gtk::Align::Center).build();
        play.add_css_class("play");
        let next = sala::flat(sala::NEXT, "Siguiente", 26, 18);
        next.add_css_class("strong");

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.append(&open);
        row.append(&play);
        row.append(&next);
        let line = gtk::DrawingArea::builder()
            .content_height(2)
            .margin_top(3)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("pill");
        root.set_valign(gtk::Align::Center);
        root.set_visible(false);
        root.append(&row);
        root.append(&line);

        let pill = Pastilla(Rc::new(Inner {
            root,
            thumb,
            blank,
            title,
            open,
            play_face,
            play,
            next: next.clone(),
            line,
            sala: sala.clone(),
            away: Cell::new(false),
            timer: RefCell::default(),
            drawn: RefCell::default(),
        }));
        let weak = Rc::downgrade(&pill.0);
        pill.0.play_face.set_draw_func(move |_, cr, width, height| {
            if let Some(ui) = weak.upgrade() {
                let _ = paint::play(cr, width.into(), height.into(), ui.sala.playing(), 0.0, 1.0);
            }
        });
        let weak = Rc::downgrade(&pill.0);
        pill.0.line.set_draw_func(move |_, cr, width, height| {
            let Some(ui) = weak.upgrade() else { return };
            let duration = ui.sala.current().map_or(0, |t| t.duration_ms);
            let done = if duration == 0 { 0.0 } else { ui.sala.position_ms() as f64 / duration as f64 };
            // Extremos redondeados: el trazo se mete medio grosor por cada lado.
            let (end, length) = (f64::from(height) / 2.0, f64::from(width - height));
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_line_width(height.into());
            for (alpha, part) in [(0.18, 1.0), (1.0, done.min(1.0))] {
                cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
                cr.move_to(end, end);
                cr.line_to(end + length * part, end);
                let _ = cr.stroke();
            }
        });
        for (button, command) in [(&pill.0.play, Command::PlayPause), (&next, Command::Next)] {
            let sala = sala.clone();
            button.connect_clicked(move |_| sala.send(command));
        }
        pill
    }

    pub fn root(&self) -> &gtk::Box {
        &self.0.root
    }

    pub fn set_away(&self, away: bool) {
        self.0.away.set(away);
        self.update();
    }

    /// El botón y la línea, solo si cambió lo que se ve.
    fn repaint(&self) {
        let ui = &self.0;
        let now = ui.sala.current().map(|t| (t.uri, ui.sala.playing(), ui.sala.position_ms() / 1000));
        if *ui.drawn.borrow() != now {
            ui.drawn.replace(now);
            ui.play_face.queue_draw();
            ui.line.queue_draw();
        }
    }

    pub fn update(&self) {
        let ui = &self.0;
        let track = ui.sala.current();
        let shown = ui.away.get() && track.is_some();
        ui.root.set_visible(shown);
        ui.next.set_sensitive(!ui.sala.resting());
        if let Some(t) = track.filter(|_| shown) {
            ui.title.set_label(&t.title);
            let name = format!("Ir a la Sala: {}", t.title);
            ui.open.set_tooltip_text(Some(&t.title));
            ui.open.update_property(&[accessible::Property::Label(&name)]);
            let thumb = ui.sala.thumb();
            ui.blank.set_opacity(if thumb.is_some() { 0.0 } else { 1.0 });
            ui.thumb.set_paintable(thumb.as_ref());
            let name = if ui.sala.playing() { "Pausar" } else { "Reproducir" };
            ui.play.set_tooltip_text(Some(name));
            ui.play.update_property(&[accessible::Property::Label(name)]);
            self.repaint();
        } else {
            ui.drawn.take();
        }

        // Una vez por segundo y solo si se ve y suena.
        let needed = shown && ui.sala.playing() && ui.sala.window_visible();
        if needed && ui.timer.borrow().is_none() {
            let weak = Rc::downgrade(&self.0);
            let id = glib::timeout_add_local(Duration::from_secs(1), move || {
                weak.upgrade().map_or(glib::ControlFlow::Break, |ui| {
                    Pastilla(ui.clone()).repaint();
                    ui.sala.refresh();
                    glib::ControlFlow::Continue
                })
            });
            ui.timer.replace(Some(id));
        } else if !needed && let Some(id) = ui.timer.take() {
            id.remove();
        }
    }
}
