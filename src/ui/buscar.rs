// Buscar: una capa sobre el cuarto en el que se esté.

/// Número de la última petición; las respuestas de las anteriores se descartan.
#[derive(Default)]
pub struct Latest(u64);

impl Latest {
    pub fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }

    pub fn is_current(&self, id: u64) -> bool {
        id == self.0
    }
}

/// Qué respuesta se espera y si ya se pidió reproducirla.
#[derive(Default)]
struct Flow {
    latest: Latest,
    /// Lo que se ve es del texto de ahora.
    ready: bool,
    enter: bool,
}

impl Flow {
    fn typed(&mut self) -> u64 {
        (self.ready, self.enter) = (false, false);
        self.latest.next()
    }

    /// `None` si ya no sirve; si sirve, si hay un Enter esperándola.
    fn arrive(&mut self, id: u64) -> Option<bool> {
        if !self.latest.is_current(id) {
            return None;
        }
        self.ready = true;
        Some(std::mem::take(&mut self.enter))
    }

    /// `true` si se puede reproducir ya; si no, queda pendiente.
    fn enter(&mut self) -> bool {
        self.enter |= !self.ready;
        self.ready
    }
}

use super::disco::song_row;
use super::portadas::Covers;
use super::{Track, muestra, textos};
use crate::api::{self, ApiError};
use crate::paint;
use gtk::prelude::*;
use gtk::{accessible, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WAIT: Duration = Duration::from_millis(250);
/// Lo que devuelve la búsqueda a lo sumo.
const ROWS: usize = 10;

/// Reproduce `uri`, una de las encontradas; si no se puede, dice por qué.
type Play = Box<dyn Fn(&[Track], &str) -> Result<(), &'static str>>;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    None,
    Retry,
    Login,
}

struct Row {
    row: gtk::ListBoxRow,
    image: gtk::Image,
    title: gtk::Label,
    artist: gtk::Label,
    time: gtk::Label,
    place: u32,
}

struct Inner {
    root: gtk::Box,
    entry: gtk::Entry,
    scroll: gtk::ScrolledWindow,
    list: gtk::ListBox,
    rows: Vec<Row>,
    message: gtk::Label,
    button: gtk::Button,
    action: Cell<Action>,
    covers: Covers,
    demo: bool,
    tracks: RefCell<Vec<Track>>,
    flow: RefCell<Flow>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Dónde estaba el foco al abrir.
    back: glib::WeakRef<gtk::Widget>,
    play: RefCell<Option<Play>>,
    login: RefCell<Option<Box<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Buscar(Rc<Inner>);

impl Buscar {
    pub fn new(demo: bool) -> Buscar {
        let entry = gtk::Entry::builder().placeholder_text("Canción o artista").max_length(250).build();
        entry.update_property(&[accessible::Property::Label("Buscar canciones")]);
        let list = gtk::ListBox::new();
        list.add_css_class("results");
        list.update_property(&[accessible::Property::Label("Resultados")]);
        let covers = Covers::default();
        let rows: Vec<Row> = (0..ROWS)
            .map(|_| {
                let blank = gtk::DrawingArea::builder().content_width(40).content_height(40).build();
                blank.set_draw_func(|_, cr, width, height| {
                    let _ = paint::note(cr, width.into(), height.into());
                });
                let image = gtk::Image::builder().pixel_size(40).build();
                image.add_css_class("thumb");
                image.set_overflow(gtk::Overflow::Hidden);
                let art = gtk::Overlay::builder().child(&blank).valign(gtk::Align::Center).build();
                art.add_overlay(&image);
                let (child, title, artist, time) = song_row(&art);
                // Sin foco propio: las flechas eligen sin salir del campo.
                let row = gtk::ListBoxRow::builder().child(&child).focusable(false).visible(false).build();
                list.append(&row);
                Row { row, image, title, artist, time, place: covers.place() }
            })
            .collect();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .margin_top(10)
            .visible(false)
            .child(&list)
            .build();
        let message = gtk::Label::builder()
            .wrap(true)
            .max_width_chars(40)
            .justify(gtk::Justification::Center)
            .margin_top(18)
            .visible(false)
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        message.add_css_class("secondary");
        let button = gtk::Button::builder().halign(gtk::Align::Center).margin_top(12).visible(false).build();
        button.add_css_class("retry");

        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("finder");
        panel.set_halign(gtk::Align::Center);
        panel.set_valign(gtk::Align::Start);
        panel.set_vexpand(true);
        panel.set_size_request(600, -1);
        panel.set_margin_top(48);
        panel.set_margin_bottom(24);
        panel.append(&entry);
        panel.append(&scroll);
        panel.append(&message);
        panel.append(&button);

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Dialog)
            .visible(false)
            .build();
        root.add_css_class("scrim");
        root.update_property(&[accessible::Property::Label("Buscar")]);
        root.append(&panel);

        let buscar = Buscar(Rc::new(Inner {
            root,
            entry,
            scroll,
            list,
            rows,
            message,
            button,
            action: Cell::new(Action::None),
            covers,
            demo,
            tracks: RefCell::default(),
            flow: RefCell::default(),
            timer: RefCell::default(),
            back: glib::WeakRef::new(),
            play: RefCell::default(),
            login: RefCell::default(),
        }));
        buscar.connect();
        buscar
    }

    fn connect(&self) {
        let ui = &self.0;
        let weak = Rc::downgrade(ui);
        ui.entry.connect_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                Buscar(ui).typed();
            }
        });
        let weak = Rc::downgrade(ui);
        ui.entry.connect_activate(move |_| {
            if let Some(ui) = weak.upgrade() {
                let ready = ui.flow.borrow_mut().enter();
                if ready {
                    Buscar(ui).choose();
                }
            }
        });
        let weak = Rc::downgrade(ui);
        ui.list.connect_row_activated(move |list, row| {
            list.select_row(Some(row));
            if let Some(ui) = weak.upgrade() {
                Buscar(ui).choose();
            }
        });
        let weak = Rc::downgrade(ui);
        ui.button.connect_clicked(move |_| {
            let Some(buscar) = weak.upgrade().map(Buscar) else { return };
            match buscar.0.action.get() {
                Action::Retry => {
                    buscar.0.entry.grab_focus();
                    let id = buscar.0.flow.borrow_mut().typed();
                    buscar.fire(id);
                }
                Action::Login => {
                    buscar.close();
                    if let Some(f) = buscar.0.login.borrow().as_ref() {
                        f();
                    }
                }
                Action::None => {}
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(ui);
        keys.connect_key_pressed(move |_, key, _, _| {
            let step = match key {
                gtk::gdk::Key::Up => -1,
                gtk::gdk::Key::Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            if let Some(ui) = weak.upgrade() {
                Buscar(ui).step(step);
            }
            glib::Propagation::Stop
        });
        ui.root.add_controller(keys);

        // Un clic fuera del panel cierra.
        let outside = gtk::GestureClick::new();
        let weak = Rc::downgrade(ui);
        outside.connect_released(move |_, _, x, y| {
            if let Some(ui) = weak.upgrade()
                && ui.root.pick(x, y, gtk::PickFlags::DEFAULT).as_ref() == Some(ui.root.upcast_ref())
            {
                Buscar(ui).close();
            }
        });
        ui.root.add_controller(outside);
    }

    pub fn root(&self) -> &gtk::Box {
        &self.0.root
    }

    pub fn connect_play(&self, f: impl Fn(&[Track], &str) -> Result<(), &'static str> + 'static) {
        self.0.play.replace(Some(Box::new(f)));
    }

    /// El botón de "Entra a tu cuenta".
    pub fn connect_login(&self, f: impl Fn() + 'static) {
        self.0.login.replace(Some(Box::new(f)));
    }

    pub fn is_open(&self) -> bool {
        self.0.root.is_visible()
    }

    pub fn open(&self) {
        let ui = &self.0;
        if !self.is_open() {
            let focus = ui.root.root().and_then(|r| r.focus());
            ui.back.set(focus.as_ref());
            // Siempre empieza vacío.
            ui.entry.set_text("");
            self.typed();
            ui.root.set_visible(true);
        }
        ui.entry.grab_focus();
    }

    pub fn close(&self) {
        let ui = &self.0;
        if !self.is_open() {
            return;
        }
        self.stop_timer();
        // Lo que venga en camino ya no sirve.
        ui.flow.borrow_mut().typed();
        ui.root.set_visible(false);
        let back = ui.back.upgrade().filter(|w| w.is_mapped());
        if let Some(root) = ui.root.root() {
            root.set_focus(back.as_ref());
        }
    }

    fn stop_timer(&self) {
        if let Some(id) = self.0.timer.take() {
            id.remove();
        }
    }

    fn typed(&self) {
        let ui = &self.0;
        self.stop_timer();
        let id = ui.flow.borrow_mut().typed();
        if ui.entry.text().trim().is_empty() {
            ui.flow.borrow_mut().arrive(id);
            self.fill(Vec::new());
            self.tell("", Action::None);
            return;
        }
        let weak = Rc::downgrade(&self.0);
        let timer = glib::timeout_add_local_once(WAIT, move || {
            if let Some(ui) = weak.upgrade() {
                ui.timer.take();
                Buscar(ui).fire(id);
            }
        });
        ui.timer.replace(Some(timer));
    }

    fn fire(&self, id: u64) {
        let ui = &self.0;
        // Con resultados a la vista se quedan hasta que lleguen los nuevos: sin parpadeo.
        if ui.tracks.borrow().is_empty() {
            self.tell("Buscando…", Action::None);
        }
        let (buscar, q, demo) = (self.clone(), ui.entry.text().to_string(), ui.demo);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || if demo { muestra::search(&q) } else { api::search(&q) })
                .await
                .unwrap_or_else(|_| Err(ApiError::Other("falló la búsqueda".into())));
            buscar.arrive(id, found);
        });
    }

    fn arrive(&self, id: u64, found: Result<Vec<Track>, ApiError>) {
        let Some(play) = self.0.flow.borrow_mut().arrive(id) else { return };
        match found {
            Ok(tracks) => {
                let empty = tracks.is_empty();
                self.fill(tracks);
                self.tell(if empty { "No encontré nada" } else { "" }, Action::None);
                // El lector de pantalla no se entera solo de que aparecieron filas.
                let count = self.0.tracks.borrow().len();
                if count > 0 {
                    let songs = if count == 1 { "canción" } else { "canciones" };
                    self.0.entry.announce(&format!("{count} {songs}"), gtk::AccessibleAnnouncementPriority::Medium);
                }
                if play {
                    self.choose();
                }
            }
            Err(error) => {
                self.fill(Vec::new());
                let action = match error {
                    ApiError::NeedsLogin => Action::Login,
                    ApiError::NotAllowed => Action::None,
                    _ => Action::Retry,
                };
                self.tell(&textos::search(&error), action);
            }
        }
    }

    fn fill(&self, mut tracks: Vec<Track>) {
        let ui = &self.0;
        tracks.truncate(ROWS);
        for (i, row) in ui.rows.iter().enumerate() {
            let track = tracks.get(i);
            row.row.set_visible(track.is_some());
            ui.covers.show(row.place, &row.image, track.and_then(|t| t.cover_url.as_deref()));
            let Some(t) = track else { continue };
            let time = paint::fmt_time(t.duration_ms);
            row.title.set_label(&t.title);
            row.title.set_tooltip_text(Some(&t.title));
            row.artist.set_label(&t.artist);
            row.time.set_label(&time);
            let spoken = format!("{}, {}, {time}", t.title, t.artist);
            row.row.update_property(&[accessible::Property::Label(&spoken)]);
        }
        ui.scroll.set_visible(!tracks.is_empty());
        ui.tracks.replace(tracks);
        self.select(0);
    }

    fn tell(&self, text: &str, action: Action) {
        let ui = &self.0;
        ui.action.set(action);
        ui.message.set_label(text);
        ui.message.set_visible(!text.is_empty());
        ui.button.set_label(if action == Action::Login { "Entrar" } else { "Reintentar" });
        ui.button.set_visible(action != Action::None);
    }

    fn step(&self, step: i32) {
        let now = self.0.list.selected_row().map_or(0, |r| r.index());
        let last = self.0.tracks.borrow().len() as i32 - 1;
        self.select((now + step).min(last).max(0));
    }

    fn select(&self, index: i32) {
        let ui = &self.0;
        let Some(row) = ui.rows.get(index as usize).filter(|_| (index as usize) < ui.tracks.borrow().len()) else {
            ui.list.unselect_all();
            ui.entry.reset_relation(gtk::AccessibleRelation::ActiveDescendant);
            return;
        };
        ui.list.select_row(Some(&row.row));
        ui.entry.update_relation(&[accessible::Relation::ActiveDescendant(row.row.upcast_ref())]);
        // En ventanas bajas, la elegida se mantiene a la vista.
        if let Some(bounds) = row.row.compute_bounds(&ui.list) {
            let top = f64::from(bounds.y());
            ui.scroll.vadjustment().clamp_page(top, top + f64::from(bounds.height()));
        }
    }

    fn choose(&self) {
        let ui = &self.0;
        let Some(index) = ui.list.selected_row().map(|r| r.index() as usize) else { return };
        let tracks = ui.tracks.borrow().clone();
        let Some(track) = tracks.get(index) else { return };
        let result = ui.play.borrow().as_ref().map(|play| play(&tracks, &track.uri));
        match result {
            Some(Ok(())) => self.close(),
            Some(Err(text)) => self.tell(text, Action::None),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_request_counts() {
        let mut latest = Latest::default();
        let a = latest.next();
        let b = latest.next();
        assert!(!latest.is_current(a));
        assert!(latest.is_current(b));
    }

    #[test]
    fn enter_never_plays_results_of_another_text() {
        let mut flow = Flow::default();
        let old = flow.typed();
        assert_eq!(flow.arrive(old), Some(false));
        assert!(flow.enter());
        let slow = flow.typed();
        // Se ve lo viejo: Enter espera, y la respuesta atrasada no lo dispara.
        assert!(!flow.enter());
        let new = flow.typed();
        assert!(!flow.enter());
        assert_eq!(flow.arrive(slow), None);
        assert_eq!(flow.arrive(new), Some(true));
        assert!(flow.enter());
        // Seguir escribiendo cancela el Enter pendiente.
        let a = flow.typed();
        assert!(!flow.enter());
        let b = flow.typed();
        assert_eq!(flow.arrive(a), None);
        assert_eq!(flow.arrive(b), Some(false));
    }
}
