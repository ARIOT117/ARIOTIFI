mod color;
mod lyrics;
mod paint;
mod settings;
mod ui;

use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;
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

    fn skip(&mut self, step: usize) -> u64 {
        let len = self.tracks.len();
        let step = if self.shuffle { glib::random_int_range(1, len as i32) as usize } else { step };
        self.index = (self.index + step) % len;
        0
    }

    fn show(&self, sala: &Sala, position: u64) {
        sala.set_modes(self.shuffle, self.repeat);
        sala.show(self.tracks.get(self.index), self.playing, position);
    }
}

fn main() -> glib::ExitCode {
    let demo = std::env::args().any(|a| a == "--demo");
    let app = gtk::Application::builder().application_id("io.github.ariot117.Spoty").build();
    if demo {
        // La demostración no debe despertar a un Spoty ya abierto.
        app.set_flags(gio::ApplicationFlags::NON_UNIQUE);
    }
    app.connect_startup(|_| ui::load_css());
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let sala = Sala::new();
        let window = ui::window(app, &sala);
        if demo {
            let state = Rc::new(RefCell::new(Demo::new()));
            state.borrow().show(&sala, 78_000);
            let target = sala.clone();
            sala.connect_command(move |command| {
                let mut demo = state.borrow_mut();
                let position = demo.apply(command, target.position_ms());
                demo.show(&target, position);
            });
        }
        window.present();
        #[cfg(debug_assertions)]
        capture(&window);
    });
    // GTK no conoce --demo, así que no recibe los argumentos.
    app.run_with_args::<&str>(&[])
}

/// Solo en compilación de depuración: con `SPOTY_SHOT=ruta.png` guarda la ventana y sale.
/// `SPOTY_SIZE=AxB` fija el tamaño, `SPOTY_CLICK=Siguiente,Pausar` pulsa esos botones y
/// `SPOTY_FOCUS=n` avanza el foco n veces.
/// Pensado para `GDK_BACKEND=broadway`, que no enseña nada en el escritorio.
#[cfg(debug_assertions)]
fn capture(window: &gtk::ApplicationWindow) {
    let Some(path) = std::env::var_os("SPOTY_SHOT") else {
        return;
    };
    let var = |name| std::env::var(name).unwrap_or_default();
    if let Some((w, h)) = var("SPOTY_SIZE").split_once('x') {
        let (w, h) = (w.parse().unwrap_or(1100), h.parse().unwrap_or(760));
        window.set_default_size(w, h);
        // Broadway finge un monitor de 1024x768; el mínimo sí se respeta por encima de eso.
        window.set_size_request(w, h);
    }
    let window = window.clone();
    glib::spawn_future_local(async move {
        let wait = || glib::timeout_future(std::time::Duration::from_millis(900));
        wait().await;
        for name in var("SPOTY_CLICK").split(',').filter(|n| !n.is_empty()) {
            if let Some(button) = find_button(window.upcast_ref(), name) {
                button.emit_clicked();
            }
            wait().await;
        }
        for _ in 0..var("SPOTY_FOCUS").parse().unwrap_or(0) {
            window.child_focus(gtk::DirectionType::TabForward);
            gtk::prelude::GtkWindowExt::set_focus_visible(&window, true);
        }
        wait().await;
        let (w, h) = (window.width(), window.height());
        let snapshot = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(&window)).snapshot(&snapshot, w.into(), h.into());
        let renderer = gtk::gsk::CairoRenderer::new();
        if let (Some(node), Ok(())) = (snapshot.to_node(), renderer.realize_for_display(&gtk::prelude::WidgetExt::display(&window))) {
            let area = gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
            if let Err(error) = renderer.render_texture(node, Some(&area)).save_to_png(&path) {
                eprintln!("No se pudo guardar la captura: {error}");
            }
            renderer.unrealize();
        }
        window.close();
    });
}

#[cfg(debug_assertions)]
fn find_button(widget: &gtk::Widget, tooltip: &str) -> Option<gtk::Button> {
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && button.tooltip_text().as_deref() == Some(tooltip)
    {
        return Some(button.clone());
    }
    std::iter::successors(widget.first_child(), |w| w.next_sibling()).find_map(|w| find_button(&w, tooltip))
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
