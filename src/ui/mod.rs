pub mod sala;

use gtk::prelude::*;

#[derive(Clone)]
#[allow(dead_code)] // `uri` y `album` los usan las tareas que hablan con Spotify.
pub struct Track {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Ruta local de la portada, o `demo:nombre` para las incrustadas.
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

#[derive(Clone, Copy, PartialEq)]
pub enum Repeat {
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
    window
}
