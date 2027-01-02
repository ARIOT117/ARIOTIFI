pub mod buscar;
pub mod coleccion;
mod disco;
pub mod foco;
pub mod letra;
mod lienzo;
mod muestra;
mod pastilla;
mod portadas;
pub mod sala;
pub mod textos;

use crate::lyrics::{Lyrics, parse_lrc};
use crate::soloist::Problem;
use buscar::Buscar;
use coleccion::Coleccion;
use foco::Foco;
use gtk::prelude::*;
use pastilla::Pastilla;

const SPOTIFY: &str = include_str!("../../assets/icons/spoty-spotify-symbolic.svg");

#[derive(Clone, PartialEq)]
pub struct Track {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Dirección de la portada en Spotify, o `demo:nombre` para las incrustadas.
    pub cover_url: Option<String>,
    /// La versión chica, para las filas.
    pub thumb_url: Option<String>,
    pub duration_ms: u64,
}

pub fn demo_cover(url: &str) -> Option<&'static [u8]> {
    // Lo que siga a "#" solo distingue copias en la Colección de muestra.
    match url.split('#').next()? {
        "demo:luz" => Some(include_bytes!("../../assets/demo/luz.png")),
        "demo:rio" => Some(include_bytes!("../../assets/demo/rio.png")),
        "demo:nav" => Some(include_bytes!("../../assets/demo/nav.png")),
        _ => None,
    }
}

/// Las canciones del disco de muestra, hasta la página donde esté `uri`.
pub fn demo_tracks_of(record: &crate::api::Record, uri: Option<&str>) -> Vec<Track> {
    let mut all = Vec::new();
    let mut offset = 0;
    while let Ok((tracks, more)) = muestra::tracks(record, offset) {
        all.extend(tracks);
        if !more || uri.is_none_or(|u| all.iter().any(|t| t.uri == u)) {
            break;
        }
        offset += crate::api::PAGE;
    }
    all
}

/// Letra inventada de la demostración: una con tiempos, una sin ellos y una que falta.
pub fn demo_lyrics(uri: &str) -> Option<Lyrics> {
    match uri {
        "demo:luz" => Some(Lyrics::Synced(parse_lrc(include_str!("../../assets/demo/luz.lrc")))),
        "demo:rio" => Some(Lyrics::Plain(include_str!("../../assets/demo/rio.txt").trim().into())),
        // Ninguna canción de muestra sale a buscar letra a la red.
        _ if uri.starts_with("demo:") => Some(Lyrics::Missing),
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

/// Qué pasó con el reproductor y el botón que lo resuelve.
pub fn message(problem: &Problem) -> (&'static str, &'static str) {
    match problem {
        Problem::NotInstalled => ("Falta instalar el reproductor de Spotify.", "Instalar"),
        Problem::NoKey => (
            "Falta la clave de Spotify. En una terminal corre ~/.local/share/spoty/bin/soloist setup-api-key \
             --data-dir ~/.local/share/spoty/soloist, pega tu clave y vuelve aquí.",
            "Reintentar",
        ),
        Problem::NotPaired => (
            "Falta vincular Spoty. Abre Spotify en tu teléfono, entra a la lista de dispositivos y elige «Spoty».",
            "Reintentar",
        ),
        Problem::Expired => ("Tu copia de Soloist caducó.", "Actualizar"),
        Problem::Stopped(_) => ("El reproductor de Spotify se detuvo.", "Reintentar"),
    }
}

pub fn load_css() {
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

/// Los dos cuartos comparten fondo, barra superior, Buscar y aviso. `spotify`: con la cuenta de verdad.
pub fn window(
    app: &gtk::Application,
    sala: &sala::Sala,
    coleccion: &Coleccion,
    buscar: &Buscar,
    spotify: bool,
) -> (gtk::ApplicationWindow, Foco) {
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(300)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .vexpand(true)
        .build();
    stack.add_named(sala.body(), Some("sala"));
    stack.add_named(coleccion.root(), Some("coleccion"));

    let [room, shelf] = ["Sala", "Colección"].map(|name| {
        let button = gtk::ToggleButton::builder().label(name).valign(gtk::Align::Center).build();
        button.add_css_class("room");
        button
    });
    room.set_active(true);
    shelf.set_group(Some(&room));
    let rooms = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    rooms.append(&room);
    rooms.append(&shelf);

    let pill = Pastilla::new(sala, {
        let room = room.clone();
        move || {
            room.set_active(true);
            // La pastilla desaparece: el foco no puede quedarse en ella.
            room.grab_focus();
        }
    });
    let (target, other, shown, lit) = (stack.clone(), coleccion.clone(), pill.clone(), sala.clone());
    shelf.connect_toggled(move |shelf| {
        let away = shelf.is_active();
        target.set_visible_child_name(if away { "coleccion" } else { "sala" });
        shown.set_away(away);
        lit.set_away(away);
        if away {
            other.enter();
        }
    });
    let (source, other, shown) = (sala.clone(), coleccion.clone(), pill.clone());
    sala.connect_changed(move || {
        other.set_playing(source.current().map(|t| t.uri));
        shown.update();
    });

    let spotify_button = sala::flat(SPOTIFY, "Abrir en Spotify", 32, 21);
    spotify_button.set_visible(spotify);
    let source = sala.clone();
    spotify_button.connect_clicked(move |_| source.open_spotify(true));
    let find = gtk::Button::builder().label("Buscar  /").valign(gtk::Align::Center).build();
    find.add_css_class("find");
    let opened = buscar.clone();
    find.connect_clicked(move |_| opened.open());
    let end = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    end.append(&find);
    end.append(&spotify_button);
    end.append(&gtk::WindowControls::new(gtk::PackType::End));
    // El aviso de caducidad solo se ve en la Sala; la pastilla, fuera de ella.
    let notice = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    notice.append(sala.notice());
    let middle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    middle.append(pill.root());
    middle.append(&notice);
    shelf.connect_toggled(move |shelf| notice.set_visible(!shelf.is_active()));
    let bar = gtk::CenterBox::new();
    bar.add_css_class("topbar");
    bar.set_start_widget(Some(&rooms));
    bar.set_center_widget(Some(&middle));
    bar.set_end_widget(Some(&end));

    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&gtk::WindowHandle::builder().child(&bar).build());
    column.append(&stack);
    // La columna va encima del fondo y no cuenta para el tamaño mínimo:
    // así la ventana puede encogerse aunque la portada esté grande.
    let root = gtk::Overlay::builder().child(sala.background()).build();
    root.add_overlay(&column);
    root.add_overlay(buscar.root());
    root.add_overlay(sala.toast());
    // Con Buscar abierto, el tabulador no se va a lo que quedó detrás.
    let behind = column.clone();
    buscar.root().connect_visible_notify(move |finder| behind.set_can_focus(!finder.is_visible()));
    let (other, button) = (coleccion.clone(), shelf.clone());
    buscar.connect_login(move || {
        button.set_active(true);
        other.show_login();
    });

    let other = coleccion.clone();
    sala.background().connect_resize(move |_, width, height| {
        let other = other.clone();
        // No se pueden pedir tamaños nuevos a media asignación.
        gtk::glib::idle_add_local_once(move || other.fit(width, height));
    });

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Spoty")
        .default_width(1100)
        .default_height(760)
        .width_request(720)
        .height_request(560)
        .child(&root)
        .build();
    window.add_css_class("spoty");
    // Barra de título invisible: conserva sombra y esquinas, y la barra propia vive dentro.
    window.set_titlebar(Some(&gtk::Box::builder().visible(false).build()));
    sala.attach(&window);
    let shown = pill.clone();
    window.connect_suspended_notify(move |_| shown.update());
    let other = coleccion.clone();
    window.connect_close_request(move |_| {
        other.cancel_login();
        gtk::glib::Propagation::Proceed
    });

    let foco = Foco::new(&window, &column, sala, buscar, [&room, &shelf]);

    // Fase de burbuja: un campo de texto con el foco se queda con sus teclas.
    let keys = gtk::EventControllerKey::new();
    let (target, other) = (sala.clone(), coleccion.clone());
    let (finder, focused) = (buscar.clone(), foco.clone());
    keys.connect_key_pressed(move |keys, key, _, modifiers| {
        use gtk::gdk::{Key, ModifierType};
        match key {
            // Con Buscar abierto no se entra a Foco por debajo.
            Key::F11 if finder.is_open() => {}
            Key::F11 => focused.toggle(),
            // Primero se cierra Buscar; después, Foco.
            Key::Escape if finder.is_open() => finder.close(),
            Key::Escape if focused.is_on() => focused.leave(true),
            Key::k | Key::K if modifiers.contains(ModifierType::CONTROL_MASK) => finder.open(),
            _ if finder.is_open() => return gtk::glib::Propagation::Proceed,
            _ => return room_key(keys, key, modifiers, &target, &other, &shelf, &finder),
        }
        gtk::glib::Propagation::Stop
    });
    window.add_controller(keys);
    (window, foco)
}

/// Las teclas de los cuartos.
fn room_key(
    keys: &gtk::EventControllerKey,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
    target: &sala::Sala,
    other: &Coleccion,
    shelf: &gtk::ToggleButton,
    finder: &Buscar,
) -> gtk::glib::Propagation {
    use gtk::gdk::{Key, ModifierType};
    let away = shelf.is_active();
    if away
        && (key == Key::Escape || (key == Key::Left && modifiers.contains(ModifierType::ALT_MASK)))
        && other.back()
    {
        return gtk::glib::Propagation::Stop;
    }
    let shortcut = ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SUPER_MASK;
    let focus = keys
        .widget()
        .and_downcast::<gtk::Window>()
        .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w));
    let typing = focus.as_ref().is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>());
    if modifiers.intersects(shortcut) || typing {
        return gtk::glib::Propagation::Proceed;
    }
    // Botones, repisa y canciones usan el espacio para lo suyo; el cuarto en el que ya se está, no.
    let uses_space = focus.is_some_and(|f| {
        let here = f.has_css_class("room") && f.state_flags().contains(gtk::StateFlags::CHECKED);
        !here && (f.is::<gtk::Button>() || f.ancestor(gtk::ListBase::static_type()).is_some())
    });
    match key {
        Key::slash | Key::KP_Divide => finder.open(),
        Key::space if !uses_space => target.send(Command::PlayPause),
        Key::l | Key::L if !away => target.toggle_lyrics(),
        Key::Up if !away => target.step_volume(true),
        Key::Down if !away => target.step_volume(false),
        _ => return gtk::glib::Propagation::Proceed,
    }
    gtk::glib::Propagation::Stop
}
