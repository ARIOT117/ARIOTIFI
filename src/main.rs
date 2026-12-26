mod api;
mod auth;
#[cfg(debug_assertions)]
mod capture;
mod color;
mod covers;
mod lyrics;
mod paint;
mod player;
mod settings;
mod soloist;
mod ui;

use gtk::prelude::*;
use gtk::{gio, glib};
use player::{Event, Player};
use soloist::{Problem, Soloist};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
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
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn explain(problem: &Problem) -> &'static str {
    match problem {
        Problem::NotInstalled => "Falta instalar el reproductor de Spotify",
        Problem::NoKey => "Falta la clave de Spotify para poder reproducir",
        Problem::NotPaired => {
            "Falta vincular Spoty. Abre Spotify en tu teléfono, entra a la lista de dispositivos y elige «Spoty»"
        }
        Problem::Expired => "El reproductor de Spotify caducó. Hay que actualizarlo",
        Problem::Stopped(_) => "El reproductor de Spotify se detuvo. Cierra Spoty y vuelve a abrirlo",
    }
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
            Event::VolumeFailed => self.sala.volume_failed(),
            Event::Error(detail) => eprintln!("Soloist: {detail}"),
            Event::Problem(problem) => {
                if let Problem::Stopped(detail) = problem {
                    eprintln!("Soloist se detuvo: {detail}");
                }
                self.problem = Some(problem.clone());
            }
            _ => {}
        }
        self.player.apply(event, Instant::now(), epoch_ms());
        self.render();
    }

    fn render(&self) {
        let nothing = |text: &str, can_play| {
            self.sala.set_empty(text, can_play);
            self.sala.show(None, false, 0);
        };
        if let Some(problem) = &self.problem {
            return nothing(explain(problem), false);
        }
        if !self.logged_in {
            return nothing("Conectando con Spotify…", false);
        }
        let view = self.player.view(Instant::now(), epoch_ms());
        match view.track {
            // Un anuncio, o algo sin nombre.
            None if view.playing => nothing("Sonando en Spotify", false),
            None => nothing("Nada suena todavía", true),
            track => {
                self.sala.set_modes(view.shuffle, view.repeat);
                self.sala.show(track, view.playing, view.position_ms);
            }
        }
    }
}

/// Conecta la Sala con Soloist. Lo que arranque queda en `running` hasta cerrar.
fn connect_spotify(sala: &Sala, running: &Rc<RefCell<Option<Soloist>>>) {
    sala.enable_spotify();
    let real = Rc::new(RefCell::new(Real {
        sala: sala.clone(),
        player: Player::default(),
        logged_in: false,
        problem: None,
    }));
    let (events, incoming) = async_channel::unbounded();
    match soloist::start(soloist::Config::standard(ui::sala::saved_volume()), events) {
        Ok(soloist) => _ = running.replace(Some(soloist)),
        Err(problem) => real.borrow_mut().problem = Some(problem),
    }
    real.borrow().render();

    let target = real.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = incoming.recv().await {
            target.borrow_mut().handle(event);
        }
    });

    let running = running.clone();
    sala.connect_command(move |command| {
        let orders = real.borrow_mut().player.request(command, Instant::now(), epoch_ms());
        match running.borrow().as_ref() {
            Some(soloist) => orders.into_iter().for_each(|order| soloist.send(order)),
            None => real.borrow().sala.volume_failed(),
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
        let (coleccion, window) = if demo {
            let state = Rc::new(RefCell::new(Demo::new()));
            state.borrow().show(&sala, 78_000);
            let (target, shared) = (sala.clone(), state.clone());
            sala.connect_command(move |command| {
                let mut demo = shared.borrow_mut();
                let position = demo.apply(command, target.position_ms());
                demo.show(&target, position);
            });
            let target = sala.clone();
            let coleccion = Coleccion::new(true, move |record, uri, done| {
                let tracks = ui::demo_tracks_of(&record, uri.as_deref());
                state.borrow_mut().play(tracks, uri.as_deref());
                state.borrow().show(&target, 0);
                done();
            });
            let window = ui::window(app, &sala, &coleccion, false);
            (coleccion, window)
        } else {
            let target = sala.clone();
            let coleccion = Coleccion::new(false, move |record, uri, done| {
                let sala = target.clone();
                glib::spawn_future_local(async move {
                    let result = gio::spawn_blocking(move || api::play_in(&record, uri.as_deref())).await;
                    done();
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => sala.notify(&ui::textos::play(&error)),
                        Err(_) => sala.notify("No pude reproducir"),
                    }
                });
            });
            let window = ui::window(app, &sala, &coleccion, true);
            connect_spotify(&sala, &soloist);
            room.replace(Some(sala.clone()));
            (coleccion, window)
        };
        window.present();
        // Sin foco inicial: el espacio pausa en vez de pulsar el primer botón.
        gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        #[cfg(debug_assertions)]
        capture::run(&window, &sala, &coleccion);
        #[cfg(not(debug_assertions))]
        drop(coleccion);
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
