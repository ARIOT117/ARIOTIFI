// Un disco abierto: portada y datos a la izquierda, canciones a la derecha.

use super::portadas::Covers;
use super::{Track, muestra, textos};
use crate::api::{self, ApiError, Kind, Loaded, Record};
use crate::paint;
use gtk::prelude::*;
use gtk::{accessible, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Páginas vacías seguidas antes de darse por vencido (2000 huecos).
const MAX_EMPTY: u32 = 40;
/// Se pide la siguiente página cuando falta menos que esto por recorrer.
const NEAR: f64 = 2000.0;

/// Por dónde va la lista. `offset` avanza por posiciones de Spotify, no por canciones recibidas.
struct Pager {
    offset: u32,
    more: bool,
    loading: bool,
    empty: u32,
    /// Falló: desplazarse no repite la petición, solo "Reintentar".
    stuck: bool,
}

impl Pager {
    fn new() -> Pager {
        Pager { offset: 0, more: true, loading: false, empty: 0, stuck: false }
    }

    /// La posición que hay que pedir ahora, si hay que pedir.
    fn start(&mut self) -> Option<u32> {
        if !self.more || self.loading {
            return None;
        }
        (self.loading, self.stuck) = (true, false);
        Some(self.offset)
    }

    /// `true` si la página vino vacía y hay que seguir de inmediato.
    fn loaded(&mut self, found: usize, more: bool) -> bool {
        self.loading = false;
        self.offset += api::PAGE;
        self.empty = if found == 0 { self.empty + 1 } else { 0 };
        self.more = more && self.empty < MAX_EMPTY;
        found == 0 && self.more
    }

    fn failed(&mut self) {
        (self.loading, self.stuck) = (false, true);
    }
}

struct Row {
    child: gtk::Box,
    number: gtk::Label,
    mark: gtk::DrawingArea,
    art: gtk::Overlay,
    image: gtk::Image,
    place: u32,
    title: gtk::Label,
    artist: gtk::Label,
    time: gtk::Label,
    uri: RefCell<String>,
    duration: Cell<u64>,
}

/// Qué está sonando y qué orden se espera.
#[derive(Default, Clone)]
pub struct Marks {
    pub playing: Option<String>,
    /// Disco y canción de la orden en camino; sin canción es la flor.
    pub pending: Option<(String, Option<String>)>,
}

type Play = Box<dyn Fn(Record, Option<String>, Loaded)>;

struct Inner {
    root: gtk::Box,
    back: gtk::Button,
    art: gtk::Overlay,
    placeholder: gtk::DrawingArea,
    image: gtk::Image,
    place: u32,
    covers: Covers,
    thumbs: Covers,
    title: gtk::Label,
    title_button: gtk::Button,
    subtitle: gtk::Label,
    play: gtk::Button,
    side: gtk::Box,
    scroll: gtk::ScrolledWindow,
    list: gtk::ListView,
    store: gio::ListStore,
    rows: RefCell<Vec<Rc<Row>>>,
    status: gtk::Box,
    message: gtk::Label,
    retry: gtk::Button,

    demo: bool,
    record: RefCell<Option<Record>>,
    marks: RefCell<Marks>,
    pager: RefCell<Pager>,
    /// Cambia al abrir otro disco: lo que llegue del anterior se descarta.
    generation: Cell<u64>,
    needs_login: RefCell<Option<Box<dyn Fn()>>>,
}

impl Inner {
    /// La fila que se armó para esta celda.
    fn row(&self, item: &gtk::ListItem) -> Option<Rc<Row>> {
        self.rows.borrow().iter().find(|r| Some(r.child.upcast_ref()) == item.child().as_ref()).cloned()
    }

    /// En las guardadas, lo ya cargado desde la fila `from` (por posición: puede haber repetidas).
    fn ahead(&self, from: u32) -> Loaded {
        if self.record.borrow().as_ref().is_none_or(|r| r.kind != Kind::Liked) {
            return Loaded::default();
        }
        let songs = (from..self.store.n_items()).filter_map(|i| self.store.item(i).and_downcast::<glib::BoxedAnyObject>());
        let pager = self.pager.borrow();
        Loaded {
            uris: songs.take(api::QUEUE).map(|t| t.borrow::<Track>().uri.clone()).collect(),
            next: pager.more.then_some(pager.offset),
        }
    }
}

#[derive(Clone)]
pub struct Disco(Rc<Inner>);

fn label(class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .max_width_chars(1)
        .hexpand(true)
        .xalign(0.0)
        .build();
    label.add_css_class(class);
    label
}

/// Portada pequeña de una canción, con la nota mientras no la hay.
pub(super) fn thumb() -> (gtk::Overlay, gtk::Image) {
    let blank = gtk::DrawingArea::builder().content_width(40).content_height(40).build();
    placeholder(&blank, false);
    let image = gtk::Image::builder().pixel_size(40).build();
    image.add_css_class("thumb");
    image.set_overflow(gtk::Overflow::Hidden);
    let art = gtk::Overlay::builder().child(&blank).valign(gtk::Align::Center).build();
    art.add_overlay(&image);
    (art, image)
}

/// Fila de canción: algo delante, título y artista, y la duración.
pub(super) fn song_row(lead: &impl IsA<gtk::Widget>) -> (gtk::Box, gtk::Label, gtk::Label, gtk::Label) {
    let (title, artist) = (label("song"), label("secondary"));
    let names = gtk::Box::new(gtk::Orientation::Vertical, 1);
    names.set_valign(gtk::Align::Center);
    names.append(&title);
    names.append(&artist);
    let time = gtk::Label::builder().xalign(1.0).width_chars(8).build();
    time.add_css_class("time");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.add_css_class("row");
    row.append(lead);
    row.append(&names);
    row.append(&time);
    (row, title, artist, time)
}

/// La página del disco, solo si el identificador es limpio.
fn record_url(record: &Record) -> Option<String> {
    let kind = match record.kind {
        Kind::Liked => return Some("https://open.spotify.com/collection/tracks".into()),
        Kind::Album => "album",
        Kind::Playlist => "playlist",
    };
    let id = &record.id;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| format!("https://open.spotify.com/{kind}/{id}"))
}

/// Portada de repuesto: la flor para las guardadas, la nota para lo demás.
pub fn placeholder(area: &gtk::DrawingArea, liked: bool) {
    area.set_draw_func(move |_, cr, width, height| {
        let draw = if liked { paint::liked } else { paint::note };
        let _ = draw(cr, width.into(), height.into());
    });
}

impl Disco {
    pub fn new(demo: bool, covers: Covers, play: Play) -> Disco {
        let back = gtk::Button::builder().label("‹  Regresar").halign(gtk::Align::Start).build();
        back.add_css_class("retry");

        let placeholder_area = gtk::DrawingArea::new();
        let image = gtk::Image::new();
        image.add_css_class("cover");
        image.set_overflow(gtk::Overflow::Hidden);
        let art = gtk::Overlay::builder()
            .child(&placeholder_area)
            .halign(gtk::Align::Start)
            .accessible_role(gtk::AccessibleRole::Img)
            .build();
        art.add_overlay(&image);
        art.update_property(&[accessible::Property::Label("Portada")]);

        let title = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .hexpand(true)
            .xalign(0.0)
            .build();
        title.add_css_class("disc-title");
        let title_button = gtk::Button::builder().child(&title).build();
        title_button.add_css_class("title-link");
        title_button.add_css_class("flush");
        let subtitle = label("secondary");

        let flower = gtk::DrawingArea::builder().content_width(64).content_height(64).build();
        flower.set_draw_func(|_, cr, width, height| {
            let _ = paint::play(cr, width.into(), height.into(), false, 0.0, 1.0);
        });
        let play_button = gtk::Button::builder().child(&flower).halign(gtk::Align::Start).margin_top(12).build();
        play_button.add_css_class("play");

        let side = gtk::Box::new(gtk::Orientation::Vertical, 6);
        side.set_valign(gtk::Align::Start);
        // Sus rótulos se estiran; la columna no.
        side.set_hexpand(false);
        back.set_margin_bottom(12);
        side.append(&back);
        side.append(&art);
        title_button.set_margin_top(10);
        side.append(&title_button);
        side.append(&subtitle);
        side.append(&play_button);

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory.clone()));
        list.set_single_click_activate(true);
        list.add_css_class("songs");
        list.update_property(&[accessible::Property::Label("Canciones")]);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();

        let message = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).build();
        message.add_css_class("secondary");
        let retry = gtk::Button::builder().label("Reintentar").halign(gtk::Align::Center).build();
        retry.add_css_class("retry");
        let status = gtk::Box::new(gtk::Orientation::Vertical, 12);
        status.set_valign(gtk::Align::Center);
        status.set_margin_top(12);
        status.set_margin_bottom(12);
        status.append(&message);
        status.append(&retry);

        let songs = gtk::Box::new(gtk::Orientation::Vertical, 0);
        songs.set_hexpand(true);
        songs.append(&scroll);
        songs.append(&status);

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 32);
        root.add_css_class("disc");
        root.append(&side);
        root.append(&songs);

        let disco = Disco(Rc::new(Inner {
            root,
            back,
            art,
            placeholder: placeholder_area,
            image,
            place: covers.place(),
            covers,
            thumbs: Covers::thumbs(),
            title,
            title_button,
            subtitle,
            play: play_button,
            side,
            scroll,
            list,
            store,
            rows: RefCell::default(),
            status,
            message,
            retry,
            demo,
            record: RefCell::default(),
            marks: RefCell::default(),
            pager: RefCell::new(Pager::new()),
            generation: Cell::new(0),
            needs_login: RefCell::default(),
        }));
        disco.connect(&factory, play);
        disco.fit(1100, 760);
        disco
    }

    pub fn root(&self) -> &gtk::Box {
        &self.0.root
    }

    #[cfg(debug_assertions)]
    pub fn adjustment(&self) -> gtk::Adjustment {
        self.0.scroll.vadjustment()
    }

    pub fn back_button(&self) -> &gtk::Button {
        &self.0.back
    }

    pub fn connect_needs_login(&self, f: impl Fn() + 'static) {
        self.0.needs_login.replace(Some(Box::new(f)));
    }

    fn connect(&self, factory: &gtk::SignalListItemFactory, play: Play) {
        let ui = &self.0;
        let weak = Rc::downgrade(ui);
        factory.connect_setup(move |_, item| {
            let (Some(ui), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
            // Caben cuatro cifras: el título no se mueve de una fila a otra.
            let number = gtk::Label::builder().xalign(1.0).width_chars(4).build();
            number.add_css_class("number");
            let mark = gtk::DrawingArea::builder()
                .content_width(17)
                .content_height(13)
                .halign(gtk::Align::End)
                .valign(gtk::Align::Center)
                .build();
            // Las barritas ocupan el lugar del número.
            let position = gtk::Overlay::builder().child(&number).build();
            position.add_overlay(&mark);
            let (art, image) = thumb();
            let lead = gtk::Box::new(gtk::Orientation::Horizontal, 14);
            lead.append(&position);
            lead.append(&art);
            let (child, title, artist, time) = song_row(&lead);
            item.set_child(Some(&child));
            let (uri, duration, place) = (RefCell::default(), Cell::new(0), ui.thumbs.place());
            let row = Rc::new(Row { child, number, mark, art, image, place, title, artist, time, uri, duration });
            let (weak_ui, weak_row) = (Rc::downgrade(&ui), Rc::downgrade(&row));
            row.mark.set_draw_func(move |_, cr, _, height| {
                let (Some(ui), Some(row)) = (weak_ui.upgrade(), Weak::upgrade(&weak_row)) else { return };
                if ui.marks.borrow().playing.as_deref() == Some(row.uri.borrow().as_str()) {
                    // Quietas: en la Colección nada se anima.
                    let _ = paint::bars(cr, height.into(), None, (1.0, 1.0, 1.0));
                }
            });
            ui.rows.borrow_mut().push(row);
        });
        let weak = Rc::downgrade(ui);
        factory.connect_bind(move |_, item| {
            let (Some(ui), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
            let Some(track) = item.item().and_downcast::<glib::BoxedAnyObject>() else { return };
            let track = track.borrow::<Track>();
            let Some(row) = ui.row(item) else { return };
            // En un álbum sería la misma en todas.
            let album = ui.record.borrow().as_ref().is_some_and(|r| r.kind == Kind::Album);
            row.art.set_visible(!album);
            ui.thumbs.show(row.place, &row.image, track.thumb_url.as_deref().filter(|_| !album));
            row.number.set_label(&(item.position() + 1).to_string());
            let other = ui.record.borrow().as_ref().is_none_or(|r| r.subtitle != track.artist);
            row.uri.replace(track.uri.clone());
            row.duration.set(track.duration_ms);
            row.title.set_label(&track.title);
            row.title.set_tooltip_text(Some(&track.title));
            row.artist.set_label(&track.artist);
            row.artist.set_tooltip_text(Some(&track.artist));
            row.artist.set_visible(other && !track.artist.is_empty());
            item.set_accessible_label(&format!("{}, {}, {}", track.title, track.artist, paint::fmt_time(track.duration_ms)));
            Disco(ui.clone()).mark(&row);
        });

        let weak = Rc::downgrade(ui);
        factory.connect_unbind(move |_, item| {
            let (Some(ui), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
            if let Some(row) = ui.row(item) {
                ui.thumbs.show(row.place, &row.image, None);
            }
        });

        let play = Rc::new(play);
        let weak = Rc::downgrade(ui);
        let order = play.clone();
        ui.list.connect_activate(move |_, position| {
            let Some(ui) = weak.upgrade() else { return };
            let uri = ui.store.item(position).and_downcast::<glib::BoxedAnyObject>().map(|t| t.borrow::<Track>().uri.clone());
            let record = ui.record.borrow().clone();
            if let (Some(record), Some(uri)) = (record, uri) {
                order(record, Some(uri), ui.ahead(position));
            }
        });
        let weak = Rc::downgrade(ui);
        ui.play.connect_clicked(move |_| {
            let Some(ui) = weak.upgrade() else { return };
            let record = ui.record.borrow().clone();
            if let Some(record) = record {
                play(record, None, ui.ahead(0));
            }
        });

        let weak = Rc::downgrade(ui);
        ui.retry.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                Disco(ui).more();
            }
        });
        let weak = Rc::downgrade(ui);
        ui.title_button.connect_clicked(move |button| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(url) = ui.record.borrow().as_ref().and_then(record_url).filter(|_| !ui.demo) else { return };
            let window = button.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&url).launch(window.as_ref(), gio::Cancellable::NONE, |result| {
                if let Err(error) = result {
                    eprintln!("No se pudo abrir Spotify: {error}");
                }
            });
        });

        let adjustment = ui.scroll.vadjustment();
        let near = {
            let weak = Rc::downgrade(ui);
            move |a: &gtk::Adjustment| {
                // Sin alto todavía, todo parece estar al final.
                if a.page_size() > 0.0
                    && a.value() + a.page_size() >= a.upper() - NEAR
                    && let Some(ui) = weak.upgrade()
                    && !ui.pager.borrow().stuck
                {
                    Disco(ui).more();
                }
            }
        };
        adjustment.connect_value_changed(near.clone());
        adjustment.connect_changed(near);
    }

    pub fn open(&self, record: &Record) {
        let ui = &self.0;
        ui.generation.set(ui.generation.get() + 1);
        ui.record.replace(Some(record.clone()));
        ui.pager.replace(Pager::new());
        ui.store.remove_all();
        ui.scroll.vadjustment().set_value(0.0);
        placeholder(&ui.placeholder, record.kind == Kind::Liked);
        ui.placeholder.queue_draw();
        ui.covers.show(ui.place, &ui.image, record.cover_url.as_deref());
        ui.title.set_label(&record.title);
        ui.title_button.set_tooltip_text(Some(&record.title));
        let link = !ui.demo && record_url(record).is_some();
        ui.title_button.set_focusable(link);
        ui.title_button.set_cursor_from_name(link.then_some("pointer"));
        if link {
            ui.title_button.add_css_class("linked");
        } else {
            ui.title_button.remove_css_class("linked");
        }
        ui.subtitle.set_label(&record.subtitle);
        ui.subtitle.set_tooltip_text(Some(&record.subtitle));
        ui.subtitle.set_visible(!record.subtitle.is_empty());
        self.paint_play();
        self.more();
    }

    /// El foco entra al disco por las canciones; mientras no llegan, por la flor.
    pub fn focus(&self) {
        self.0.play.grab_focus();
    }

    fn tell(&self, text: &str, retry: bool) {
        let ui = &self.0;
        ui.message.set_label(text);
        ui.message.set_visible(!text.is_empty());
        ui.retry.set_visible(retry);
        ui.status.set_visible(!text.is_empty() || retry);
        // Sin canciones, el aviso ocupa el lugar de la lista.
        ui.scroll.set_visible(ui.store.n_items() > 0 || text.is_empty());
        ui.status.set_vexpand(ui.store.n_items() == 0);
    }

    fn more(&self) {
        let ui = &self.0;
        let Some(record) = ui.record.borrow().clone() else { return };
        let Some(offset) = ui.pager.borrow_mut().start() else { return };
        self.tell(if ui.store.n_items() == 0 { "Cargando…" } else { "" }, false);
        let (disco, generation, demo) = (self.clone(), ui.generation.get(), ui.demo);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || {
                if demo { muestra::tracks(&record, offset) } else { api::tracks(&record, offset) }
            })
            .await
            .unwrap_or_else(|_| Err(ApiError::Other("falló la búsqueda".into())));
            if disco.0.generation.get() == generation {
                disco.arrive(found);
            }
        });
    }

    fn arrive(&self, found: Result<(Vec<Track>, bool), ApiError>) {
        let ui = &self.0;
        match found {
            Ok((tracks, more)) => {
                let again = ui.pager.borrow_mut().loaded(tracks.len(), more);
                let added: Vec<_> = tracks.into_iter().map(glib::BoxedAnyObject::new).collect();
                ui.store.splice(ui.store.n_items(), 0, &added);
                if again {
                    self.more();
                } else if ui.store.n_items() == 0 {
                    self.tell("Esta lista está vacía", false);
                } else {
                    self.tell("", false);
                }
            }
            Err(error) => {
                ui.pager.borrow_mut().failed();
                if error == ApiError::NeedsLogin {
                    if let Some(f) = ui.needs_login.borrow().as_ref() {
                        f();
                    }
                    return;
                }
                self.tell(&textos::list(&error), error != ApiError::NotAllowed);
            }
        }
    }

    pub fn set_marks(&self, marks: Marks) {
        self.0.marks.replace(marks);
        let rows = self.0.rows.borrow().clone();
        rows.iter().for_each(|row| self.mark(row));
        self.paint_play();
    }

    fn mark(&self, row: &Row) {
        let ui = &self.0;
        let marks = ui.marks.borrow();
        let uri = row.uri.borrow();
        let disc = ui.record.borrow().as_ref().map(|r| r.uri.clone());
        let waiting = marks.pending.as_ref().is_some_and(|(d, t)| Some(d) == disc.as_ref() && t.as_deref() == Some(&uri));
        row.time.set_label(&if waiting { "Abriendo…".into() } else { paint::fmt_time(row.duration.get()) });
        let playing = marks.playing.as_deref() == Some(uri.as_str());
        if playing {
            row.child.add_css_class("playing");
        } else {
            row.child.remove_css_class("playing");
        }
        // Para el lector de pantalla: las barritas no dicen nada.
        row.mark.update_property(&[accessible::Property::Label(if playing { "Sonando" } else { "" })]);
        row.mark.queue_draw();
        row.number.set_opacity(if playing { 0.0 } else { 1.0 });
    }

    fn paint_play(&self) {
        let ui = &self.0;
        let marks = ui.marks.borrow();
        let disc = ui.record.borrow().as_ref().map(|r| r.uri.clone());
        let waiting = marks.pending.as_ref().is_some_and(|(d, t)| Some(d) == disc.as_ref() && t.is_none());
        let name = if waiting { "Abriendo…" } else { "Reproducir todo" };
        ui.play.set_opacity(if waiting { 0.5 } else { 1.0 });
        ui.play.set_tooltip_text(Some(name));
        ui.play.update_property(&[accessible::Property::Label(name)]);
    }

    /// La portada acompaña al tamaño de la ventana.
    pub fn fit(&self, width: i32, height: i32) {
        let ui = &self.0;
        let side = (width * 26 / 100).min(height - 360).clamp(180, 300);
        ui.image.set_pixel_size(side);
        ui.placeholder.set_content_width(side);
        ui.placeholder.set_content_height(side);
        ui.art.set_size_request(side, side);
        ui.side.set_size_request(side, -1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_advance_by_positions_and_skip_holes_up_to_a_limit() {
        let mut pager = Pager::new();
        assert_eq!(pager.start(), Some(0));
        assert_eq!(pager.start(), None);
        assert!(!pager.loaded(31, true));
        assert_eq!(pager.start(), Some(api::PAGE));
        assert!(pager.loaded(0, true));
        assert_eq!(pager.start(), Some(2 * api::PAGE));
        pager.failed();
        assert!(pager.stuck);
        assert_eq!(pager.start(), Some(2 * api::PAGE));
        assert!(!pager.loaded(0, false));
        assert_eq!(pager.start(), None);

        let mut holes = Pager::new();
        let mut asked = 0;
        while holes.start().is_some() {
            holes.loaded(0, true);
            asked += 1;
        }
        assert_eq!(asked, MAX_EMPTY);
    }

    #[test]
    fn disc_links_only_clean_ids() {
        let mut record = Record {
            uri: "x".into(),
            id: "4aB".into(),
            title: "t".into(),
            subtitle: String::new(),
            cover_url: None,
            kind: Kind::Album,
        };
        assert_eq!(record_url(&record).as_deref(), Some("https://open.spotify.com/album/4aB"));
        record.id = "../x".into();
        assert_eq!(record_url(&record), None);
    }
}
