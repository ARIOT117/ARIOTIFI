mod api;
mod auth;
#[cfg(debug_assertions)]
mod capture;
mod color;
mod covers;
mod lyrics;
mod mpris;
mod paint;
mod player;
mod recall;
mod settings;
mod soloist;
mod ui;

use gtk::prelude::*;
use gtk::{gio, glib};
use player::{DjWait, Event, Player};
use soloist::{Problem, Soloist};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use recall::Recall;
use ui::buscar::Buscar;
use ui::coleccion::Coleccion;
use ui::{Command, Repeat, Track, sala::Sala};

struct Demo {
    tracks: Vec<Track>,
    index: usize,
    playing: bool,
    shuffle: bool,
    repeat: Repeat,
}

fn demo_tracks() -> Vec<Track> {
    [
        ("Línea de Costa", "Orilla Doble", "Cuarto de Luz", "luz", 243_000),
        ("Marea de Fondo", "Cobalto Verde", "Mapa de Ríos", "rio", 201_000),
        ("Un Cuarto Sin Reloj", "Mara Quiroz", "Nave de Papel", "nav", 310_000),
    ]
    .into_iter()
    .map(|(title, artist, album, cover, duration_ms)| Track {
        uri: format!("demo:{cover}"),
        title: title.into(),
        artist: artist.into(),
        album: album.into(),
        cover_url: Some(format!("demo:{cover}")),
        thumb_url: Some(format!("demo:{cover}")),
        duration_ms,
    })
    .collect()
}

impl Demo {
    fn new() -> Demo {
        Demo { tracks: demo_tracks(), index: 0, playing: true, shuffle: false, repeat: Repeat::Off }
    }

    /// Aplica la orden y devuelve la posición en la que hay que quedar.
    fn apply(&mut self, command: Command, position: u64) -> u64 {
        match command {
            Command::PlayPause => {
                self.playing = !self.playing;
                position
            }
            Command::Seek(ms) => ms,
            Command::Volume(_) => position,
            Command::Shuffle => {
                self.shuffle = !self.shuffle;
                position
            }
            Command::Repeat => {
                self.repeat = match self.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                position
            }
            Command::Next => self.skip(1),
            Command::Previous if position > 3000 => 0,
            Command::Previous => self.skip(self.tracks.len() - 1),
            Command::Ended if self.repeat == Repeat::One => 0,
            Command::Ended => {
                if self.repeat == Repeat::Off && !self.shuffle && self.index + 1 == self.tracks.len() {
                    self.playing = false;
                }
                self.skip(1)
            }
        }
    }

    /// Desde la Colección: el disco entero, empezando en `uri`.
    fn play(&mut self, tracks: Vec<Track>, uri: Option<&str>) {
        if tracks.is_empty() {
            return;
        }
        self.index = tracks.iter().position(|t| Some(t.uri.as_str()) == uri).unwrap_or(0);
        (self.tracks, self.playing) = (tracks, true);
    }

    fn skip(&mut self, step: usize) -> u64 {
        let len = self.tracks.len();
        let step = if self.shuffle && len > 1 { glib::random_int_range(1, len as i32) as usize } else { step };
        self.index = (self.index + step) % len;
        0
    }

    fn show(&self, sala: &Sala, position: u64) {
        sala.set_modes(self.shuffle, self.repeat);
        sala.show(self.tracks.get(self.index), self.playing, position);
    }
}

/// La Sala conectada a Soloist.
struct Real {
    sala: Sala,
    player: Player,
    logged_in: bool,
    problem: Option<Problem>,
    install: Install,
    /// Soloist se está relanzando: otro clic no lanza un segundo.
    restarting: bool,
    /// Días que le quedan a Soloist.
    days: Option<i64>,
    recall: Recall,
    /// Cuándo se avisó la última orden fallida.
    told: Option<Instant>,
    coleccion: Coleccion,
    /// El DJ pedido que todavía no arranca.
    dj: Option<DjWait>,
}

/// Cuánto se espera a que el DJ arranque antes de darlo por perdido.
const DJ_WAIT: Duration = Duration::from_secs(10);

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Una ráfaga de órdenes fallidas (volumen, salto) se avisa una sola vez.
fn worth_telling(told: &mut Option<Instant>, now: Instant) -> bool {
    // Lo que dura el aviso en pantalla.
    let quiet = told.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(4));
    if !quiet {
        *told = Some(now);
    }
    !quiet
}

/// Cómo va la instalación o actualización de Soloist.
#[derive(Clone, Copy, PartialEq)]
enum Install {
    Idle,
    Running,
    Failed,
}

/// Texto, botón y si se puede pulsar, para la Sala sin reproductor.
fn offer(problem: &Problem, install: Install) -> (&'static str, &'static str, bool) {
    let (text, button) = ui::message(problem);
    let new = *problem == Problem::NotInstalled;
    if !new && *problem != Problem::Expired {
        return (text, button, true);
    }
    match install {
        Install::Idle => (text, button, true),
        Install::Running => (text, if new { "Instalando…" } else { "Actualizando…" }, false),
        Install::Failed if new => {
            ("No pude instalar el reproductor. Revisa tu conexión e intenta otra vez.", button, true)
        }
        Install::Failed => ("No pude actualizar el reproductor. Revisa tu conexión e intenta otra vez.", button, true),
    }
}

/// El aviso de la última semana antes de caducar.
fn expiry_notice(days: Option<i64>, install: Install) -> Option<(String, &'static str, bool)> {
    let days = days.filter(|d| *d <= 7)?;
    let unit = if days == 1 { "día" } else { "días" };
    let text = format!("El reproductor de Spotify caduca en {days} {unit}");
    Some(match install {
        Install::Idle => (text, "Actualizar", true),
        Install::Running => (text, "Actualizando…", false),
        Install::Failed => ("No pude actualizar el reproductor".into(), "Actualizar", true),
    })
}

impl Real {
    fn handle(&mut self, event: Event) {
        match &event {
            Event::Auth { logged_in, .. } => {
                self.logged_in = *logged_in;
                if *logged_in && self.problem == Some(Problem::NotPaired) {
                    self.problem = None;
                }
            }
            Event::State(state) => {
                if let Some(volume) = state.volume {
                    self.sala.set_volume(volume);
                }
            }
            Event::Volume(volume) => self.sala.reflect_volume(*volume),
            Event::VolumeFailed(volume) => {
                self.sala.volume_failed(*volume);
                self.tell_failure();
            }
            // El detalle de Soloist no va a la pantalla.
            Event::Error(detail) => {
                eprintln!("Soloist: {detail}");
                self.tell_failure();
            }
            Event::PlayFailed(uri) => {
                eprintln!("Soloist: no llegó la orden de poner {uri}");
                if uri == api::DJ && self.dj.is_some() {
                    self.dj_failed();
                } else {
                    self.tell_failure();
                }
            }
            Event::Problem(problem) => {
                if let Problem::Stopped(detail) = problem {
                    eprintln!("Soloist se detuvo: {detail}");
                }
                self.problem = Some(problem.clone());
            }
            _ => {}
        }
        self.player.apply(event, Instant::now(), epoch_ms());
        let view = self.player.view(Instant::now(), epoch_ms());
        if view.track.is_some() || view.playing {
            self.recall.real();
        }
        if self.dj.as_ref().is_some_and(|wait| wait.started(&view)) {
            self.end_dj();
        }
        self.render();
    }

    /// Deja de esperar al DJ: arrancó, falló o se tocó otra cosa.
    fn end_dj(&mut self) {
        if self.dj.take().is_some() {
            self.coleccion.dj_done();
        }
    }

    fn dj_failed(&mut self) {
        self.end_dj();
        self.sala.notify("Spotify no dejó abrir el DJ desde Spoty");
    }

    fn tell_failure(&mut self) {
        if worth_telling(&mut self.told, Instant::now()) {
            self.sala.notify("Spotify no respondió. Intenta otra vez");
        }
    }

    fn render(&self) {
        let notice = expiry_notice(self.days, self.install).filter(|_| self.problem.is_none());
        self.sala.set_notice(notice.as_ref().map(|(text, button, enabled)| (text.as_str(), *button, *enabled)));
        self.sala.set_fix(None);
        let nothing = |text: &str, can_play| {
            self.sala.set_empty(text, can_play);
            self.sala.show(None, false, 0);
        };
        if let Some(problem) = &self.problem {
            let (text, button, enabled) = offer(problem, self.install);
            self.sala.set_fix(Some((button, enabled)));
            return nothing(text, false);
        }
        if !self.logged_in {
            return nothing("Conectando con Spotify…", false);
        }
        let view = self.player.view(Instant::now(), epoch_ms());
        match view.track {
            // Un anuncio, o algo sin nombre.
            None if view.playing => nothing("Sonando en Spotify", false),
            None => match self.recall.track() {
                Some(last) => {
                    self.sala.set_modes(view.shuffle, view.repeat);
                    self.sala.show_last(last);
                }
                None => nothing("Nada suena todavía", true),
            },
            track => {
                self.sala.set_modes(view.shuffle, view.repeat);
                self.sala.show(track, view.playing, view.position_ms);
            }
        }
    }
}

/// Arranca Soloist. El anterior, si lo había, ya tiene que haber terminado.
fn start_soloist(running: &RefCell<Option<Soloist>>, events: &async_channel::Sender<Event>) -> Option<Problem> {
    running.take();
    api::forget_device();
    match soloist::start(soloist::Config::standard(ui::sala::saved_volume()), events.clone()) {
        Ok(soloist) => {
            running.replace(Some(soloist));
            None
        }
        Err(problem) => Some(problem),
    }
}

/// Cuánto le queda al Soloist instalado; se pregunta fuera del hilo de la ventana.
async fn days_left() -> Option<i64> {
    let bin = soloist::Config::standard(0).bin;
    let version = gio::spawn_blocking(move || soloist::version(&bin)).await.ok()??;
    soloist::days_left(&version, (epoch_ms() / 1000) as i64)
}

/// Relanza Soloist. El anterior tarda en cerrar: se espera sin frenar la ventana y, mientras,
/// sigue en `running` para que salir de la app también lo espere.
fn restart(real: &Rc<RefCell<Real>>, running: &Rc<RefCell<Option<Soloist>>>, events: &async_channel::Sender<Event>) {
    if let Some(old) = running.borrow().as_ref() {
        old.stop();
    }
    {
        let mut state = real.borrow_mut();
        state.restarting = true;
        (state.player, state.logged_in, state.problem) = (Player::default(), false, None);
        state.render();
    }
    let (real, running, events) = (real.clone(), running.clone(), events.clone());
    glib::spawn_future_local(async move {
        while running.borrow().as_ref().is_some_and(|old| !old.finished()) {
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        let mut state = real.borrow_mut();
        // Lo que el anterior haya dicho al irse ya no vale.
        (state.restarting, state.player, state.logged_in) = (false, Player::default(), false);
        state.problem = start_soloist(&running, &events);
        state.render();
    });
}

/// El botón del aviso: instala o actualiza si eso es lo que falta; si no, reintenta.
fn fix(real: &Rc<RefCell<Real>>, running: &Rc<RefCell<Option<Soloist>>>, events: &async_channel::Sender<Event>) {
    {
        let mut state = real.borrow_mut();
        match state.problem {
            _ if state.restarting => return,
            Some(Problem::NoKey | Problem::NotPaired | Problem::Stopped(_)) => {
                drop(state);
                return restart(real, running, events);
            }
            _ if state.install == Install::Running => return,
            _ => state.install = Install::Running,
        }
        state.render();
    }
    let (real, running, events) = (real.clone(), running.clone(), events.clone());
    glib::spawn_future_local(async move {
        let done = gio::spawn_blocking(|| soloist::install(std::process::Command::new("bash"))).await;
        if !done.unwrap_or(false) {
            let mut state = real.borrow_mut();
            state.install = Install::Failed;
            return state.render();
        }
        let days = days_left().await;
        let mut state = real.borrow_mut();
        (state.install, state.days) = (Install::Idle, days);
        if matches!(state.problem, Some(Problem::Expired | Problem::NotInstalled)) {
            drop(state);
            return restart(&real, &running, &events);
        }
        // Hay música: no se interrumpe.
        state.sala.notify("Listo. El reproductor nuevo entra la próxima vez que se inicie");
        state.render();
    });
}

/// Pide el DJ por el mismo camino que Buscar; la Web API no puede.
fn play_dj(real: &Rc<RefCell<Real>>, running: &RefCell<Option<Soloist>>) {
    let now = Instant::now();
    {
        let mut state = real.borrow_mut();
        let soloist = running.borrow();
        let Some(soloist) = soloist.as_ref().filter(|_| state.logged_in && state.problem.is_none()) else {
            let text = state.problem.as_ref().map_or("Conectando con Spotify…", |p| ui::message(p).0);
            state.coleccion.dj_done();
            return state.sala.notify(text);
        };
        let wait = DjWait::new(&state.player.view(now, epoch_ms()), now);
        state.dj = Some(wait);
        state.player.play(api::DJ).into_iter().for_each(|order| soloist.send(order));
    }
    let weak = Rc::downgrade(real);
    glib::timeout_add_local_once(DJ_WAIT, move || {
        let Some(real) = weak.upgrade() else { return };
        let mut state = real.borrow_mut();
        // Una espera cancelada o ya sustituida no cuenta.
        let Some(wait) = state.dj.as_ref().filter(|w| w.since == now) else { return };
        if wait.started(&state.player.view(Instant::now(), epoch_ms())) {
            state.end_dj();
        } else {
            state.dj_failed();
        }
    });
}

/// Conecta la Sala, Buscar y el DJ con Soloist. Lo que arranque queda en `running` hasta cerrar.
fn connect_spotify(sala: &Sala, buscar: &Buscar, coleccion: &Coleccion, running: &Rc<RefCell<Option<Soloist>>>) {
    sala.enable_spotify();
    let real = Rc::new(RefCell::new(Real {
        sala: sala.clone(),
        player: Player::default(),
        logged_in: false,
        problem: None,
        install: Install::Idle,
        restarting: false,
        days: None,
        recall: Recall::default(),
        told: None,
        coleccion: coleccion.clone(),
        dj: None,
    }));
    let (events, incoming) = async_channel::unbounded();
    let problem = start_soloist(running, &events);
    real.borrow_mut().problem = problem;
    real.borrow().render();

    let target = real.clone();
    glib::spawn_future_local(async move {
        let days = days_left().await;
        target.borrow_mut().days = days;
        target.borrow().render();
    });

    let (target, shared, sender) = (real.clone(), running.clone(), events);
    sala.connect_fix(move || fix(&target, &shared, &sender));

    let target = real.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = incoming.recv().await {
            target.borrow_mut().handle(event);
        }
    });

    // Sin sesión o con error se queda la Sala vacía, sin aviso.
    let target = real.clone();
    glib::spawn_future_local(async move {
        if let Ok(Ok(found)) = gio::spawn_blocking(api::last_played).await {
            target.borrow_mut().recall.arrive(found);
            target.borrow().render();
        }
    });

    let (soloist, state) = (running.clone(), real.clone());
    coleccion.connect_dj(move |wanted| {
        if wanted {
            play_dj(&state, &soloist);
        } else {
            state.borrow_mut().dj = None;
        }
    });

    let (soloist, state) = (running.clone(), real.clone());
    buscar.connect_play(move |_, uri| {
        let mut real = state.borrow_mut();
        let soloist = soloist.borrow();
        if let Some(problem) = &real.problem {
            return Err(ui::message(problem).0);
        }
        let Some(soloist) = soloist.as_ref().filter(|_| real.logged_in) else {
            return Err("Conectando con Spotify…");
        };
        real.end_dj();
        real.player.play(uri).into_iter().for_each(|order| soloist.send(order));
        Ok(())
    });

    let running = running.clone();
    sala.connect_command(move |command| {
        let orders = {
            let mut real = real.borrow_mut();
            if !matches!(command, Command::Volume(_) | Command::Ended) {
                real.end_dj();
            }
            // Lo que se ve es lo último que sonó: la flor lo pone.
            match (command, real.recall.track().map(|t| t.uri.clone())) {
                (Command::PlayPause, Some(uri)) => real.player.play(&uri),
                _ => real.player.request(command, Instant::now(), epoch_ms()),
            }
        };
        match running.borrow().as_ref() {
            Some(soloist) => orders.into_iter().for_each(|order| soloist.send(order)),
            None => {
                let sala = real.borrow().sala.clone();
                sala.volume_failed(sala.volume());
            }
        }
        real.borrow().render();
        // Si no llega confirmación, se vuelve a lo que diga Soloist.
        let weak = Rc::downgrade(&real);
        glib::timeout_add_local_once(player::HOLD, move || {
            if let Some(real) = weak.upgrade() {
                real.borrow().render();
            }
        });
    });
}

// gtk-rs no envuelve esta función de GLib.
unsafe extern "C" {
    fn g_unix_signal_add(signal: i32, handler: unsafe extern "C" fn(*mut c_void) -> i32, data: *mut c_void) -> u32;
}

/// SIGHUP, SIGINT y SIGTERM salen por el mismo camino que cerrar la ventana.
fn quit_on_signals(app: &gtk::Application) {
    unsafe extern "C" fn quit(app: *mut c_void) -> i32 {
        // Seguro: apunta a la aplicación que se dejó viva abajo y corre en su hilo.
        unsafe { &*app.cast::<gtk::Application>() }.quit();
        1
    }
    let app: *const gtk::Application = Box::leak(Box::new(app.clone()));
    for signal in [1, 2, 15] {
        unsafe { g_unix_signal_add(signal, quit, app.cast_mut().cast()) };
    }
}

fn main() -> glib::ExitCode {
    let demo = std::env::args().any(|a| a == "--demo");
    let app = gtk::Application::builder().application_id("io.github.ariot117.Spoty").build();
    if demo {
        // La demostración no debe despertar a un Spoty ya abierto.
        app.set_flags(gio::ApplicationFlags::NON_UNIQUE);
    }
    app.connect_startup(|app| {
        ui::load_css();
        quit_on_signals(app);
    });
    let running: Rc<RefCell<Option<Soloist>>> = Rc::default();
    let shown: Rc<RefCell<Option<Sala>>> = Rc::default();
    let (soloist, room) = (running.clone(), shown.clone());
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let sala = Sala::new();
        let buscar = Buscar::new(demo);
        let (coleccion, window, foco) = if demo {
            let state = Rc::new(RefCell::new(Demo::new()));
            state.borrow().show(&sala, 78_000);
            let (target, shared) = (sala.clone(), state.clone());
            sala.connect_command(move |command| {
                let mut demo = shared.borrow_mut();
                let position = demo.apply(command, target.position_ms());
                demo.show(&target, position);
            });
            let (target, shared) = (sala.clone(), state.clone());
            buscar.connect_play(move |tracks, uri| {
                shared.borrow_mut().play(tracks.to_vec(), Some(uri));
                shared.borrow().show(&target, 0);
                Ok(())
            });
            let (target, shared) = (sala.clone(), state.clone());
            let coleccion = Coleccion::new(true, move |record, uri, _, done| {
                let tracks = ui::demo_tracks_of(&record, uri.as_deref());
                shared.borrow_mut().play(tracks, uri.as_deref());
                shared.borrow().show(&target, 0);
                done();
            });
            let (target, shelf) = (sala.clone(), coleccion.clone());
            coleccion.connect_dj(move |wanted| {
                if wanted {
                    state.borrow_mut().play(demo_tracks(), Some("demo:nav"));
                    state.borrow().show(&target, 0);
                    shelf.dj_done();
                }
            });
            let (window, foco) = ui::window(app, &sala, &coleccion, &buscar, false);
            (coleccion, window, foco)
        } else {
            let target = sala.clone();
            let coleccion = Coleccion::new(false, move |record, uri, loaded, done| {
                let sala = target.clone();
                glib::spawn_future_local(async move {
                    let result = gio::spawn_blocking(move || api::play_in(&record, uri.as_deref(), loaded)).await;
                    done();
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => sala.notify(&ui::textos::play(&error)),
                        Err(_) => sala.notify("No pude reproducir"),
                    }
                });
            });
            let (window, foco) = ui::window(app, &sala, &coleccion, &buscar, true);
            connect_spotify(&sala, &buscar, &coleccion, &soloist);
            room.replace(Some(sala.clone()));
            (coleccion, window, foco)
        };
        window.present();
        // Sin foco inicial: el espacio pausa en vez de pulsar el primer botón.
        gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        mpris::run(&sala, &window, demo);
        #[cfg(debug_assertions)]
        capture::run(&window, &sala, &coleccion, &foco);
        #[cfg(not(debug_assertions))]
        drop((coleccion, foco));
    });
    // GTK no conoce --demo, así que no recibe los argumentos.
    let code = app.run_with_args::<&str>(&[]);
    if let Some(sala) = shown.take() {
        sala.save_volume();
    }
    // Con la ventana ya cerrada, se espera a que Soloist termine.
    drop(running.take());
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_of_failed_orders_is_told_once() {
        let (mut told, start) = (None, Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        let shown: Vec<bool> = [0, 100, 200, 3900].map(|ms| worth_telling(&mut told, at(ms))).into();
        assert_eq!(shown, [true, false, false, false]);
        assert!(worth_telling(&mut told, at(4100)));
    }

    #[test]
    fn every_problem_says_what_happened_and_offers_a_button() {
        use Problem::*;
        for problem in [NotInstalled, NoKey, NotPaired, Expired, Stopped("código 1".into())] {
            let (text, button) = ui::message(&problem);
            assert!(!text.is_empty() && !button.is_empty(), "{problem:?}");
        }
        assert_eq!(ui::message(&Expired), ("Tu copia de Soloist caducó.", "Actualizar"));
    }

    #[test]
    fn installing_turns_the_button_off_and_a_failure_allows_another_try() {
        use Install::*;
        use Problem::*;
        assert_eq!(offer(&Expired, Idle), ("Tu copia de Soloist caducó.", "Actualizar", true));
        assert_eq!(offer(&Expired, Running).1, "Actualizando…");
        assert!(!offer(&Expired, Running).2);
        assert_eq!(offer(&NotInstalled, Running).1, "Instalando…");
        let (text, button, enabled) = offer(&Expired, Failed);
        assert!(text.starts_with("No pude actualizar") && button == "Actualizar" && enabled);
        assert!(offer(&NotInstalled, Failed).0.starts_with("No pude instalar"));
        // Lo demás no depende de la instalación.
        assert_eq!(offer(&NoKey, Failed), (ui::message(&NoKey).0, "Reintentar", true));
    }

    #[test]
    fn warns_only_in_the_last_week() {
        use Install::*;
        assert_eq!(expiry_notice(None, Idle), None);
        assert_eq!(expiry_notice(Some(8), Idle), None);
        let text = |days| expiry_notice(Some(days), Idle).unwrap().0;
        assert_eq!(text(7), "El reproductor de Spotify caduca en 7 días");
        assert_eq!(text(1), "El reproductor de Spotify caduca en 1 día");
        assert_eq!(expiry_notice(Some(5), Running).unwrap().1, "Actualizando…");
        assert!(!expiry_notice(Some(5), Running).unwrap().2);
        assert!(expiry_notice(Some(5), Failed).unwrap().0.starts_with("No pude actualizar"));
    }

    #[test]
    fn demo_controls() {
        let mut demo = Demo::new();
        assert_eq!(demo.apply(Command::Previous, 10_000), 0);
        assert_eq!(demo.index, 0);
        demo.apply(Command::Previous, 0);
        assert_eq!(demo.index, 2);
        demo.apply(Command::Ended, 0);
        assert_eq!((demo.index, demo.playing), (0, false));
        demo.apply(Command::Shuffle, 0);
        demo.apply(Command::Next, 0);
        assert_ne!(demo.index, 0);
        for track in &demo.tracks {
            assert!(ui::demo_cover(track.cover_url.as_deref().unwrap()).is_some());
        }
    }
}
