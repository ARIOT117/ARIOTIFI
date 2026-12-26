// La Colección: una repisa de portadas y, al abrir una, el disco.

use super::disco::{Disco, Marks, placeholder};
use super::portadas::Covers;
use super::{muestra, textos};
use crate::api::{self, ApiError, Kind, Loaded, Record};
use crate::auth::{self, AuthError};
use crate::paint;
use gtk::prelude::*;
use gtk::{accessible, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Pasado esto, al volver se actualiza en silencio.
const STALE: Duration = Duration::from_secs(300);
/// Aire a cada lado de la repisa y entre portadas.
const EDGE: i32 = 40;
const GAP: i32 = 32;

/// Avisa que la orden de reproducir ya se contestó.
pub type Done = Box<dyn FnOnce()>;
type Play = Box<dyn Fn(Record, Option<String>, Loaded, Done)>;
type Dj = Box<dyn Fn(bool)>;

/// Qué hace el botón de la pantalla de avisos.
#[derive(Clone, Copy, PartialEq)]
enum Action {
    None,
    Login,
    Cancel,
    Retry,
}

/// Una orden a la vez: con una en camino, otro clic no la repite.
#[derive(Default)]
struct Pending(Option<(String, Option<String>)>);

impl Pending {
    fn start(&mut self, disc: &str, track: Option<&str>) -> bool {
        let free = self.0.is_none();
        if free {
            self.0 = Some((disc.into(), track.map(String::from)));
        }
        free
    }
}

/// Qué carga de la biblioteca se espera: las anteriores ya no tocan la pantalla.
#[derive(Default)]
struct Loads {
    latest: u64,
    busy: bool,
}

impl Loads {
    fn start(&mut self) -> u64 {
        self.drop_pending();
        self.busy = true;
        self.latest
    }

    fn drop_pending(&mut self) {
        self.latest += 1;
        self.busy = false;
    }

    /// `true` si todavía sirve.
    fn arrive(&mut self, ticket: u64) -> bool {
        let current = ticket == self.latest;
        self.busy &= !current;
        current
    }
}

struct Tile {
    child: gtk::Box,
    art: gtk::Overlay,
    placeholder: gtk::DrawingArea,
    image: gtk::Image,
    title: gtk::Label,
    subtitle: gtk::Label,
    place: u32,
}

impl Tile {
    fn fit(&self, side: i32) {
        self.image.set_pixel_size(side);
        self.placeholder.set_content_width(side);
        self.placeholder.set_content_height(side);
        self.art.set_size_request(side, side);
        self.child.set_size_request(side, -1);
    }
}

struct Inner {
    root: gtk::Stack,
    grid: gtk::GridView,
    scroll: gtk::ScrolledWindow,
    store: gio::ListStore,
    tiles: RefCell<Vec<Rc<Tile>>>,
    side: Cell<i32>,
    covers: Covers,
    disco: Disco,
    message: gtk::Label,
    button: gtk::Button,
    action: Cell<Action>,

    demo: bool,
    loads: RefCell<Loads>,
    loaded_at: Cell<Option<Instant>>,
    cancel: RefCell<Option<Arc<AtomicBool>>>,
    /// Uri y posición del disco abierto; la posición caduca si la lista cambia.
    opened: RefCell<(String, u32)>,
    pending: RefCell<Pending>,
    playing: RefCell<Option<String>>,
    play: Play,
    /// Se pidió el DJ y todavía no contesta.
    opening: Cell<bool>,
    /// Su casilla, para volver a escribirla: GTK no reenlaza un objeto que no cambió.
    dj_item: glib::WeakRef<gtk::ListItem>,
    /// `true` pide el DJ; `false` avisa que se tocó otra cosa.
    dj: RefCell<Option<Dj>>,
}

#[derive(Clone)]
pub struct Coleccion(Rc<Inner>);

fn label(class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .max_width_chars(1)
        .xalign(0.0)
        .build();
    label.add_css_class(class);
    label
}

/// Dónde quedó el disco `uri`; si ya no está, el lugar válido más cercano a `last`.
fn locate(records: &[Record], uri: &str, last: u32) -> Option<u32> {
    let found = records.iter().position(|r| r.uri == uri).map(|i| i as u32);
    found.or_else(|| (records.len() as u32).checked_sub(1).map(|end| last.min(end)))
}

/// El tramo que cambió entre dos listas: desde dónde, cuántos quitar y cuántos poner.
fn changed(old: &[Record], new: &[Record]) -> (usize, usize, usize) {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    (start, old.len() - start - end, new.len() - start - end)
}

impl Coleccion {
    /// `demo` usa datos inventados, sin red ni sesión. `on_play` manda la orden y llama a `Done`.
    pub fn new(demo: bool, on_play: impl Fn(Record, Option<String>, Loaded, Done) + 'static) -> Coleccion {
        let inner = Rc::new_cyclic(|weak: &std::rc::Weak<Inner>| {
            let covers = Covers::default();
            let order = weak.clone();
            let disco = Disco::new(
                demo,
                covers.clone(),
                Box::new(move |record, track, loaded| {
                    if let Some(ui) = order.upgrade() {
                        Coleccion(ui).order(record, track, loaded);
                    }
                }),
            );

            let store = gio::ListStore::new::<glib::BoxedAnyObject>();
            let factory = gtk::SignalListItemFactory::new();
            let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory.clone()));
            grid.set_single_click_activate(true);
            grid.add_css_class("shelf");
            grid.update_property(&[accessible::Property::Label("Tu música")]);
            let tiles = weak.clone();
            factory.connect_setup(move |_, item| {
                if let (Some(ui), Some(item)) = (tiles.upgrade(), item.downcast_ref::<gtk::ListItem>()) {
                    Coleccion(ui).setup(item);
                }
            });
            let tiles = weak.clone();
            factory.connect_bind(move |_, item| {
                if let (Some(ui), Some(item)) = (tiles.upgrade(), item.downcast_ref::<gtk::ListItem>()) {
                    Coleccion(ui).bind(item);
                }
            });
            let tiles = weak.clone();
            factory.connect_unbind(move |_, item| {
                if let (Some(ui), Some(item)) = (tiles.upgrade(), item.downcast_ref::<gtk::ListItem>())
                    && let Some(tile) = Coleccion(ui.clone()).tile(item)
                {
                    ui.covers.show(tile.place, &tile.image, None);
                }
            });
            let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&grid).build();

            let message = gtk::Label::builder().wrap(true).max_width_chars(44).justify(gtk::Justification::Center).build();
            message.add_css_class("empty");
            let button = gtk::Button::builder().halign(gtk::Align::Center).build();
            button.add_css_class("retry");
            let notice = gtk::Box::new(gtk::Orientation::Vertical, 20);
            notice.set_valign(gtk::Align::Center);
            notice.set_margin_start(32);
            notice.set_margin_end(32);
            notice.set_margin_bottom(48);
            notice.append(&message);
            notice.append(&button);

            // Solo un fundido corto, y GTK lo quita si las animaciones están apagadas.
            let root = gtk::Stack::builder()
                .transition_type(gtk::StackTransitionType::Crossfade)
                .transition_duration(250)
                .build();
            root.add_named(&notice, Some("notice"));
            root.add_named(&scroll, Some("shelf"));
            root.add_named(disco.root(), Some("disc"));

            Inner {
                root,
                grid,
                scroll,
                store,
                tiles: RefCell::default(),
                side: Cell::new(220),
                covers,
                disco,
                message,
                button,
                action: Cell::new(Action::None),
                demo,
                loads: RefCell::default(),
                loaded_at: Cell::new(None),
                cancel: RefCell::default(),
                opened: RefCell::default(),
                pending: RefCell::default(),
                playing: RefCell::default(),
                play: Box::new(on_play),
                opening: Cell::new(false),
                dj_item: glib::WeakRef::new(),
                dj: RefCell::default(),
            }
        });
        let coleccion = Coleccion(inner);
        coleccion.connect();
        coleccion
    }

    fn connect(&self) {
        let ui = &self.0;
        let weak = Rc::downgrade(ui);
        ui.grid.connect_activate(move |_, position| {
            if let Some(ui) = weak.upgrade() {
                Coleccion(ui).open(position);
            }
        });
        let weak = Rc::downgrade(ui);
        ui.disco.back_button().connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                Coleccion(ui).back();
            }
        });
        let weak = Rc::downgrade(ui);
        ui.disco.connect_needs_login(move || {
            if let Some(ui) = weak.upgrade() {
                Coleccion(ui).ask_login(None);
            }
        });
        let weak = Rc::downgrade(ui);
        ui.button.connect_clicked(move |_| {
            let Some(coleccion) = weak.upgrade().map(Coleccion) else { return };
            match coleccion.0.action.get() {
                Action::Login => coleccion.login(),
                Action::Cancel => {
                    coleccion.cancel_login();
                    coleccion.ask_login(None);
                }
                Action::Retry => coleccion.load(),
                Action::None => {}
            }
        });
    }

    pub fn root(&self) -> &gtk::Stack {
        &self.0.root
    }

    /// Al mostrar el cuarto: carga la primera vez y, si ya es viejo, actualiza en silencio.
    pub fn enter(&self) {
        let ui = &self.0;
        if ui.cancel.borrow().is_some() || ui.loads.borrow().busy {
            return;
        }
        match ui.loaded_at.get() {
            None => self.load(),
            Some(at) if at.elapsed() >= STALE => self.refresh(),
            Some(_) => {}
        }
    }

    fn fetch(&self, then: impl FnOnce(Coleccion, Result<Vec<Record>, ApiError>) + 'static) {
        let ticket = self.0.loads.borrow_mut().start();
        let (coleccion, demo) = (self.clone(), self.0.demo);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || if demo { muestra::library() } else { api::library() })
                .await
                .unwrap_or_else(|_| Err(ApiError::Other("falló la carga".into())));
            if coleccion.0.loads.borrow_mut().arrive(ticket) {
                then(coleccion, found);
            }
        });
    }

    fn load(&self) {
        self.tell("Cargando tu música…", Action::None);
        self.fetch(|coleccion, found| match found {
            Ok(records) => coleccion.set(records),
            Err(ApiError::NeedsLogin) => coleccion.ask_login(None),
            Err(error) => coleccion.tell(&textos::library(&error), Action::Retry),
        });
    }

    /// Un fallo conserva lo que ya se ve.
    fn refresh(&self) {
        self.fetch(|coleccion, found| {
            if let Ok(records) = found {
                let root = &coleccion.0.root;
                if records.is_empty() || root.visible_child_name().as_deref() == Some("notice") {
                    coleccion.set(records);
                } else {
                    coleccion.fill(records);
                }
            }
        });
    }

    pub fn set(&self, records: Vec<Record>) {
        let empty = records.is_empty();
        self.fill(records);
        if empty {
            self.tell("Todavía no hay nada en tu biblioteca", Action::Retry);
        } else {
            self.0.root.set_visible_child_name("shelf");
        }
    }

    fn records(&self) -> Vec<Record> {
        let store = &self.0.store;
        (0..store.n_items())
            .filter_map(|i| store.item(i).and_downcast::<glib::BoxedAnyObject>())
            .map(|r| r.borrow::<Record>().clone())
            .collect()
    }

    /// Cambia solo el tramo distinto, para no perder el lugar.
    fn fill(&self, records: Vec<Record>) {
        let ui = &self.0;
        ui.loaded_at.set(Some(Instant::now()));
        let (start, removed, added) = changed(&self.records(), &records);
        if removed == 0 && added == 0 {
            return;
        }
        let place = ui.scroll.vadjustment().value();
        let new: Vec<_> = records.into_iter().skip(start).take(added).map(glib::BoxedAnyObject::new).collect();
        ui.store.splice(start as u32, removed as u32, &new);
        ui.scroll.vadjustment().set_value(place);
    }

    fn tell(&self, text: &str, action: Action) {
        let ui = &self.0;
        ui.action.set(action);
        ui.message.set_label(text);
        ui.button.set_visible(action != Action::None);
        ui.button.set_label(match action {
            Action::Login => "Entrar con Spotify",
            Action::Cancel => "Cancelar",
            _ => "Reintentar",
        });
        ui.root.set_visible_child_name("notice");
    }

    /// Desde Buscar: la pantalla de entrada, salvo que ya se esté entrando.
    pub fn show_login(&self) {
        if self.0.cancel.borrow().is_none() {
            self.ask_login(None);
        }
    }

    fn ask_login(&self, error: Option<AuthError>) {
        // La siguiente visita vuelve a preguntar por la sesión.
        self.0.loaded_at.set(None);
        // Una respuesta atrasada no debe pisar esta pantalla ni lo que siga.
        self.0.loads.borrow_mut().drop_pending();
        if !self.0.demo && auth::client_id().is_err() {
            let text = "Falta el Client ID de Spotify. Ponlo como «client_id» en ~/.config/spoty/settings.json";
            return self.tell(text, Action::Retry);
        }
        self.tell(error.map_or("Entra a tu cuenta para ver tu música", textos::login), Action::Login);
    }

    fn login(&self) {
        // La demostración no abre el navegador ni toca el llavero.
        let demo = self.0.demo;
        let cancel = Arc::new(AtomicBool::new(false));
        self.0.cancel.replace(Some(cancel.clone()));
        self.tell("Termina de entrar en tu navegador", Action::Cancel);
        if demo {
            return;
        }
        let Ok(client_id) = auth::client_id() else { return self.ask_login(None) };
        let coleccion = self.clone();
        glib::spawn_future_local(async move {
            let flag = cancel.clone();
            let result = gio::spawn_blocking(move || auth::login(&client_id, &flag)).await;
            // Cancelada: la pantalla ya cambió.
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            coleccion.0.cancel.take();
            match result {
                Ok(Ok(())) => coleccion.load(),
                Ok(Err(error)) => coleccion.ask_login(Some(error)),
                Err(_) => coleccion.ask_login(Some(AuthError::Denied)),
            }
        });
    }

    pub fn cancel_login(&self) {
        if let Some(cancel) = self.0.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn setup(&self, item: &gtk::ListItem) {
        let ui = &self.0;
        let area = gtk::DrawingArea::new();
        let image = gtk::Image::new();
        image.add_css_class("cover");
        image.set_overflow(gtk::Overflow::Hidden);
        let art = gtk::Overlay::builder().child(&area).halign(gtk::Align::Center).build();
        art.add_overlay(&image);
        let (title, subtitle) = (label("song"), label("secondary"));
        title.set_margin_top(10);
        let child = gtk::Box::new(gtk::Orientation::Vertical, 2);
        child.set_halign(gtk::Align::Center);
        child.add_css_class("tile");
        child.append(&art);
        child.append(&title);
        child.append(&subtitle);
        item.set_child(Some(&child));
        let tile = Tile { child, art, placeholder: area, image, title, subtitle, place: ui.covers.place() };
        tile.fit(ui.side.get());
        ui.tiles.borrow_mut().push(Rc::new(tile));
    }

    fn tile(&self, item: &gtk::ListItem) -> Option<Rc<Tile>> {
        let child = item.child()?;
        self.0.tiles.borrow().iter().find(|t| t.child.upcast_ref::<gtk::Widget>() == &child).cloned()
    }

    fn bind(&self, item: &gtk::ListItem) {
        let Some(record) = item.item().and_downcast::<glib::BoxedAnyObject>() else { return };
        let record = record.borrow::<Record>();
        let Some(tile) = self.tile(item) else { return };
        placeholder(&tile.placeholder, record.kind == Kind::Liked);
        if record.uri == api::DJ {
            self.0.dj_item.set(Some(item));
            tile.placeholder.set_draw_func(|_, cr, width, height| {
                let _ = paint::dj(cr, width.into(), height.into());
            });
        }
        tile.placeholder.queue_draw();
        self.0.covers.show(tile.place, &tile.image, record.cover_url.as_deref());
        let opening = record.uri == api::DJ && self.0.opening.get();
        let subtitle = if opening { "Abriendo…" } else { record.subtitle.as_str() };
        for (label, text) in [(&tile.title, record.title.as_str()), (&tile.subtitle, subtitle)] {
            // El renglón vacío se queda: todas las celdas miden lo mismo.
            label.set_label(text);
            label.set_tooltip_text((!text.is_empty()).then_some(text));
        }
        item.set_accessible_label(&format!("{} {subtitle}", record.title));
    }

    pub fn open(&self, position: u32) {
        let ui = &self.0;
        let Some(record) = ui.store.item(position).and_downcast::<glib::BoxedAnyObject>() else { return };
        // El DJ no tiene disco que abrir: se pide y ya.
        if record.borrow::<Record>().uri == api::DJ {
            if !ui.opening.get() {
                self.set_opening(true);
                self.tell_dj(true);
            }
            return;
        }
        if ui.opening.get() {
            self.dj_done();
            self.tell_dj(false);
        }
        ui.opened.replace((record.borrow::<Record>().uri.clone(), position));
        ui.disco.open(&record.borrow::<Record>());
        self.mark();
        ui.root.set_visible_child_name("disc");
        ui.disco.focus();
    }

    pub fn connect_dj(&self, f: impl Fn(bool) + 'static) {
        self.0.dj.replace(Some(Box::new(f)));
    }

    /// Libera la casilla del DJ.
    pub fn dj_done(&self) {
        self.set_opening(false);
    }

    fn tell_dj(&self, wanted: bool) {
        if let Some(dj) = self.0.dj.borrow().as_ref() {
            dj(wanted);
        }
    }

    fn set_opening(&self, opening: bool) {
        if self.0.opening.replace(opening) != opening
            && let Some(item) = self.0.dj_item.upgrade()
        {
            self.bind(&item);
        }
    }

    /// Del disco a la repisa, en el mismo lugar y con el mismo foco. `false` si no había disco.
    pub fn back(&self) -> bool {
        let ui = &self.0;
        if ui.root.visible_child_name().as_deref() != Some("disc") {
            return false;
        }
        ui.root.set_visible_child_name("shelf");
        let (uri, last) = ui.opened.borrow().clone();
        if let Some(position) = locate(&self.records(), &uri, last) {
            ui.grid.scroll_to(position, gtk::ListScrollFlags::FOCUS, None);
        }
        true
    }

    fn order(&self, record: Record, track: Option<String>, loaded: Loaded) {
        if !self.0.pending.borrow_mut().start(&record.uri, track.as_deref()) {
            return;
        }
        self.mark();
        let coleccion = self.clone();
        let done = Box::new(move || {
            coleccion.0.pending.take();
            coleccion.mark();
        });
        (self.0.play)(record, track, loaded, done);
    }

    /// La canción que suena, para marcarla en la lista.
    pub fn set_playing(&self, uri: Option<String>) {
        if *self.0.playing.borrow() != uri {
            self.0.playing.replace(uri);
            self.mark();
        }
    }

    fn mark(&self) {
        let ui = &self.0;
        let marks = Marks { playing: ui.playing.borrow().clone(), pending: ui.pending.borrow().0.clone() };
        ui.disco.set_marks(marks);
    }

    /// Columnas y tamaño de portada según la ventana.
    pub fn fit(&self, width: i32, height: i32) {
        let ui = &self.0;
        let room = width - 2 * EDGE;
        let columns = ((room + 125) / 250).max(3);
        ui.side.set(room / columns - GAP);
        ui.grid.set_min_columns(1);
        ui.grid.set_max_columns(columns as u32);
        ui.grid.set_min_columns(columns as u32);
        ui.tiles.borrow().iter().for_each(|t| t.fit(ui.side.get()));
        ui.disco.fit(width, height);
    }

    /// Recorre la repisa; solo para medir.
    #[cfg(debug_assertions)]
    pub fn adjustment(&self) -> gtk::Adjustment {
        let ui = &self.0;
        if ui.root.visible_child_name().as_deref() == Some("disc") { ui.disco.adjustment() } else { ui.scroll.vadjustment() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_click_while_waiting_does_not_repeat_the_order() {
        let mut pending = Pending::default();
        assert!(pending.start("disco", Some("uno")));
        assert!(!pending.start("disco", Some("uno")));
        assert!(!pending.start("disco", None));
        pending.0 = None;
        assert!(pending.start("disco", None));
    }

    #[test]
    fn going_back_finds_the_disc_wherever_it_is_now() {
        let list: Vec<_> = ["a", "b", "c"]
            .map(|uri| Record {
                uri: uri.into(),
                id: uri.into(),
                title: uri.into(),
                subtitle: String::new(),
                cover_url: None,
                kind: Kind::Album,
            })
            .into();
        assert_eq!(locate(&list, "c", 0), Some(2));
        assert_eq!(locate(&list, "ya no", 1), Some(1));
        assert_eq!(locate(&list, "ya no", 9), Some(2));
        assert_eq!(locate(&[], "a", 3), None);
    }

    #[test]
    fn only_the_latest_load_reaches_the_screen() {
        let mut loads = Loads::default();
        let old = loads.start();
        loads.drop_pending();
        assert!(!loads.busy && !loads.arrive(old));
        let new = loads.start();
        assert!(!loads.arrive(old) && loads.busy);
        assert!(loads.arrive(new) && !loads.busy);
    }

    #[test]
    fn a_refresh_touches_only_what_changed() {
        let record = |id: &str| Record {
            uri: id.into(),
            id: id.into(),
            title: id.into(),
            subtitle: String::new(),
            cover_url: None,
            kind: Kind::Album,
        };
        let list = |ids: &str| ids.split_whitespace().map(record).collect::<Vec<_>>();
        assert_eq!(changed(&list("a b c"), &list("a b c")), (3, 0, 0));
        assert_eq!(changed(&list("a b c"), &list("a x b c")), (1, 0, 1));
        assert_eq!(changed(&list("a b c"), &list("a c")), (1, 1, 0));
        assert_eq!(changed(&list(""), &list("a a")), (0, 0, 2));
        assert_eq!(changed(&list("a a"), &list("a")), (1, 1, 0));
    }
}
