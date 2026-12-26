// Foco: la Sala a pantalla completa. Si nadie toca nada, quedan la portada, los textos y la letra.

use super::buscar::Buscar;
use super::sala::Sala;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const IDLE: Duration = Duration::from_millis(2500);

struct Inner {
    window: glib::WeakRef<gtk::ApplicationWindow>,
    /// La barra y los cuartos: con todo escondido no reciben el puntero, y manda el cursor de la ventana.
    content: gtk::Box,
    sala: Sala,
    buscar: Buscar,
    room: gtk::ToggleButton,
    shelf: gtk::ToggleButton,
    on: Cell<bool>,
    /// Se entró desde la Colección.
    away: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    pointer: Cell<(f64, f64)>,
}

#[derive(Clone)]
pub struct Foco(Rc<Inner>);

impl Foco {
    pub fn new(
        window: &gtk::ApplicationWindow,
        content: &gtk::Box,
        sala: &Sala,
        buscar: &Buscar,
        [room, shelf]: [&gtk::ToggleButton; 2],
    ) -> Foco {
        let foco = Foco(Rc::new(Inner {
            window: window.downgrade(),
            content: content.clone(),
            sala: sala.clone(),
            buscar: buscar.clone(),
            room: room.clone(),
            shelf: shelf.clone(),
            on: Cell::new(false),
            away: Cell::new(false),
            timer: RefCell::default(),
            pointer: Cell::default(),
        }));

        // Cualquier señal de ratón o teclado trae de vuelta lo escondido.
        let input = gtk::EventControllerLegacy::new();
        input.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&foco.0);
        input.connect_event(move |_, event| {
            use gdk::EventType as Type;
            let Some(ui) = weak.upgrade().filter(|ui| ui.on.get()) else { return glib::Propagation::Proceed };
            let used = match event.event_type() {
                // Sin moverse no cuenta.
                Type::MotionNotify => event.position().is_some_and(|at| ui.pointer.replace(at) != at),
                Type::ButtonPress | Type::KeyPress | Type::Scroll | Type::TouchBegin | Type::TouchUpdate => true,
                _ => false,
            };
            if used {
                Foco(ui).wake();
            }
            glib::Propagation::Proceed
        });
        window.add_controller(input);

        // El escritorio puede sacar la ventana de pantalla completa por su cuenta.
        let weak = Rc::downgrade(&foco.0);
        window.connect_fullscreened_notify(move |window| {
            if let Some(ui) = weak.upgrade()
                && !window.is_fullscreen()
            {
                Foco(ui).leave(true);
            }
        });
        // Irse a otro cuarto también es salir de Foco.
        let weak = Rc::downgrade(&foco.0);
        shelf.connect_toggled(move |shelf| {
            if let Some(ui) = weak.upgrade()
                && shelf.is_active()
            {
                Foco(ui).leave(false);
            }
        });
        foco
    }

    pub fn is_on(&self) -> bool {
        self.0.on.get()
    }

    pub fn toggle(&self) {
        if self.is_on() {
            return self.leave(true);
        }
        let ui = &self.0;
        let Some(window) = ui.window.upgrade() else { return };
        ui.away.set(ui.shelf.is_active());
        ui.room.set_active(true);
        ui.on.set(true);
        window.add_css_class("focus");
        ui.sala.set_focus_mode(true);
        window.fullscreen();
        if !ui.buscar.is_open() {
            // Sin un botón enfocado a la vista, todo se puede esconder.
            gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        }
        self.wake();
    }

    /// `back`: regresar al cuarto desde el que se entró.
    pub fn leave(&self, back: bool) {
        let ui = &self.0;
        if !ui.on.replace(false) {
            return;
        }
        self.stop_timer();
        self.hide(false);
        let Some(window) = ui.window.upgrade() else { return };
        window.remove_css_class("focus");
        window.remove_css_class("large");
        ui.sala.set_focus_mode(false);
        window.unfullscreen();
        if back && ui.away.get() {
            ui.shelf.set_active(true);
        }
    }

    fn stop_timer(&self) {
        if let Some(id) = self.0.timer.take() {
            id.remove();
        }
    }

    fn wake(&self) {
        self.stop_timer();
        self.hide(false);
        let weak = Rc::downgrade(&self.0);
        let id = glib::timeout_add_local_once(IDLE, move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.timer.take();
            let Some(window) = ui.window.upgrade() else { return };
            // Con el foco del teclado en un control a la vista no se esconde nada.
            let focused = gtk::prelude::GtkWindowExt::focus(&window).is_some() && window.gets_focus_visible();
            if !focused && !ui.buscar.is_open() {
                Foco(ui).hide(true);
            }
        });
        self.0.timer.replace(Some(id));
    }

    fn hide(&self, hidden: bool) {
        let ui = &self.0;
        let Some(window) = ui.window.upgrade() else { return };
        if window.has_css_class("idle") == hidden {
            return;
        }
        if hidden {
            window.add_css_class("idle");
        } else {
            window.remove_css_class("idle");
        }
        ui.content.set_can_target(!hidden);
        window.set_cursor_from_name(hidden.then_some("none"));
    }
}
