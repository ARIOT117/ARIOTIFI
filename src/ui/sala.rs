use super::letra::Letra;
use super::lienzo::{Lienzo, around};
use super::portadas::shrink;
use super::{Command, Repeat, Track, demo_cover};
use crate::player::{Volume, clamp_position};
use crate::{color, covers, paint, settings};
use gtk::prelude::*;
use gtk::{accessible, gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::f64::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

const FALLBACK: &str = "#BF94CC";
const FADE: f64 = 0.7;
/// Radio de la luz respecto al lado de la portada.
const REACH: f32 = 1.1;
/// Luz que queda en pausa; el resto se enciende al sonar.
const EMBER: f64 = 0.45;
const ECHO_TIME: f64 = 0.55;
/// Desde este ancho la letra va a la derecha; antes, toma el lugar de la portada.
const WIDE: i32 = 900;
/// Ancho mínimo de la columna izquierda: la fila de controles con sus márgenes.
const LEFT: i32 = 552;
const VOLUME_STEP: u8 = 5;
const DEFAULT_VOLUME: u8 = 60;

const PREVIOUS: &str = include_str!("../../assets/icons/media-skip-backward-symbolic.svg");
pub(super) const NEXT: &str = include_str!("../../assets/icons/media-skip-forward-symbolic.svg");
const SHUFFLE: &str = include_str!("../../assets/icons/media-playlist-shuffle-symbolic.svg");
const REPEAT: &str = include_str!("../../assets/icons/media-playlist-repeat-symbolic.svg");
const REPEAT_ONE: &str = include_str!("../../assets/icons/media-playlist-repeat-song-symbolic.svg");
const LYRICS: &str = include_str!("../../assets/icons/spoty-lyrics-symbolic.svg");

/// El color del cuarto.
#[derive(Clone, Copy)]
struct Room {
    /// Fondo de arriba, de abajo y la luz detrás de la portada.
    colors: [paint::Rgb; 3],
    /// Cuánta luz hay, de 0 a 1: nada sin portada ni fuera de la Sala.
    light: f64,
}

impl Room {
    fn mix(self, to: Room, t: f64) -> Room {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        let colors = std::array::from_fn(|i| {
            let (a, b) = (self.colors[i], to.colors[i]);
            (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
        });
        Room { colors, light: mix(self.light, to.light) }
    }
}

#[derive(Clone)]
pub struct Sala(Rc<Inner>);

struct Inner {
    body: gtk::Box,
    background: Lienzo,
    /// Del tamaño de la portada y sin pintar nada: dice dónde va la luz del fondo.
    place: gtk::DrawingArea,
    /// Se está viendo otro cuarto.
    away: Cell<bool>,
    /// Lo que pide la portada; `fade_to` además cuenta si la Sala está a la vista.
    room: Cell<Room>,
    covers: gtk::Stack,
    cover: RefCell<covers::Slot>,
    images: [gtk::Image; 2],
    /// La portada en chico, para la pastilla.
    thumb: RefCell<Option<gdk::Texture>>,
    changed: RefCell<Vec<Rc<dyn Fn()>>>,
    /// La portada en disco y de qué dirección es; las de muestra no tienen.
    art: RefCell<Option<(String, PathBuf)>>,
    /// En Foco: la misma Sala, más grande.
    focus: Cell<bool>,
    blank: gtk::DrawingArea,
    details: gtk::Box,
    bars: gtk::DrawingArea,
    title: gtk::Label,
    artist: gtk::Label,
    progress: gtk::Box,
    wave: gtk::DrawingArea,
    previous: gtk::Button,
    next: gtk::Button,
    /// Se ve lo último que sonó: no hay nada activo que mover.
    resting: Cell<bool>,
    elapsed: gtk::Label,
    total: gtk::Label,
    shuffle: gtk::Button,
    play: Lienzo,
    /// Cuándo empezó el eco de la flor.
    echo: Cell<Option<Instant>>,
    play_button: gtk::Button,
    repeat: gtk::Button,
    empty: gtk::Box,
    empty_text: gtk::Label,
    empty_play: gtk::Button,
    /// El botón que resuelve el problema de la Sala vacía.
    fix: gtk::Button,
    notice: gtk::Box,
    notice_text: gtk::Label,
    notice_button: gtk::Button,
    title_button: gtk::Button,
    /// Con Spotify de verdad: enlaces y volumen recordado.
    spotify: Cell<bool>,
    toast: gtk::Label,
    toast_timer: RefCell<Option<glib::SourceId>>,
    /// Aviso de fallo y hasta cuándo: el del volumen no se lo come.
    warning: RefCell<Option<(String, Instant)>>,
    volume: Cell<Volume>,
    /// Lugar de la portada; en ventanas angostas también aloja la letra.
    stage: gtk::Stack,
    side: gtk::Revealer,
    letra: Letra,
    lyrics_button: gtk::Button,
    lyrics_on: Cell<bool>,
    /// La canción en la que se acaba de encender la letra, a falta de respuesta.
    announce: RefCell<Option<String>>,
    track: RefCell<Option<Track>>,
    window: glib::WeakRef<gtk::ApplicationWindow>,
    command: RefCell<Option<Rc<dyn Fn(Command)>>>,

    accent: RefCell<String>,
    shuffle_on: Cell<bool>,
    repeat_mode: Cell<Repeat>,

    color: Cell<Room>,
    fade_from: Cell<Room>,
    fade_to: Cell<Room>,
    fade_since: Cell<Instant>,
    fade: RefCell<Option<gtk::TickCallbackId>>,

    playing: Cell<bool>,
    duration: Cell<u64>,
    base: Cell<u64>,
    since: Cell<Instant>,
    ended: Cell<bool>,

    phase: Cell<f64>,
    amplitude: Cell<f64>,
    angle: Cell<f64>,
    seconds: Cell<f64>,
    last_frame: Cell<Instant>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    timer: RefCell<Option<glib::SourceId>>,
}

fn icon(svg: &str, color: &str) -> Option<gdk::Texture> {
    // Se rasteriza a 96 px para que se vea nítido en pantallas densas.
    let svg = svg
        .replace("#bebebe", color)
        .replacen("width=\"24\" height=\"24\"", "width=\"96\" height=\"96\"", 1);
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(svg.into_bytes())).ok()
}

fn control(svg: &str, name: &str, button: i32, pixels: i32, role: gtk::AccessibleRole) -> gtk::Button {
    let image = gtk::Image::from_paintable(icon(svg, "#ffffff").as_ref());
    image.set_pixel_size(pixels);
    // El punto marca "activo" sin depender del color; el margen mantiene el icono al centro.
    image.set_margin_top(8);
    let dot = gtk::Label::builder()
        .label("●")
        .height_request(8)
        .opacity(0.0)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    dot.add_css_class("dot");
    let face = gtk::Box::new(gtk::Orientation::Vertical, 0);
    face.set_valign(gtk::Align::Center);
    face.append(&image);
    face.append(&dot);
    let control = gtk::Button::builder()
        .accessible_role(role)
        .child(&face)
        .tooltip_text(name)
        .width_request(button)
        .height_request(button)
        .valign(gtk::Align::Center)
        .build();
    control.add_css_class("control");
    control.update_property(&[accessible::Property::Label(name)]);
    control
}

/// Un botón de icono sin marca de "activo": sin ella el icono queda al centro.
pub(super) fn flat(svg: &str, name: &str, button: i32, pixels: i32) -> gtk::Button {
    let flat = control(svg, name, button, pixels, gtk::AccessibleRole::Button);
    if let Some(face) = flat.child() {
        if let Some(image) = face.first_child() {
            image.set_margin_top(0);
        }
        if let Some(dot) = face.last_child() {
            dot.set_visible(false);
        }
    }
    flat
}

fn label(class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();
    label.add_css_class(class);
    label
}

fn parse_rgb(hex: &str) -> paint::Rgb {
    let c = gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::WHITE);
    (c.red().into(), c.green().into(), c.blue().into())
}

/// Fondo, luz y acento que corresponden a los colores de una portada.
fn palette((dominant, second): &(String, Option<String>)) -> (Room, String) {
    let (top, bottom) = color::room(dominant);
    let halo = color::halo(dominant, second.as_deref());
    // Se compara contra el tono superior, que es el más claro.
    let accent = color::lively(dominant)
        .and_then(|vivid| color::accessible_accent(&vivid, &top))
        .or_else(|| color::accessible_accent(FALLBACK, &top))
        .unwrap_or_else(|| FALLBACK.into());
    (Room { colors: [&top, &bottom, &halo].map(|c| parse_rgb(c)), light: 1.0 }, accent)
}

/// Sin portada: el fondo base, sin luz.
fn bare_palette() -> (Room, String) {
    (Room { colors: [parse_rgb("#050506"); 3], light: 0.0 }, FALLBACK.into())
}

fn dominant(texture: &gdk::Texture) -> (String, Option<String>) {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    color::dominant(&downloader.download_bytes().0)
}

/// La página de la canción, solo si el identificador es limpio.
pub fn spotify_url(uri: &str) -> Option<String> {
    let id = uri.strip_prefix("spotify:track:")?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| format!("https://open.spotify.com/track/{id}"))
}

/// El último volumen guardado.
pub fn saved_volume() -> u8 {
    settings::read(&settings::path(), "volume")
        .and_then(|v| v.as_u64())
        .map_or(DEFAULT_VOLUME, |v| v.min(100) as u8)
}

/// Parte recorrida de la onda; con duración desconocida, nada.
fn played(position: u64, duration: u64) -> f64 {
    if duration == 0 { 0.0 } else { position as f64 / duration as f64 }
}

/// Si toca avisar que la canción terminó; duración 0 es desconocida.
fn just_ended(playing: bool, position: u64, duration: u64, already: bool) -> bool {
    playing && !already && duration > 0 && position >= duration
}

impl Sala {
    pub fn new() -> Sala {
        let background = Lienzo::new(0);

        let images = [gtk::Image::new(), gtk::Image::new()];
        let covers = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(350)
            .halign(gtk::Align::Center)
            .build();
        // La sombra va en la pila: GtkStack recorta lo que sus hijos pintan fuera.
        covers.add_css_class("covers");
        // Va primero: es lo que se ve mientras no haya portada.
        let blank = gtk::DrawingArea::builder().accessible_role(gtk::AccessibleRole::Img).build();
        blank.update_property(&[accessible::Property::Label("Sin portada")]);
        blank.set_draw_func(|_, cr, width, height| {
            let _ = paint::note(cr, width.into(), height.into());
        });
        covers.add_child(&blank);
        for image in &images {
            image.add_css_class("cover");
            image.set_overflow(gtk::Overflow::Hidden);
            image.update_property(&[accessible::Property::Label("Portada")]);
            covers.add_child(image);
        }

        let title = label("title");
        // Solo es enlace con Spotify de verdad.
        let title_button = gtk::Button::builder()
            .child(&title)
            .halign(gtk::Align::Center)
            .margin_top(18)
            .focusable(false)
            .build();
        title_button.add_css_class("title-link");
        let bars = gtk::DrawingArea::builder()
            .content_width(17)
            .content_height(13)
            .valign(gtk::Align::Center)
            .build();
        let artist = label("artist");
        let byline = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        byline.set_halign(gtk::Align::Center);
        byline.append(&bars);
        byline.append(&artist);

        let wave = gtk::DrawingArea::builder()
            .content_height(24)
            .hexpand(true)
            .focusable(true)
            .accessible_role(gtk::AccessibleRole::Slider)
            .cursor(&gdk::Cursor::from_name("pointer", None).expect("cursor del sistema"))
            .build();
        wave.add_css_class("wave");
        wave.update_property(&[accessible::Property::Label("Progreso de la canción")]);

        let [elapsed, total] = [1.0, 0.0].map(|xalign| {
            let time = gtk::Label::builder().width_chars(5).xalign(xalign).build();
            time.add_css_class("time");
            time
        });
        let progress = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        progress.set_halign(gtk::Align::Center);
        progress.set_margin_top(16);
        progress.append(&elapsed);
        progress.append(&wave);
        progress.append(&total);

        let shuffle = control(SHUFFLE, "Aleatorio", 44, 24, gtk::AccessibleRole::ToggleButton);
        let previous = control(PREVIOUS, "Anterior", 56, 34, gtk::AccessibleRole::Button);
        let next = control(NEXT, "Siguiente", 56, 34, gtk::AccessibleRole::Button);
        let repeat = control(REPEAT, "Repetir", 44, 24, gtk::AccessibleRole::ToggleButton);
        let lyrics_button = control(LYRICS, "Mostrar letra", 44, 24, gtk::AccessibleRole::ToggleButton);
        previous.add_css_class("strong");
        next.add_css_class("strong");
        let play = Lienzo::new(92);
        let play_button = gtk::Button::builder().child(&play).valign(gtk::Align::Center).build();
        play_button.add_css_class("play");
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        controls.set_halign(gtk::Align::Center);
        controls.set_margin_top(10);
        // Contrapeso del botón de letra: la flor se queda al centro.
        controls.append(&gtk::Box::builder().width_request(44).build());
        controls.append(&shuffle);
        controls.append(&previous);
        controls.append(&play_button);
        controls.append(&next);
        controls.append(&repeat);
        controls.append(&lyrics_button);

        // Lo que Foco esconde cuando no se toca nada.
        progress.add_css_class("chrome");
        controls.add_css_class("chrome");

        let details = gtk::Box::new(gtk::Orientation::Vertical, 2);
        details.set_margin_start(32);
        details.set_margin_end(32);
        details.append(&title_button);
        details.append(&byline);
        details.append(&progress);
        details.append(&controls);

        let empty_text = gtk::Label::builder()
            .label("Nada suena todavía")
            .wrap(true)
            .max_width_chars(44)
            .justify(gtk::Justification::Center)
            .build();
        empty_text.add_css_class("empty");
        let flower = gtk::DrawingArea::builder().content_width(92).content_height(92).build();
        flower.set_draw_func(|_, cr, width, height| {
            let _ = paint::play(cr, width.into(), height.into(), false, 0.0, 1.0);
        });
        let empty_play = gtk::Button::builder()
            .child(&flower)
            .tooltip_text("Reproducir")
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        empty_play.add_css_class("play");
        empty_play.update_property(&[accessible::Property::Label("Reproducir")]);
        let fix = gtk::Button::builder().halign(gtk::Align::Center).visible(false).build();
        fix.add_css_class("retry");
        let empty = gtk::Box::new(gtk::Orientation::Vertical, 20);
        empty.set_margin_start(32);
        empty.set_margin_end(32);
        empty.append(&empty_text);
        empty.append(&empty_play);
        empty.append(&fix);

        // En la ventana angosta baja a dos renglones; recortado perdería los días.
        let notice_text = gtk::Label::builder()
            .wrap(true)
            .natural_wrap_mode(gtk::NaturalWrapMode::None)
            .width_chars(19)
            .justify(gtk::Justification::Center)
            .build();
        notice_text.add_css_class("secondary");
        let notice_button = gtk::Button::new();
        notice_button.add_css_class("retry");
        let notice = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        notice.add_css_class("pill");
        notice.add_css_class("notice");
        notice.set_valign(gtk::Align::Center);
        notice.set_visible(false);
        notice.append(&notice_text);
        notice.append(&notice_button);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.set_valign(gtk::Align::Center);
        content.set_hexpand(true);
        content.set_margin_bottom(20);
        content.add_css_class("content");
        // Sin recorte: la sombra de la portada sale de la pila.
        let stage = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(300)
            .overflow(gtk::Overflow::Visible)
            .build();
        let place = gtk::DrawingArea::new();
        let lit = gtk::Overlay::builder().child(&place).build();
        lit.add_overlay(&stage);
        lit.set_measure_overlay(&stage, true);
        stage.add_child(&covers);
        content.append(&lit);
        content.append(&details);
        content.append(&empty);

        let letra = Letra::new();
        let side = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideLeft)
            .transition_duration(300)
            .hexpand(false)
            .child(letra.root())
            .build();
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.set_vexpand(true);
        body.append(&content);
        body.append(&side);

        let toast = gtk::Label::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Start)
            .margin_top(14)
            .can_target(false)
            .wrap(true)
            .max_width_chars(48)
            .visible(false)
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        toast.add_css_class("toast");

        let (color, accent) = bare_palette();
        let sala = Sala(Rc::new(Inner {
            body,
            background,
            place,
            away: Cell::new(false),
            room: Cell::new(color),
            covers,
            images,
            thumb: RefCell::default(),
            changed: RefCell::default(),
            art: RefCell::default(),
            focus: Cell::new(false),
            blank,
            details,
            bars,
            title,
            artist,
            progress,
            wave,
            previous: previous.clone(),
            next: next.clone(),
            resting: Cell::new(false),
            elapsed,
            total,
            shuffle,
            play,
            echo: Cell::new(None),
            play_button,
            repeat,
            empty,
            empty_text,
            empty_play,
            fix,
            notice,
            notice_text,
            notice_button,
            title_button,
            spotify: Cell::new(false),
            toast,
            toast_timer: RefCell::new(None),
            warning: RefCell::default(),
            volume: Cell::new(Volume::new(saved_volume())),
            cover: RefCell::default(),
            stage,
            side,
            letra,
            lyrics_button,
            // Empieza oculta.
            lyrics_on: Cell::new(settings::read(&settings::path(), "lyrics").and_then(|v| v.as_bool()) == Some(true)),
            announce: RefCell::default(),
            track: RefCell::new(None),
            window: glib::WeakRef::new(),
            command: RefCell::new(None),
            accent: RefCell::new(accent),
            shuffle_on: Cell::new(false),
            repeat_mode: Cell::new(Repeat::Off),
            color: Cell::new(color),
            fade_from: Cell::new(color),
            fade_to: Cell::new(color),
            fade_since: Cell::new(Instant::now()),
            fade: RefCell::new(None),
            playing: Cell::new(false),
            duration: Cell::new(0),
            base: Cell::new(0),
            since: Cell::new(Instant::now()),
            ended: Cell::new(false),
            phase: Cell::new(0.0),
            amplitude: Cell::new(0.0),
            angle: Cell::new(0.0),
            seconds: Cell::new(0.0),
            last_frame: Cell::new(Instant::now()),
            tick: RefCell::new(None),
            timer: RefCell::new(None),
        }));
        sala.connect_drawing();
        sala.connect_input(&previous, &next);
        sala.paint_modes();
        sala.show(None, false, 0);
        sala
    }

    /// El fondo, el cuerpo y el aviso los coloca la ventana: el fondo lo comparten los cuartos.
    pub fn background(&self) -> &gtk::DrawingArea {
        self.0.background.upcast_ref()
    }

    pub fn body(&self) -> &gtk::Box {
        &self.0.body
    }

    pub fn toast(&self) -> &gtk::Label {
        &self.0.toast
    }

    /// Avisa cuando cambia lo que suena o su portada.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.0.changed.borrow_mut().push(Rc::new(f));
    }

    fn changed(&self) {
        let all = self.0.changed.borrow().clone();
        all.iter().for_each(|f| f());
    }

    pub fn modes(&self) -> (bool, Repeat) {
        (self.0.shuffle_on.get(), self.0.repeat_mode.get())
    }

    pub fn volume(&self) -> u8 {
        self.0.volume.get().shown
    }

    /// El archivo de la portada de la canción que se ve.
    pub fn art(&self) -> Option<PathBuf> {
        let wanted = self.0.track.borrow().as_ref()?.cover_url.clone()?;
        self.0.art.borrow().as_ref().filter(|(url, _)| *url == wanted).map(|(_, path)| path.clone())
    }

    pub(super) fn set_focus_mode(&self, on: bool) {
        self.0.focus.set(on);
        self.relayout();
    }

    pub fn current(&self) -> Option<Track> {
        self.0.track.borrow().clone()
    }

    pub fn playing(&self) -> bool {
        self.0.playing.get()
    }

    pub fn thumb(&self) -> Option<gdk::Texture> {
        self.0.thumb.borrow().clone()
    }

    pub fn connect_command(&self, f: impl Fn(Command) + 'static) {
        self.0.command.replace(Some(Rc::new(f)));
    }

    /// Texto y botón de la Sala vacía.
    pub fn set_empty(&self, text: &str, can_play: bool) {
        self.0.empty_text.set_label(text);
        self.0.empty_play.set_visible(can_play);
    }

    /// El botón bajo el texto de la Sala vacía, y si se puede pulsar.
    pub fn set_fix(&self, button: Option<(&str, bool)>) {
        let fix = &self.0.fix;
        fix.set_visible(button.is_some());
        if let Some((label, enabled)) = button {
            fix.set_label(label);
            fix.set_sensitive(enabled);
        }
    }

    pub fn notice(&self) -> &gtk::Box {
        &self.0.notice
    }

    /// El aviso discreto de arriba: texto, botón y si se puede pulsar.
    pub fn set_notice(&self, notice: Option<(&str, &str, bool)>) {
        let ui = &self.0;
        ui.notice.set_visible(notice.is_some());
        if let Some((text, label, enabled)) = notice {
            ui.notice_text.set_label(text);
            ui.notice_button.set_label(label);
            ui.notice_button.set_sensitive(enabled);
        }
    }

    /// Los dos botones de aviso hacen lo mismo: resolver.
    pub fn connect_fix(&self, f: impl Fn() + 'static) {
        let f = Rc::new(f);
        for button in [&self.0.fix, &self.0.notice_button] {
            let f = f.clone();
            button.connect_clicked(move |_| f());
        }
    }

    /// Enciende lo que solo tiene sentido con Spotify de verdad.
    pub fn enable_spotify(&self) {
        self.0.spotify.set(true);
    }

    /// `home`: sin canción que enlazar, abre la portada de Spotify.
    pub(super) fn open_spotify(&self, home: bool) {
        let url = self.0.track.borrow().as_ref().and_then(|t| spotify_url(&t.uri));
        let url = url.or_else(|| home.then(|| "https://open.spotify.com".into()));
        let Some(url) = url.filter(|_| self.0.spotify.get()) else { return };
        gtk::UriLauncher::new(&url).launch(self.0.window.upgrade().as_ref(), gio::Cancellable::NONE, |result| {
            if let Err(error) = result {
                eprintln!("No se pudo abrir Spotify: {error}");
            }
        });
    }

    /// El volumen que ya tiene Soloist, sin aviso.
    pub fn set_volume(&self, volume: u8) {
        self.change_volume(|v| {
            v.confirm(volume, Instant::now());
        });
    }

    /// Confirmación de Soloist, o un cambio desde otro aparato.
    pub fn reflect_volume(&self, volume: u8) {
        if self.change_volume(|v| {
            v.confirm(volume, Instant::now());
        }) {
            self.show_volume();
        }
    }

    pub fn volume_failed(&self, volume: u8) {
        if self.change_volume(|v| v.fail(volume)) {
            self.show_volume();
        }
    }

    /// `true` si cambió lo que se ve.
    fn change_volume(&self, change: impl FnOnce(&mut Volume)) -> bool {
        let mut volume = self.0.volume.get();
        let before = volume.shown;
        change(&mut volume);
        self.0.volume.set(volume);
        let moved = volume.shown != before;
        if moved {
            self.changed();
        }
        moved
    }

    pub fn step_volume(&self, up: bool) {
        let now = self.0.volume.get().shown;
        let volume = if up { now.saturating_add(VOLUME_STEP).min(100) } else { now.saturating_sub(VOLUME_STEP) };
        self.choose_volume(volume);
    }

    /// Lo pide el usuario: se ve al instante y se manda.
    pub fn choose_volume(&self, volume: u8) {
        self.change_volume(|v| v.touch(volume, Instant::now()));
        self.show_volume();
        self.send(Command::Volume(volume));
    }

    fn show_volume(&self) {
        let text = format!("Volumen {} %", self.0.volume.get().shown);
        self.notify_for(&text, Duration::from_millis(1200));
    }

    /// Un aviso breve arriba.
    pub fn notify(&self, text: &str) {
        let time = Duration::from_secs(4);
        self.0.warning.replace(Some((text.into(), Instant::now() + time)));
        self.notify_for(text, time);
    }

    fn notify_for(&self, text: &str, time: Duration) {
        let ui = &self.0;
        ui.toast.set_label(text);
        ui.toast.set_visible(true);
        if let Some(id) = ui.toast_timer.take() {
            id.remove();
        }
        let weak = Rc::downgrade(&self.0);
        let id = glib::timeout_add_local_once(time, move || {
            if let Some(ui) = weak.upgrade() {
                ui.toast_timer.take();
                ui.toast.set_visible(false);
                let sala = Sala(ui);
                sala.save_volume();
                let pending = sala.0.warning.take();
                if let Some((text, until)) = pending {
                    let left = until.saturating_duration_since(Instant::now());
                    if left > Duration::from_millis(100) {
                        sala.0.warning.replace(Some((text.clone(), until)));
                        sala.notify_for(&text, left);
                    }
                }
            }
        });
        ui.toast_timer.replace(Some(id));
    }

    pub fn save_volume(&self) {
        let volume = self.0.volume.get().confirmed;
        if !self.0.spotify.get() || volume == saved_volume() {
            return;
        }
        if let Err(error) = settings::write(&settings::path(), "volume", volume.into()) {
            eprintln!("No se pudo guardar el volumen: {error}");
        }
    }

    /// Vigila si la ventana se ve, para no gastar cuadros cuando no.
    pub fn attach(&self, window: &gtk::ApplicationWindow) {
        self.0.window.set(Some(window));
        let weak = Rc::downgrade(&self.0);
        let sync = move || {
            if let Some(inner) = weak.upgrade() {
                Sala(inner).sync();
            }
        };
        let s = sync.clone();
        window.connect_map(move |_| s());
        let s = sync.clone();
        window.connect_unmap(move |_| s());
        let s = sync.clone();
        window.connect_suspended_notify(move |_| s());
        // Al cambiar de cuarto la Sala deja de verse sin que la ventana cambie.
        let s = sync.clone();
        self.0.body.connect_map(move |_| s());
        let s = sync.clone();
        self.0.body.connect_unmap(move |_| s());
        window.settings().connect_gtk_enable_animations_notify(move |_| sync());
    }

    pub fn show(&self, track: Option<&Track>, playing: bool, position_ms: u64) {
        self.present(track, playing, position_ms, false);
    }

    /// Lo último que sonó, en pausa: solo la flor lo pone.
    pub fn show_last(&self, track: &Track) {
        self.present(Some(track), false, 0, true);
    }

    pub fn resting(&self) -> bool {
        self.0.resting.get()
    }

    fn present(&self, track: Option<&Track>, playing: bool, position_ms: u64, resting: bool) {
        let ui = &self.0;
        ui.resting.set(resting);
        ui.previous.set_sensitive(!resting);
        ui.next.set_sensitive(!resting);
        let had_track = ui.track.replace(track.cloned()).is_some();
        ui.stage.set_visible(track.is_some());
        let empty = (ui.letra.empty(), ui.letra.known_empty());
        if let Some(t) = track {
            ui.letra.load(t, ui.lyrics_on.get());
        }
        // La demostración contesta dentro de `load`, sin avisar.
        let answered = empty != (ui.letra.empty(), ui.letra.known_empty());
        if had_track != track.is_some() || answered {
            self.paint_modes();
            self.relayout();
        }
        ui.details.set_visible(track.is_some());
        ui.empty.set_visible(track.is_none());
        let was_playing = ui.playing.replace(playing && track.is_some());
        if had_track && !was_playing && ui.playing.get() {
            ui.echo.set(Some(Instant::now()));
        }
        ui.duration.set(track.map_or(0, |t| t.duration_ms));
        ui.base.set(clamp_position(position_ms, ui.duration.get()));
        ui.since.set(Instant::now());
        // Solo una posición anterior al final vuelve a armar el aviso.
        if position_ms < ui.duration.get() {
            ui.ended.set(false);
        }
        // Con duración desconocida no hay adónde saltar.
        ui.wave.set_sensitive(!resting && ui.duration.get() > 0);

        if let Some(t) = track {
            ui.title.set_label(&t.title);
            let link = ui.spotify.get() && spotify_url(&t.uri).is_some();
            ui.title_button.set_focusable(link);
            ui.title_button.set_cursor_from_name(link.then_some("pointer"));
            if link {
                ui.title_button.add_css_class("linked");
            } else {
                ui.title_button.remove_css_class("linked");
            }
            ui.artist.set_label(&t.artist);
            ui.title.set_tooltip_text(Some(&t.title));
            ui.artist.set_tooltip_text(Some(&t.artist));
            ui.total.set_label(&paint::fmt_time(t.duration_ms));
            // Otra canción puede ir por el mismo segundo: se fuerza a anunciar la duración nueva.
            ui.elapsed.set_label("");
        }
        let name = if ui.playing.get() { "Pausar" } else { "Reproducir" };
        ui.play_button.update_property(&[accessible::Property::Label(name)]);
        ui.play_button.set_tooltip_text(Some(name));
        self.load_cover(track.and_then(|t| t.cover_url.clone()));

        ui.play.queue_draw();
        ui.bars.queue_draw();
        self.refresh();
        self.sync();
        self.changed();
    }

    /// Muestra u oculta la letra y recuerda la elección.
    pub fn toggle_lyrics(&self) {
        let ui = &self.0;
        if ui.lyrics_on.get() && ui.track.borrow().is_some() && ui.letra.empty().is_some() {
            self.notify(ui.letra.known_empty().unwrap_or("Buscando la letra…"));
            return;
        }
        let on = !ui.lyrics_on.get();
        ui.lyrics_on.set(on);
        if let Err(error) = settings::write(&settings::path(), "lyrics", on.into()) {
            eprintln!("No se pudo guardar la preferencia: {error}");
        }
        ui.announce.take();
        if let Some(t) = ui.track.borrow().as_ref() {
            ui.letra.load(t, on);
            if on {
                match ui.letra.known_empty() {
                    Some(why) => self.notify(why),
                    None => drop(ui.announce.replace(Some(t.uri.clone()))),
                }
            }
        }
        self.paint_modes();
        self.relayout();
        self.follow();
    }

    /// Llegó la letra, o que no la hay: el panel se abre o se hace a un lado.
    fn lyrics_answered(&self) {
        let ui = &self.0;
        let asked = ui.announce.take();
        let current = ui.track.borrow().as_ref().map(|t| t.uri.clone());
        if let Some(why) = ui.letra.known_empty()
            && ui.lyrics_on.get()
            && asked.is_some()
            && asked == current
        {
            self.notify(why);
        }
        self.paint_modes();
        self.relayout();
        self.follow();
    }

    fn shows_lyrics(&self) -> bool {
        let ui = &self.0;
        shows_panel(ui.lyrics_on.get(), ui.track.borrow().is_some(), ui.letra.empty())
    }

    /// Oculta, en pausa o sin ventana a la vista, la letra no deja temporizadores.
    fn follow(&self) {
        let ui = &self.0;
        let live = self.shows_lyrics() && ui.playing.get() && self.visible();
        ui.letra.follow(self.position_ms(), live);
    }

    pub fn set_modes(&self, shuffle: bool, repeat: Repeat) {
        let changed = self.0.shuffle_on.replace(shuffle) != shuffle;
        if self.0.repeat_mode.replace(repeat) != repeat || changed {
            self.paint_modes();
        }
    }

    pub fn position_ms(&self) -> u64 {
        let ui = &self.0;
        let elapsed = if ui.playing.get() { ui.since.get().elapsed().as_millis() as u64 } else { 0 };
        clamp_position(ui.base.get() + elapsed, ui.duration.get())
    }

    fn paint_modes(&self) {
        let ui = &self.0;
        let accent = ui.accent.borrow();
        let repeat = ui.repeat_mode.get();
        let repeat_name = match repeat {
            Repeat::Off => "Repetir",
            Repeat::All => "Repetir todo",
            Repeat::One => "Repetir una canción",
        };
        let svg = if repeat == Repeat::One { REPEAT_ONE } else { REPEAT };
        let (lyrics_active, lyrics_sensitive, lyrics_name) = lyrics_button_state(
            ui.lyrics_on.get(),
            ui.track.borrow().is_some(),
            ui.letra.empty(),
            ui.letra.known_empty(),
        );
        ui.lyrics_button.set_sensitive(lyrics_sensitive);
        for (button, svg, on, name) in [
            (&ui.shuffle, SHUFFLE, ui.shuffle_on.get(), "Aleatorio"),
            (&ui.repeat, svg, repeat != Repeat::Off, repeat_name),
            (&ui.lyrics_button, LYRICS, lyrics_active, lyrics_name),
        ] {
            let face = button.child();
            if let Some(image) = face.as_ref().and_then(|f| f.first_child()).and_downcast::<gtk::Image>() {
                image.set_paintable(icon(svg, if on { accent.as_str() } else { "#ffffff" }).as_ref());
            }
            if let Some(dot) = face.and_then(|f| f.last_child()).and_downcast::<gtk::Label>() {
                dot.set_markup(&format!("<span color=\"{}\">●</span>", accent.as_str()));
                dot.set_opacity(if on { 1.0 } else { 0.0 });
            }
            if on {
                button.add_css_class("on");
            } else {
                button.remove_css_class("on");
            }
            button.set_tooltip_text(Some(name));
            let pressed = if on { gtk::AccessibleTristate::True } else { gtk::AccessibleTristate::False };
            button.update_state(&[accessible::State::Pressed(pressed)]);
            button.update_property(&[accessible::Property::Label(name)]);
        }
    }

    fn set_palette(&self, (room, accent): (Room, String)) {
        let ui = &self.0;
        ui.accent.replace(accent);
        ui.room.set(room);
        self.start_fade();
        ui.bars.queue_draw();
        self.paint_modes();
    }

    /// Al salir de la Sala la luz se apaga, y al volver se enciende.
    pub(super) fn set_away(&self, away: bool) {
        self.0.away.set(away);
        self.start_fade();
    }

    fn start_fade(&self) {
        let ui = &self.0;
        let room = ui.room.get();
        ui.fade_from.set(ui.color.get());
        ui.fade_to.set(if ui.away.get() { Room { light: 0.0, ..room } } else { room });
        ui.fade_since.set(Instant::now());
        // El fondo se ve en todos los cuartos.
        if !self.window_visible() || !self.animations() {
            self.end_fade();
        } else if ui.fade.borrow().is_none() {
            let weak = Rc::downgrade(&self.0);
            let id = ui.background.add_tick_callback(move |_, _| {
                let Some(sala) = weak.upgrade().map(Sala) else {
                    return glib::ControlFlow::Break;
                };
                let ui = &sala.0;
                let t = (ui.fade_since.get().elapsed().as_secs_f64() / FADE).min(1.0);
                ui.color.set(ui.fade_from.get().mix(ui.fade_to.get(), t));
                ui.background.queue_draw();
                if t < 1.0 {
                    glib::ControlFlow::Continue
                } else {
                    ui.fade.take();
                    glib::ControlFlow::Break
                }
            });
            ui.fade.replace(Some(id));
        }
    }

    fn end_fade(&self) {
        let ui = &self.0;
        if let Some(id) = ui.fade.take() {
            id.remove();
        }
        ui.color.set(ui.fade_to.get());
        ui.background.queue_draw();
    }

    fn load_cover(&self, url: Option<String>) {
        let ui = &self.0;
        if !ui.cover.borrow_mut().want(url.as_deref()) {
            return;
        }
        let Some(url) = url else {
            self.show_cover(None);
            return;
        };
        // Mientras llega se queda la anterior, pero no mucho.
        let (sala, late) = (self.clone(), url.clone());
        glib::timeout_add_local_once(Duration::from_secs(1), move || {
            if sala.0.cover.borrow().overdue(&late) {
                sala.show_cover(None);
            }
        });
        let sala = self.clone();
        glib::spawn_future_local(async move {
            let address = url.clone();
            let loaded = gio::spawn_blocking(move || {
                let (texture, file) = match demo_cover(&address) {
                    Some(png) => (gdk::Texture::from_bytes(&glib::Bytes::from_static(png)), None),
                    None => {
                        let file = covers::fetch(&address)?;
                        (gdk::Texture::from_filename(&file), Some(file))
                    }
                };
                let texture = texture.ok()?;
                let palette = palette(&dominant(&texture));
                let thumb = shrink(texture.clone(), 60);
                Some((texture, thumb, palette, file))
            })
            .await
            .ok()
            .flatten();
            // Si mientras tanto cambió la canción, esta portada ya no sirve.
            if sala.0.cover.borrow_mut().arrive(&url) {
                let loaded = loaded.map(|(texture, thumb, palette, file)| {
                    sala.0.art.replace(file.map(|file| (url, file)));
                    (texture, thumb, palette)
                });
                sala.show_cover(loaded);
            }
        });
    }

    fn show_cover(&self, loaded: Option<(gdk::Texture, gdk::Texture, (Room, String))>) {
        let ui = &self.0;
        let Some((texture, thumb, palette)) = loaded else {
            ui.covers.set_visible_child(&ui.blank);
            ui.thumb.take();
            self.set_palette(bare_palette());
            self.changed();
            return;
        };
        ui.thumb.replace(Some(thumb));
        let next = usize::from(ui.covers.visible_child().as_ref() == Some(ui.images[0].upcast_ref()));
        ui.images[next].set_paintable(Some(&texture));
        ui.covers.set_visible_child(&ui.images[next]);
        self.set_palette(palette);
        self.changed();
    }

    fn connect_drawing(&self) {
        let weak = Rc::downgrade(&self.0);
        let w = weak.clone();
        self.0.background.set_paint(move |snapshot, width, height| {
            if let Some(ui) = w.upgrade() {
                Sala(ui).paint_room(snapshot, width, height);
            }
        });
        // La portada se mueve al abrir la letra sin que cambie la ventana.
        let w = weak.clone();
        self.0.place.connect_resize(move |_, _, _| {
            if let Some(ui) = w.upgrade() {
                ui.background.queue_draw();
            }
        });
        let w = weak.clone();
        self.0.background.connect_resize(move |_, width, height| {
            let w = w.clone();
            // No se pueden pedir tamaños nuevos a media asignación.
            glib::idle_add_local_once(move || {
                if let Some(ui) = w.upgrade() {
                    Sala(ui).layout(width, height);
                }
            });
        });
        let w = weak.clone();
        self.0.wave.set_draw_func(move |_, cr, width, height| {
            if let Some(ui) = w.upgrade() {
                let sala = Sala(ui);
                let fraction = played(sala.position_ms(), sala.0.duration.get());
                let (phase, amplitude) = (sala.0.phase.get(), sala.0.amplitude.get());
                let _ = paint::wave(cr, width.into(), height.into(), fraction, phase, amplitude);
            }
        });
        let w = weak.clone();
        self.0.play.set_paint(move |snapshot, width, height| {
            if let Some(ui) = w.upgrade() {
                let breathing = 1.0 + 0.01 * ui.amplitude.get() * (1.0 - (ui.seconds.get() * TAU / 3.0).cos());
                let (w, h) = (width.into(), height.into());
                // Solo al arrancar se usa más lugar que el del botón.
                if let Some(t) = Sala(ui.clone()).echo() {
                    let cr = snapshot.append_cairo(&around(width, height, width * (paint::ECHO as f32 - 1.0)));
                    let _ = paint::echo(&cr, w, h, ui.angle.get(), t);
                }
                let cr = snapshot.append_cairo(&around(width, height, 0.0));
                let _ = paint::play(&cr, w, h, ui.playing.get(), ui.angle.get(), breathing);
            }
        });
        self.0.bars.set_draw_func(move |_, cr, _, height| {
            if let Some(ui) = weak.upgrade() {
                let moving = ui.playing.get() && ui.tick.borrow().is_some();
                let accent = parse_rgb(&ui.accent.borrow());
                let _ = paint::bars(cr, height.into(), moving.then(|| ui.seconds.get()), accent);
            }
        });
    }

    /// El fondo de toda la ventana y la luz que sale de detrás de la portada.
    fn paint_room(&self, snapshot: &gtk::Snapshot, width: f32, height: f32) {
        let ui = &self.0;
        let room = ui.color.get();
        let all = graphene::Rect::new(0.0, 0.0, width, height);
        let stop = |at, (r, g, b): paint::Rgb, alpha: f64| {
            gsk::ColorStop::new(at, gdk::RGBA::new(r as f32, g as f32, b as f32, alpha as f32))
        };
        let [top, bottom, light] = room.colors;
        let (start, end) = (graphene::Point::new(0.0, 0.0), graphene::Point::new(0.0, height));
        snapshot.append_linear_gradient(&all, &start, &end, &[stop(0.0, top, 1.0), stop(1.0, bottom, 1.0)]);

        // El alto es el de la portada; el ancho, el de la columna.
        let Some(place) = ui.place.compute_bounds(&ui.background) else { return };
        let radius = place.height() * REACH;
        // Con la letra en el lugar de la portada, la luz queda detrás del texto: más tenue.
        let covered = ui.stage.visible_child().as_ref() == Some(ui.covers.upcast_ref());
        let level = room.light * (EMBER + (1.0 - EMBER) * self.level()) * if covered { 1.0 } else { 0.4 };
        if radius <= 0.0 || level <= 0.0 {
            return;
        }
        // Caída suave: una recta dejaría ver el borde del círculo.
        let stops = [(0.0, 1.0), (0.42, 0.95), (0.56, 0.62), (0.7, 0.3), (0.85, 0.08), (1.0, 0.0)];
        let stops = stops.map(|(at, alpha)| stop(at, light, alpha * level));
        snapshot.append_radial_gradient(&all, &place.center(), radius, radius, 0.0, 1.0, &stops);
    }

    fn connect_input(&self, previous: &gtk::Button, next: &gtk::Button) {
        let weak = Rc::downgrade(&self.0);
        self.0.letra.connect_answered(move || {
            if let Some(ui) = weak.upgrade() {
                Sala(ui).lyrics_answered();
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.lyrics_button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                Sala(ui).toggle_lyrics();
            }
        });
        for (button, command) in [
            (&self.0.shuffle, Command::Shuffle),
            (previous, Command::Previous),
            (&self.0.play_button, Command::PlayPause),
            (next, Command::Next),
            (&self.0.repeat, Command::Repeat),
            (&self.0.empty_play, Command::PlayPause),
        ] {
            let weak = Rc::downgrade(&self.0);
            button.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    Sala(ui).send(command);
                }
            });
        }

        let weak = Rc::downgrade(&self.0);
        self.0.title_button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                Sala(ui).open_spotify(false);
            }
        });

        // La rueda sobre la portada es el volumen; sobre la letra sigue siendo desplazar.
        let wheel = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(&self.0);
        wheel.connect_scroll(move |_, _, dy| {
            if let Some(ui) = weak.upgrade()
                && dy != 0.0
            {
                Sala(ui).step_volume(dy < 0.0);
            }
            glib::Propagation::Stop
        });
        self.0.covers.add_controller(wheel);

        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(&self.0);
        let seek_to = move |x: f64| {
            if let Some(ui) = weak.upgrade() {
                let fraction = (x / f64::from(ui.wave.width().max(1))).clamp(0.0, 1.0);
                let ms = (fraction * ui.duration.get() as f64) as u64;
                Sala(ui).send(Command::Seek(ms));
            }
        };
        let seek = seek_to.clone();
        drag.connect_drag_begin(move |_, x, _| seek(x));
        drag.connect_drag_update(move |gesture, offset, _| {
            if let Some((x, _)) = gesture.start_point() {
                seek_to(x + offset);
            }
        });
        self.0.wave.add_controller(drag);

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&self.0);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(sala) = weak.upgrade().map(Sala) else {
                return glib::Propagation::Proceed;
            };
            let position = sala.position_ms();
            let target = match key {
                gdk::Key::Left => position.saturating_sub(5000),
                gdk::Key::Right => (position + 5000).min(sala.0.duration.get()),
                gdk::Key::Home => 0,
                gdk::Key::End => sala.0.duration.get(),
                _ => return glib::Propagation::Proceed,
            };
            sala.send(Command::Seek(target));
            glib::Propagation::Stop
        });
        self.0.wave.add_controller(keys);
    }

    pub fn send(&self, command: Command) {
        if self.resting() && needs_a_player(command) {
            return;
        }
        let f = self.0.command.borrow().clone();
        if let Some(f) = f {
            f(command);
        }
    }

    /// Pone al día tiempos y onda; avisa si la canción terminó.
    pub(super) fn refresh(&self) {
        let ui = &self.0;
        let position = self.position_ms();
        let text = paint::fmt_time(position);
        if ui.elapsed.label() != text {
            ui.elapsed.set_label(&text);
            let spoken = format!("{text} de {}", paint::fmt_time(ui.duration.get()));
            ui.wave.update_property(&[
                accessible::Property::ValueMin(0.0),
                accessible::Property::ValueMax((ui.duration.get() / 1000) as f64),
                accessible::Property::ValueNow((position / 1000) as f64),
                accessible::Property::ValueText(&spoken),
            ]);
        }
        ui.wave.queue_draw();
        if just_ended(ui.playing.get(), position, ui.duration.get(), ui.ended.get()) {
            ui.ended.set(true);
            let sala = self.clone();
            glib::idle_add_local_once(move || {
                if sala.0.playing.get() && sala.position_ms() >= sala.0.duration.get() {
                    sala.send(Command::Ended);
                }
            });
        }
    }

    pub(super) fn window_visible(&self) -> bool {
        self.0.window.upgrade().is_some_and(|w| w.is_mapped() && !w.is_suspended())
    }

    /// La Sala a la vista, no solo la ventana.
    fn visible(&self) -> bool {
        self.window_visible() && self.0.body.is_mapped()
    }

    /// Solo para medir: si queda algún temporizador o cuadro pendiente.
    #[cfg(debug_assertions)]
    pub fn animating(&self) -> bool {
        self.0.tick.borrow().is_some() || self.0.timer.borrow().is_some()
    }

    fn animations(&self) -> bool {
        self.0.body.settings().is_gtk_enable_animations()
    }

    /// Cuánto suena, de 0 a 1; sin animaciones cambia de golpe.
    fn level(&self) -> f64 {
        if self.animations() { self.0.amplitude.get() } else { f64::from(u8::from(self.0.playing.get())) }
    }

    /// Por dónde va el eco de la flor, de 0 a 1.
    fn echo(&self) -> Option<f64> {
        let t = self.0.echo.get()?.elapsed().as_secs_f64() / ECHO_TIME;
        (t < 1.0 && self.animations()).then_some(t)
    }

    /// Sonando se anima; en pausa sigue hasta que la onda queda plana.
    fn wants_frames(&self) -> bool {
        self.visible() && self.animations() && (self.0.playing.get() || self.0.amplitude.get() > 0.0)
    }

    fn sync(&self) {
        let ui = &self.0;
        if !self.visible() || !self.animations() {
            ui.amplitude.set(0.0);
        }
        if !self.window_visible() || !self.animations() {
            self.end_fade();
        }
        if self.wants_frames() {
            if ui.tick.borrow().is_none() {
                ui.last_frame.set(Instant::now());
                let weak = Rc::downgrade(&self.0);
                let id = ui.body.add_tick_callback(move |_, _| {
                    weak.upgrade().map_or(glib::ControlFlow::Break, |ui| Sala(ui).frame())
                });
                ui.tick.replace(Some(id));
            }
        } else if let Some(id) = ui.tick.take() {
            id.remove();
        }

        // Sin animaciones, los tiempos avanzan una vez por segundo.
        let needs_timer = self.visible() && ui.playing.get() && !self.animations();
        if needs_timer && ui.timer.borrow().is_none() {
            let weak = Rc::downgrade(&self.0);
            let id = glib::timeout_add_local(Duration::from_secs(1), move || {
                weak.upgrade().map_or(glib::ControlFlow::Break, |ui| {
                    let sala = Sala(ui);
                    sala.refresh();
                    sala.follow();
                    glib::ControlFlow::Continue
                })
            });
            ui.timer.replace(Some(id));
        } else if !needs_timer {
            if let Some(id) = ui.timer.take() {
                id.remove();
            }
        }
        self.refresh();
        self.follow();
        ui.background.queue_draw();
        ui.play.queue_draw();
        ui.bars.queue_draw();
    }

    fn frame(&self) -> glib::ControlFlow {
        let ui = &self.0;
        let dt = ui.last_frame.get().elapsed().as_secs_f64();
        // Máximo 30 cuadros por segundo.
        if dt < 1.0 / 30.5 {
            return glib::ControlFlow::Continue;
        }
        ui.last_frame.set(Instant::now());
        let dt = dt.min(0.1);
        let playing = ui.playing.get();
        let target = if playing { 1.0 } else { 0.0 };
        let mut amplitude = ui.amplitude.get();
        amplitude += (target - amplitude) * (1.0 - (-dt / 0.13).exp());
        if (target - amplitude).abs() < 0.002 {
            amplitude = target;
        }
        // La luz solo se vuelve a pintar mientras se enciende o se apaga.
        if ui.amplitude.replace(amplitude) != amplitude {
            ui.background.queue_draw();
        }
        if playing {
            ui.phase.set((ui.phase.get() + dt * 0.3) % 1.0);
            ui.angle.set((ui.angle.get() + dt * TAU / 24.0) % TAU);
            ui.seconds.set(ui.seconds.get() + dt);
        }
        self.refresh();
        ui.play.queue_draw();
        ui.bars.queue_draw();
        if self.wants_frames() {
            glib::ControlFlow::Continue
        } else {
            // GTK quita el callback al devolver Break.
            ui.tick.take();
            glib::ControlFlow::Break
        }
    }

    fn relayout(&self) {
        let (width, height) = (self.0.background.width(), self.0.background.height());
        if width > 0 {
            self.layout(width, height);
        }
    }

    /// La portada crece o se encoge con la ventana; todo lo demás va debajo.
    fn layout(&self, width: i32, height: i32) {
        let ui = &self.0;
        let lyrics_on = self.shows_lyrics();
        let narrow = width < WIDE;
        let split = lyrics_on && !narrow;
        let left = if split { (width / 2).max(LEFT) } else { width };
        let focus = ui.focus.get();
        // En pantallas de 1440 o más, las letras de Foco crecen otro paso.
        let large = focus && height >= 1200;
        if let Some(window) = ui.window.upgrade() {
            if large {
                window.add_css_class("large");
            } else {
                window.remove_css_class("large");
            }
        }
        // 330 px es lo que ocupan la barra, los textos, la onda y los controles; en Foco las letras piden más.
        let cover = if focus {
            (height * 3 / 5).min(height - 390).min(left - 160).clamp(180, 960)
        } else {
            (height - 330).min(left - 96).clamp(180, 640)
        };
        for image in &ui.images {
            image.set_pixel_size(cover);
        }
        ui.blank.set_content_width(cover);
        ui.blank.set_content_height(cover);
        let line = (cover * 13 / 10).clamp(520, if focus { 1100 } else { 760 }).min(left - 64);
        ui.progress.set_size_request(line, -1);
        let glyph = if large { 42 } else if focus { 34 } else { 24 };
        ui.title.set_max_width_chars((left - 64) / glyph);

        let letra = ui.letra.root();
        let staged = letra.parent().as_ref() == Some(ui.stage.upcast_ref());
        if narrow && !staged {
            ui.side.set_child(None::<&gtk::Widget>);
            ui.stage.add_child(letra);
        } else if !narrow && staged {
            ui.stage.remove(letra);
            ui.side.set_child(Some(letra));
        }
        ui.letra.fit(narrow);
        // Columna angosta: letra más chica para no partir cada renglón.
        if !narrow && width < 1000 {
            letra.add_css_class("tight");
        } else {
            letra.remove_css_class("tight");
        }
        if narrow {
            letra.set_size_request((width - 64).min(640), cover);
            letra.set_halign(gtk::Align::Center);
            letra.set_margin_start(0);
            letra.set_margin_end(0);
            letra.set_margin_bottom(0);
        } else {
            // El ancho se queda fijo aunque esté oculta, para que la entrada solo deslice.
            let column = width - (width / 2).max(LEFT) - 56;
            // En pantallas anchas el texto no se pega a la portada: se centra en su mitad.
            let widest = if large { 1100 } else if focus { 820 } else { 600 };
            let spare = (column - widest).max(0);
            letra.set_size_request(column - spare, -1);
            letra.set_halign(gtk::Align::Fill);
            letra.set_margin_start(8 + spare / 2);
            letra.set_margin_end(48 + spare - spare / 2);
            letra.set_margin_bottom(20);
        }
        if narrow && lyrics_on {
            ui.stage.set_visible_child(letra);
        } else {
            ui.stage.set_visible_child(&ui.covers);
        }
        ui.background.queue_draw();
        ui.side.set_reveal_child(split);
    }
}

/// Encendida y con canción, el panel solo se quita si no hay nada que leer.
fn shows_panel(on: bool, track: bool, empty: Option<&str>) -> bool {
    on && track && empty.is_none()
}

/// Estado visual del botón de letra: encendido, sensible y etiqueta.
fn lyrics_button_state(
    on: bool,
    track: bool,
    empty: Option<&'static str>,
    known_empty: Option<&'static str>,
) -> (bool, bool, &'static str) {
    if !on {
        return (false, true, "Mostrar letra");
    }
    if !track {
        return (true, true, "Ocultar letra");
    }
    match (empty, known_empty) {
        (None, _) => (true, true, "Ocultar letra"),
        (Some(_), Some(why)) => (false, false, why),
        (Some(_), None) => (false, false, "Buscando la letra…"),
    }
}

/// Lo que no sirve mientras se ve lo último que sonó.
fn needs_a_player(command: Command) -> bool {
    matches!(command, Command::Next | Command::Previous | Command::Seek(_))
}

#[cfg(test)]
mod tests {
    use super::{just_ended, played, spotify_url};

    #[test]
    fn the_panel_needs_lyrics_on_a_song_and_something_to_read() {
        use super::shows_panel;
        assert!(shows_panel(true, true, None));
        assert!(!shows_panel(true, true, Some("Es instrumental")));
        assert!(!shows_panel(false, true, None));
        assert!(!shows_panel(true, false, None));
    }

    #[test]
    fn lyrics_button_turns_off_when_empty_and_stays_sensitive_without_track() {
        use super::lyrics_button_state;
        assert_eq!(
            lyrics_button_state(false, true, Some("Es instrumental"), Some("Es instrumental")),
            (false, true, "Mostrar letra")
        );
        assert_eq!(
            lyrics_button_state(true, false, Some("Es instrumental"), Some("Es instrumental")),
            (true, true, "Ocultar letra")
        );
        assert_eq!(lyrics_button_state(true, true, None, None), (true, true, "Ocultar letra"));
        assert_eq!(
            lyrics_button_state(true, true, Some("Es instrumental"), Some("Es instrumental")),
            (false, false, "Es instrumental")
        );
        assert_eq!(
            lyrics_button_state(true, true, Some("Es instrumental"), None),
            (false, false, "Buscando la letra…")
        );
    }

    #[test]
    fn resting_only_the_flower_and_the_modes_work() {
        use super::needs_a_player;
        use crate::ui::Command;
        for command in [Command::Next, Command::Previous, Command::Seek(1)] {
            assert!(needs_a_player(command));
        }
        for command in [Command::PlayPause, Command::Shuffle, Command::Repeat, Command::Volume(1)] {
            assert!(!needs_a_player(command));
        }
    }

    #[test]
    fn unknown_duration_neither_fills_the_wave_nor_ends() {
        assert_eq!(played(47_000, 0), 0.0);
        assert_eq!(played(50, 100), 0.5);
        assert!(!just_ended(true, 47_000, 0, false));
    }

    #[test]
    fn links_only_clean_track_ids() {
        assert_eq!(spotify_url("spotify:track:2JRo0").as_deref(), Some("https://open.spotify.com/track/2JRo0"));
        for bad in ["spotify:track:", "spotify:track:a/../b", "spotify:track:a?x=1", "spotify:ad:abc", "demo:luz"] {
            assert_eq!(spotify_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn ended_once_and_only_with_a_known_duration() {
        assert!(just_ended(true, 100, 100, false));
        assert!(!just_ended(true, 100, 100, true));
        assert!(!just_ended(true, 0, 0, false));
        assert!(!just_ended(false, 100, 100, false));
        assert!(!just_ended(true, 99, 100, false));
    }
}
