// Vista de la letra: sigue la música con un solo temporizador hasta la línea siguiente.

use super::{Track, demo_lyrics};
use crate::lyrics::{self, Line, Lyrics, LyricsError};
use gtk::prelude::*;
use gtk::{accessible, gdk, gio, glib};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_secs(4);
const GLIDE: f64 = 0.3;
/// Parte del alto que se desvanece en cada borde.
const EDGE: f32 = 0.16;

/// Qué canción se está esperando: decide si hay que pedirla y si una respuesta todavía sirve.
#[derive(Default)]
struct Wanted {
    key: Option<String>,
    shown: bool,
    /// La canción de `key` ya tiene respuesta.
    answered: bool,
    /// Por qué no hay letra que enseñar; mientras busca se queda como estaba.
    empty: Option<&'static str>,
}

impl Wanted {
    /// La llave que hay que pedir, si hay algo que pedir. Oculta no se pide nada.
    fn ask(&mut self, shown: bool, track: &Track) -> Option<String> {
        let opening = shown && !self.shown;
        self.shown = shown;
        let key = lyrics::key(track);
        // Al encender sin respuesta de esta canción, el panel abre con "Buscando…".
        if opening && !(self.answered && self.accepts(&key)) {
            self.empty = None;
        }
        if !shown || self.accepts(&key) {
            return None;
        }
        self.key = Some(key.clone());
        self.answered = false;
        Some(key)
    }

    fn answer(&mut self, empty: Option<&'static str>) {
        self.answered = true;
        self.empty = empty;
    }

    /// Lo que se sabe de la canción pedida, no lo que quedó de la anterior.
    fn known(&self) -> Option<&'static str> {
        self.empty.filter(|_| self.answered)
    }

    /// "Reintentar": vuelve a pedir, pero el botón se puede pulsar mientras la letra se está ocultando.
    fn retry(&mut self, track: &Track) -> Option<String> {
        self.key = None;
        self.ask(self.shown, track)
    }

    fn accepts(&self, key: &str) -> bool {
        self.key.as_deref() == Some(key)
    }
}

/// Sin tiempos, el texto baja parejo con la canción; con duración desconocida no se mueve.
fn drift(top: f64, position_ms: u64, duration_ms: u64) -> Option<f64> {
    (duration_ms > 0).then(|| top * (position_ms as f64 / duration_ms as f64).min(1.0))
}

/// Qué decir cuando el servicio pide esperar; más de una hora no se cuenta en segundos.
fn busy(seconds: u64) -> String {
    let when = match seconds {
        0 | 1 => "en 1 segundo".to_string(),
        2..=3600 => format!("en {seconds} segundos"),
        _ => "más tarde".to_string(),
    };
    format!("El servicio de letras está ocupado. Prueba {when}")
}

#[derive(Clone)]
pub struct Letra(Rc<Inner>);

struct Inner {
    root: gtk::Box,
    fade: fade::Fade,
    scroll: gtk::ScrolledWindow,
    rows: gtk::Box,
    status: gtk::Box,
    message: gtk::Label,
    retry: gtk::Button,

    lines: RefCell<Vec<Line>>,
    labels: RefCell<Vec<gtk::Label>>,
    now: Cell<Option<usize>>,
    narrow: Cell<bool>,

    base: Cell<u64>,
    since: Cell<Instant>,
    playing: Cell<bool>,
    hold: Cell<Option<Instant>>,
    timer: RefCell<Option<glib::SourceId>>,
    glide: RefCell<Option<gtk::TickCallbackId>>,

    track: RefCell<Option<Track>>,
    wanted: RefCell<Wanted>,
    answered: OnceCell<Box<dyn Fn()>>,
}

fn wrapped(text: &str) -> gtk::Label {
    // Texto plano: nunca marcado. El ancho lo pone la columna, no el renglón más largo.
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .max_width_chars(12)
        .build()
}

impl Letra {
    pub fn new() -> Letra {
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .vexpand(true)
            .child(&rows)
            .build();
        let fade = fade::Fade::new(&scroll);
        fade.set_vexpand(true);

        let message = wrapped("");
        message.add_css_class("message");
        message.set_justify(gtk::Justification::Center);
        let retry = gtk::Button::builder().label("Reintentar").halign(gtk::Align::Center).build();
        retry.add_css_class("retry");
        let status = gtk::Box::new(gtk::Orientation::Vertical, 16);
        status.set_vexpand(true);
        status.set_valign(gtk::Align::Center);
        status.append(&message);
        status.append(&retry);

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Group)
            .hexpand(false)
            .build();
        root.add_css_class("lyrics");
        root.update_property(&[accessible::Property::Label("Letra")]);
        root.append(&fade);
        root.append(&status);

        let letra = Letra(Rc::new(Inner {
            root,
            fade,
            scroll,
            rows,
            status,
            message,
            retry,
            lines: RefCell::default(),
            labels: RefCell::default(),
            now: Cell::new(None),
            narrow: Cell::new(false),
            base: Cell::new(0),
            since: Cell::new(Instant::now()),
            playing: Cell::new(false),
            hold: Cell::new(None),
            timer: RefCell::new(None),
            glide: RefCell::new(None),
            track: RefCell::new(None),
            wanted: RefCell::default(),
            answered: OnceCell::new(),
        }));
        letra.fit(false);
        letra.connect();
        letra
    }

    pub fn root(&self) -> &gtk::Box {
        &self.0.root
    }

    fn connect(&self) {
        let ui = &self.0;
        let weak = Rc::downgrade(ui);
        let upgrade = |weak: &Weak<Inner>| weak.upgrade().map(Letra);

        let w = weak.clone();
        ui.retry.connect_clicked(move |_| {
            if let Some(letra) = upgrade(&w) {
                let track = letra.0.track.borrow().clone();
                if let Some(track) = track {
                    let key = letra.0.wanted.borrow_mut().retry(&track);
                    if let Some(key) = key {
                        letra.request(track, key);
                    }
                }
            }
        });

        // Cambió el tamaño: se vuelve a centrar. No se puede medir a media asignación.
        let w = weak.clone();
        ui.scroll.vadjustment().connect_changed(move |_| {
            let w = w.clone();
            glib::idle_add_local_once(move || {
                if let Some(letra) = upgrade(&w) {
                    letra.pad();
                    if letra.0.hold.get().is_none() {
                        letra.center(false);
                    }
                }
            });
        });

        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = weak.clone();
        wheel.connect_scroll(move |_, _, _| {
            if let Some(letra) = upgrade(&w) {
                letra.manual();
            }
            glib::Propagation::Proceed
        });
        ui.scroll.add_controller(wheel);

        let touch = gtk::GestureDrag::builder()
            .touch_only(true)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let w = weak.clone();
        touch.connect_drag_update(move |_, _, _| {
            if let Some(letra) = upgrade(&w) {
                letra.manual();
            }
        });
        ui.scroll.add_controller(touch);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(letra) = upgrade(&weak) else {
                return glib::Propagation::Proceed;
            };
            let adjustment = letra.0.scroll.vadjustment();
            let step = match key {
                gdk::Key::Up => -60.0,
                gdk::Key::Down => 60.0,
                gdk::Key::Page_Up => -0.8 * adjustment.page_size(),
                gdk::Key::Page_Down => 0.8 * adjustment.page_size(),
                _ => return glib::Propagation::Proceed,
            };
            letra.manual();
            adjustment.set_value(adjustment.value() + step);
            glib::Propagation::Stop
        });
        ui.root.add_controller(keys);
    }

    /// Columna ancha: alineada a la izquierda. En el lugar de la portada: centrada y más chica.
    pub fn fit(&self, narrow: bool) {
        let ui = &self.0;
        ui.narrow.set(narrow);
        if narrow {
            ui.root.add_css_class("narrow");
        } else {
            ui.root.remove_css_class("narrow");
        }
        ui.rows.set_spacing(if narrow { 16 } else { 32 });
        for label in ui.labels.borrow().iter() {
            label.set_xalign(if narrow { 0.5 } else { 0.0 });
            label.set_justify(if narrow { gtk::Justification::Center } else { gtk::Justification::Left });
        }
    }

    /// Avisa cuando llega la respuesta de la red; lo que se resuelve dentro de `load` no avisa.
    pub fn connect_answered(&self, f: impl Fn() + 'static) {
        let _ = self.0.answered.set(Box::new(f));
    }

    /// Por qué el panel no tiene nada que enseñar.
    pub fn empty(&self) -> Option<&'static str> {
        self.0.wanted.borrow().empty
    }

    /// Igual, pero solo si ya es respuesta de la canción actual.
    pub fn known_empty(&self) -> Option<&'static str> {
        self.0.wanted.borrow().known()
    }

    /// Pide la letra de `track` si no es la que ya está o viene en camino.
    pub fn load(&self, track: &Track, shown: bool) {
        self.0.track.replace(Some(track.clone()));
        let key = self.0.wanted.borrow_mut().ask(shown, track);
        if let Some(key) = key {
            self.request(track.clone(), key);
        }
    }

    fn request(&self, track: Track, key: String) {
        if let Some(found) = demo_lyrics(&track.uri) {
            self.set(found);
            return;
        }
        self.tell("Buscando la letra…", false);
        let letra = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || lyrics::fetch(&track)).await;
            // Si mientras tanto cambió la canción, esta respuesta ya no sirve.
            if !letra.0.wanted.borrow().accepts(&key) {
                return;
            }
            match found {
                Ok(Ok(found)) => letra.set(found),
                Ok(Err(error)) => letra.fail(error),
                Err(_) => letra.fail(LyricsError::Other("la búsqueda falló".into())),
            }
            if let Some(answered) = letra.0.answered.get() {
                answered();
            }
        });
    }

    pub fn set(&self, found: Lyrics) {
        let ui = &self.0;
        ui.wanted.borrow_mut().answer(match found {
            Lyrics::Instrumental => Some("Es instrumental"),
            Lyrics::Missing => Some("Esta canción no tiene letra"),
            _ => None,
        });
        let (texts, lines): (Vec<String>, Vec<Line>) = match found {
            Lyrics::Synced(lines) => {
                let texts = lines.iter().map(|l| if l.text.is_empty() { "· · ·".into() } else { l.text.clone() });
                (texts.collect(), lines)
            }
            Lyrics::Plain(text) => (vec![text], Vec::new()),
            Lyrics::Instrumental => return self.tell("Instrumental", false),
            Lyrics::Missing => return self.tell("No encontré la letra de esta canción", false),
        };
        self.clear();
        let class = if lines.is_empty() { "plain" } else { "line" };
        let labels: Vec<_> = texts
            .iter()
            .map(|text| {
                let label = wrapped(text);
                label.add_css_class(class);
                ui.rows.append(&label);
                label
            })
            .collect();
        ui.labels.replace(labels);
        ui.lines.replace(lines);
        ui.fade.set_visible(true);
        ui.status.set_visible(false);
        ui.root.set_focusable(true);
        self.fit(ui.narrow.get());
        self.pad();
        self.apply(false);
    }

    fn fail(&self, error: LyricsError) {
        // Un error sí se enseña, con "Reintentar".
        self.0.wanted.borrow_mut().answer(None);
        match error {
            LyricsError::Offline => self.tell("Sin internet. No pude buscar la letra", true),
            LyricsError::Wait(s) => self.tell(&busy(s), true),
            LyricsError::Other(detail) => {
                eprintln!("Letra: {detail}");
                self.tell("El servicio de letras falló. Intenta de nuevo", true);
            }
        }
    }

    fn tell(&self, text: &str, retry: bool) {
        let ui = &self.0;
        self.clear();
        ui.message.set_label(text);
        ui.retry.set_visible(retry);
        ui.fade.set_visible(false);
        ui.status.set_visible(true);
        ui.root.set_focusable(false);
    }

    fn clear(&self) {
        let ui = &self.0;
        self.stop_timer();
        self.stop_glide();
        ui.lines.take();
        for label in ui.labels.take() {
            ui.rows.remove(&label);
        }
        ui.now.set(None);
        ui.hold.set(None);
        ui.scroll.vadjustment().set_value(0.0);
    }

    /// Pone la línea que corresponde al instante. Con `playing` en falso no queda ningún temporizador.
    pub fn follow(&self, position_ms: u64, playing: bool) {
        // Un salto (arrastrar la onda) manda sobre el desplazamiento a mano.
        if position_ms.abs_diff(self.position_ms()) > 1500 {
            self.0.hold.set(None);
        }
        self.0.base.set(position_ms);
        self.0.since.set(Instant::now());
        self.0.playing.set(playing);
        self.apply(false);
    }

    fn position_ms(&self) -> u64 {
        let ui = &self.0;
        let elapsed = if ui.playing.get() { ui.since.get().elapsed().as_millis() as u64 } else { 0 };
        ui.base.get() + elapsed
    }

    fn apply(&self, glide: bool) {
        let ui = &self.0;
        let now = lyrics::current(&ui.lines.borrow(), self.position_ms());
        let before = ui.now.replace(now);
        let labels = ui.labels.borrow();
        if let Some(label) = before.and_then(|i| labels.get(i)) {
            label.remove_css_class("now");
        }
        if let Some(label) = now.and_then(|i| labels.get(i)) {
            label.add_css_class("now");
        }
        drop(labels);
        if ui.hold.get().is_some_and(|until| until <= Instant::now()) {
            ui.hold.set(None);
        }
        if ui.hold.get().is_none() {
            self.center(glide);
        }
        self.schedule();
    }

    /// Un temporizador: hasta la línea siguiente o hasta volver tras un desplazamiento a mano.
    fn schedule(&self) {
        let ui = &self.0;
        self.stop_timer();
        // Sin animaciones, la Sala llama a `follow` cada segundo.
        if !ui.playing.get() || !ui.root.settings().is_gtk_enable_animations() {
            return;
        }
        let position = self.position_ms();
        let next = if ui.lines.borrow().is_empty() {
            // Sin tiempos: más o menos un paso por renglón.
            let duration = self.duration_ms();
            let rows = ui.labels.borrow().first().map(|l| l.label().lines().count().max(1) as u64);
            rows.filter(|_| position < duration).map(|rows| Duration::from_millis((duration / rows).clamp(1000, 5000)))
        } else {
            ui.lines.borrow().get(ui.now.get().map_or(0, |i| i + 1)).map(|line| {
                Duration::from_millis(line.at_ms.saturating_sub(position).max(1))
            })
        };
        let back = ui.hold.get().map(|until| until.saturating_duration_since(Instant::now()));
        let Some(wait) = next.into_iter().chain(back).min() else {
            return;
        };
        let weak = Rc::downgrade(ui);
        let id = glib::timeout_add_local_once(wait, move || {
            if let Some(letra) = weak.upgrade().map(Letra) {
                letra.0.timer.take();
                letra.apply(true);
            }
        });
        ui.timer.replace(Some(id));
    }

    fn duration_ms(&self) -> u64 {
        self.0.track.borrow().as_ref().map_or(0, |t| t.duration_ms)
    }

    fn stop_timer(&self) {
        if let Some(id) = self.0.timer.take() {
            id.remove();
        }
    }

    fn stop_glide(&self) {
        if let Some(id) = self.0.glide.take() {
            id.remove();
        }
    }

    fn manual(&self) {
        self.stop_glide();
        self.0.hold.set(Some(Instant::now() + HOLD));
        self.schedule();
    }

    /// Aire arriba y abajo para que la primera y la última línea lleguen al centro.
    fn pad(&self) {
        let ui = &self.0;
        let share = if ui.lines.borrow().is_empty() { f64::from(EDGE) } else { 0.5 };
        let margin = (ui.scroll.vadjustment().page_size() * share) as i32;
        if ui.rows.margin_top() != margin {
            ui.rows.set_margin_top(margin);
            ui.rows.set_margin_bottom(margin);
        }
    }

    fn center(&self, glide: bool) {
        let ui = &self.0;
        let label = ui.labels.borrow().get(ui.now.get().unwrap_or(0)).cloned();
        let Some(label) = label else {
            return;
        };
        let adjustment = ui.scroll.vadjustment();
        let top = (adjustment.upper() - adjustment.page_size()).max(0.0);
        let target = if ui.lines.borrow().is_empty() {
            let Some(target) = drift(top, self.position_ms(), self.duration_ms()) else {
                return;
            };
            target
        } else {
            let Some(bounds) = label.compute_bounds(&ui.rows) else {
                return;
            };
            let middle = f64::from(bounds.y() + bounds.height() / 2.0) + f64::from(ui.rows.margin_top());
            (middle - adjustment.page_size() / 2.0).clamp(0.0, top)
        };
        self.stop_glide();
        let from = adjustment.value();
        if !glide || (target - from).abs() < 1.0 || !ui.scroll.is_mapped() || !ui.root.settings().is_gtk_enable_animations()
        {
            adjustment.set_value(target);
            return;
        }
        let start = Instant::now();
        let weak = Rc::downgrade(ui);
        let id = ui.scroll.add_tick_callback(move |_, _| {
            let t = (start.elapsed().as_secs_f64() / GLIDE).min(1.0);
            adjustment.set_value(from + (target - from) * (1.0 - (1.0 - t).powi(3)));
            if t < 1.0 {
                return glib::ControlFlow::Continue;
            }
            if let Some(ui) = weak.upgrade() {
                ui.glide.take();
            }
            glib::ControlFlow::Break
        });
        ui.glide.replace(Some(id));
    }
}

/// Envuelve a la letra y desvanece sus bordes con una máscara.
mod fade {
    use super::EDGE;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk::{gdk, glib, graphene, gsk};

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct Fade;

        #[glib::object_subclass]
        impl ObjectSubclass for Fade {
            const NAME: &'static str = "SpotyFade";
            type Type = super::Fade;
            type ParentType = gtk::Widget;

            fn class_init(class: &mut Self::Class) {
                class.set_layout_manager_type::<gtk::BinLayout>();
            }
        }

        impl ObjectImpl for Fade {
            fn dispose(&self) {
                if let Some(child) = self.obj().first_child() {
                    child.unparent();
                }
            }
        }

        impl WidgetImpl for Fade {
            fn snapshot(&self, snapshot: &gtk::Snapshot) {
                let widget = self.obj();
                let Some(child) = widget.first_child() else { return };
                let (width, height) = (widget.width() as f32, widget.height() as f32);
                let stop = |at, alpha| gsk::ColorStop::new(at, gdk::RGBA::new(0.0, 0.0, 0.0, alpha));
                snapshot.push_mask(gsk::MaskMode::Alpha);
                snapshot.append_linear_gradient(
                    &graphene::Rect::new(0.0, 0.0, width, height),
                    &graphene::Point::new(0.0, 0.0),
                    &graphene::Point::new(0.0, height),
                    &[stop(0.0, 0.0), stop(EDGE, 1.0), stop(1.0 - EDGE, 1.0), stop(1.0, 0.0)],
                );
                snapshot.pop();
                widget.snapshot_child(&child, snapshot);
                snapshot.pop();
            }
        }
    }

    glib::wrapper! {
        pub struct Fade(ObjectSubclass<imp::Fade>)
            @extends gtk::Widget,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Fade {
        pub fn new(child: &impl IsA<gtk::Widget>) -> Fade {
            let fade: Fade = glib::Object::new();
            child.set_parent(&fade);
            fade
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_answer_for_another_song_is_dropped() {
        let song = |title: &str| Track {
            uri: "x".into(),
            title: title.into(),
            artist: "a".into(),
            album: "b".into(),
            cover_url: None,
            thumb_url: None,
            duration_ms: 1000,
        };
        let mut wanted = Wanted::default();
        assert_eq!(wanted.ask(false, &song("primera")), None);
        let first = wanted.ask(true, &song("primera")).unwrap();
        assert_eq!(wanted.ask(true, &song("primera")), None);
        let second = wanted.ask(true, &song("segunda")).unwrap();
        assert!(!wanted.accepts(&first));
        assert!(wanted.accepts(&second));
        assert_eq!(wanted.retry(&song("segunda")), Some(second));
        // Oculta, "Reintentar" tampoco pide.
        assert_eq!(wanted.ask(false, &song("segunda")), None);
        assert_eq!(wanted.retry(&song("segunda")), None);
    }

    #[test]
    fn the_empty_panel_stays_while_searching_but_opens_when_turned_on() {
        let song = |title: &str| Track {
            uri: "x".into(),
            title: title.into(),
            artist: "a".into(),
            album: "b".into(),
            cover_url: None,
            thumb_url: None,
            duration_ms: 1000,
        };
        let mut wanted = Wanted::default();
        wanted.ask(true, &song("sin"));
        wanted.answer(Some("no"));
        assert_eq!((wanted.empty, wanted.known()), (Some("no"), Some("no")));
        // La siguiente canción busca sin abrir el panel, y aún no se dice nada de ella.
        wanted.ask(true, &song("otra"));
        assert_eq!((wanted.empty, wanted.known()), (Some("no"), None));
        wanted.ask(false, &song("otra"));
        wanted.ask(true, &song("otra"));
        assert_eq!(wanted.empty, None);
        // Apagar y encender en la misma canción recuerda que no tiene.
        wanted.answer(Some("no"));
        wanted.ask(false, &song("otra"));
        wanted.ask(true, &song("otra"));
        assert_eq!(wanted.known(), Some("no"));
    }

    #[test]
    fn untimed_text_moves_with_the_song() {
        assert_eq!(drift(800.0, 0, 200_000), Some(0.0));
        assert_eq!(drift(800.0, 50_000, 200_000), Some(200.0));
        assert_eq!(drift(800.0, 999_000, 200_000), Some(800.0));
        assert_eq!(drift(800.0, 50_000, 0), None);
    }

    #[test]
    fn waiting_messages() {
        assert!(busy(1).ends_with("en 1 segundo"));
        assert!(busy(0).ends_with("en 1 segundo"));
        assert!(busy(3600).ends_with("en 3600 segundos"));
        assert!(busy(3601).ends_with("Prueba más tarde"));
    }
}
