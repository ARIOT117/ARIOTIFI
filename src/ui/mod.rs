pub mod letra;
pub mod sala;

use crate::lyrics::{Lyrics, parse_lrc};
use gtk::prelude::*;

#[derive(Clone)]
pub struct Track {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Dirección de la portada en Spotify, o `demo:nombre` para las incrustadas.
    pub cover_url: Option<String>,
    pub duration_ms: u64,
}

pub fn demo_cover(url: &str) -> Option<&'static [u8]> {
    match url {
        "demo:luz" => Some(include_bytes!("../../assets/demo/luz.png")),
        "demo:rio" => Some(include_bytes!("../../assets/demo/rio.png")),
        "demo:nav" => Some(include_bytes!("../../assets/demo/nav.png")),
        _ => None,
    }
}

/// Letra inventada de la demostración: una con tiempos, una sin ellos y una que falta.
pub fn demo_lyrics(uri: &str) -> Option<Lyrics> {
    match uri {
        "demo:luz" => Some(Lyrics::Synced(parse_lrc(include_str!("../../assets/demo/luz.lrc")))),
        "demo:rio" => Some(Lyrics::Plain(include_str!("../../assets/demo/rio.txt").trim().into())),
        "demo:nav" => Some(Lyrics::Missing),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// Lo que pide el usuario desde la Sala.
#[derive(Clone, Copy)]
pub enum Command {
    PlayPause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Seek(u64),
    Volume(u8),
    /// El avance llegó al final de la canción.
    Ended,
}

pub fn load_css() {
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

pub fn window(app: &gtk::Application, sala: &sala::Sala) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Spoty")
        .default_width(1100)
        .default_height(760)
        .width_request(720)
        .height_request(560)
        .child(sala.root())
        .build();
    window.add_css_class("spoty");
    // Barra de título invisible: conserva sombra y esquinas, y la barra propia vive en la Sala.
    window.set_titlebar(Some(&gtk::Box::builder().visible(false).build()));
    sala.attach(&window);
    // Fase de burbuja: un campo de texto con el foco se queda con su "l".
    let keys = gtk::EventControllerKey::new();
    let target = sala.clone();
    keys.connect_key_pressed(move |keys, key, _, modifiers| {
        let shortcut = gtk::gdk::ModifierType::CONTROL_MASK
            | gtk::gdk::ModifierType::ALT_MASK
            | gtk::gdk::ModifierType::SUPER_MASK;
        let typing = keys
            .widget()
            .and_downcast::<gtk::Window>()
            .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w))
            .is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>());
        if modifiers.intersects(shortcut) || typing {
            return gtk::glib::Propagation::Proceed;
        }
        match key {
            gtk::gdk::Key::l | gtk::gdk::Key::L => target.toggle_lyrics(),
            gtk::gdk::Key::Up => target.step_volume(true),
            gtk::gdk::Key::Down => target.step_volume(false),
            _ => return gtk::glib::Propagation::Proceed,
        }
        gtk::glib::Propagation::Stop
    });
    window.add_controller(keys);
    window
}
