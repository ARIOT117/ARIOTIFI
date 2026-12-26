// Teclas multimedia y controles del escritorio (MPRIS) sobre D-Bus. Lo que llega por el bus no es de fiar.

use crate::ui::sala::{self, Sala};
use crate::ui::{Command, Repeat, Track};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;

/// Lo que se publica; la posición va aparte porque avanza sola.
#[derive(Clone, PartialEq, Default)]
struct State {
    track: Option<Track>,
    playing: bool,
    shuffle: bool,
    repeat: Repeat,
    volume: u8,
    art: Option<PathBuf>,
    /// Se ve lo último que sonó: no hay nada activo que mover.
    resting: bool,
}

/// Las órdenes de la Sala que cumplen un método de `Player`.
fn method(name: &str, args: &glib::Variant, state: &State, position: u64) -> Vec<Command> {
    let playing = state.playing;
    let duration = state.track.as_ref().map_or(0, |t| t.duration_ms);
    // Lo que se publica como imposible tampoco se manda.
    let can = |name| property(name, state) == Some(true.to_variant());
    let command = match name {
        "Next" => can("CanGoNext").then_some(Command::Next),
        "Previous" => can("CanGoPrevious").then_some(Command::Previous),
        "PlayPause" => can("CanPause").then_some(Command::PlayPause),
        "Play" => (!playing && can("CanPlay")).then_some(Command::PlayPause),
        "Pause" | "Stop" => playing.then_some(Command::PlayPause),
        "Seek" if can("CanSeek") => args.get::<(i64,)>().map(|(offset,)| {
            let target = (position as i64).saturating_add(offset / 1000).max(0) as u64;
            // Pasado el final cuenta como "siguiente", según la norma.
            if target > duration { Command::Next } else { Command::Seek(target) }
        }),
        "SetPosition" => args.get::<(glib::variant::ObjectPath, i64)>().and_then(|(id, us)| {
            let same = state.track.as_ref().is_some_and(|t| track_path(&t.uri) == id.as_str());
            let us = u64::try_from(us).ok()?;
            (same && can("CanSeek") && us <= duration.saturating_mul(1000)).then_some(Command::Seek(us / 1000))
        }),
        _ => None,
    };
    command.into_iter().collect()
}

/// Lo mismo para una propiedad que se escribe (menos el volumen).
fn write(name: &str, value: &glib::Variant, state: &State) -> Vec<Command> {
    let step = |repeat| match repeat {
        Repeat::Off => 0,
        Repeat::All => 1,
        Repeat::One => 2,
    };
    match (name, value.str()) {
        ("Shuffle", _) if value.get::<bool>().is_some_and(|on| on != state.shuffle) => vec![Command::Shuffle],
        ("LoopStatus", Some(wanted)) => {
            let Some(wanted) = [Repeat::Off, Repeat::All, Repeat::One].into_iter().find(|r| loop_status(*r) == wanted)
            else {
                return Vec::new();
            };
            // La Sala solo sabe avanzar al modo siguiente.
            vec![Command::Repeat; (step(wanted) + 3 - step(state.repeat)) % 3]
        }
        _ => Vec::new(),
    }
}

fn volume(value: &glib::Variant) -> Option<u8> {
    let volume = value.get::<f64>().filter(|v| !v.is_nan())?;
    Some((volume.clamp(0.0, 1.0) * 100.0).round() as u8)
}

fn loop_status(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "None",
        Repeat::All => "Playlist",
        Repeat::One => "Track",
    }
}

fn property(name: &str, state: &State) -> Option<glib::Variant> {
    let has = state.track.is_some();
    Some(match name {
        "PlaybackStatus" => match (has, state.playing) {
            (false, _) => "Stopped",
            (true, true) => "Playing",
            (true, false) => "Paused",
        }
        .to_variant(),
        "LoopStatus" => loop_status(state.repeat).to_variant(),
        "Shuffle" => state.shuffle.to_variant(),
        "Metadata" => metadata(state),
        "Volume" => (f64::from(state.volume) / 100.0).to_variant(),
        "Rate" | "MinimumRate" | "MaximumRate" => 1.0.to_variant(),
        "CanPlay" | "CanPause" => has.to_variant(),
        "CanGoNext" | "CanGoPrevious" => (has && !state.resting).to_variant(),
        "CanSeek" => (!state.resting && state.track.as_ref().is_some_and(|t| t.duration_ms > 0)).to_variant(),
        "CanControl" => true.to_variant(),
        _ => return None,
    })
}

/// Las propiedades que cambiaron.
fn changes(old: &State, new: &State) -> Vec<&'static str> {
    const WATCHED: [&str; 10] = [
        "PlaybackStatus", "LoopStatus", "Shuffle", "Metadata", "Volume", "CanPlay", "CanPause", "CanGoNext",
        "CanGoPrevious", "CanSeek",
    ];
    WATCHED.into_iter().filter(|name| property(name, old) != property(name, new)).collect()
}

/// Si la posición dio un salto que el avance normal no explica.
fn jumped(old: &State, old_position: u64, elapsed_ms: u64, new: &State, new_position: u64) -> bool {
    let (Some(a), Some(b)) = (&old.track, &new.track) else { return false };
    let expected = if old.playing { (old_position + elapsed_ms).min(a.duration_ms) } else { old_position };
    a.uri == b.uri && new_position.abs_diff(expected) > 1000
}

fn track_path(uri: &str) -> String {
    // Las rutas de D-Bus no admiten los dos puntos de una uri.
    let id = glib::compute_checksum_for_string(glib::ChecksumType::Md5, uri).expect("md5");
    format!("/io/github/ariot117/Spoty/track/{id}")
}

fn metadata(state: &State) -> glib::Variant {
    let data = glib::VariantDict::new(None);
    let path = |p: &str| glib::variant::ObjectPath::try_from(p.to_string()).expect("ruta de D-Bus");
    let Some(track) = &state.track else {
        data.insert("mpris:trackid", path("/org/mpris/MediaPlayer2/TrackList/NoTrack"));
        return data.end();
    };
    data.insert("mpris:trackid", path(&track_path(&track.uri)));
    data.insert("mpris:length", i64::try_from(track.duration_ms.saturating_mul(1000)).unwrap_or(i64::MAX));
    data.insert("xesam:title", &track.title);
    data.insert("xesam:artist", vec![track.artist.clone()]);
    data.insert("xesam:album", &track.album);
    if let Some(url) = sala::spotify_url(&track.uri) {
        data.insert("xesam:url", url);
    }
    if let Some(url) = state.art.as_ref().and_then(|file| glib::filename_to_uri(file, None).ok()) {
        data.insert("mpris:artUrl", url.as_str());
    }
    data.end()
}

const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const INTERFACES: &str = r#"<node>
<interface name="org.mpris.MediaPlayer2">
 <method name="Raise"/><method name="Quit"/>
 <property name="CanQuit" type="b" access="read"/>
 <property name="CanRaise" type="b" access="read"/>
 <property name="HasTrackList" type="b" access="read"/>
 <property name="Identity" type="s" access="read"/>
 <property name="DesktopEntry" type="s" access="read"/>
 <property name="SupportedUriSchemes" type="as" access="read"/>
 <property name="SupportedMimeTypes" type="as" access="read"/>
</interface>
<interface name="org.mpris.MediaPlayer2.Player">
 <method name="Next"/><method name="Previous"/><method name="Pause"/><method name="PlayPause"/>
 <method name="Stop"/><method name="Play"/>
 <method name="Seek"><arg name="Offset" type="x" direction="in"/></method>
 <method name="SetPosition"><arg name="TrackId" type="o" direction="in"/><arg name="Position" type="x" direction="in"/></method>
 <method name="OpenUri"><arg name="Uri" type="s" direction="in"/></method>
 <signal name="Seeked"><arg name="Position" type="x"/></signal>
 <property name="PlaybackStatus" type="s" access="read"/>
 <property name="LoopStatus" type="s" access="readwrite"/>
 <property name="Rate" type="d" access="readwrite"/>
 <property name="Shuffle" type="b" access="readwrite"/>
 <property name="Metadata" type="a{sv}" access="read"/>
 <property name="Volume" type="d" access="readwrite"/>
 <property name="Position" type="x" access="read"/>
 <property name="MinimumRate" type="d" access="read"/>
 <property name="MaximumRate" type="d" access="read"/>
 <property name="CanGoNext" type="b" access="read"/>
 <property name="CanGoPrevious" type="b" access="read"/>
 <property name="CanPlay" type="b" access="read"/>
 <property name="CanPause" type="b" access="read"/>
 <property name="CanSeek" type="b" access="read"/>
 <property name="CanControl" type="b" access="read"/>
</interface>
</node>"#;

fn snapshot(sala: &Sala) -> State {
    let (shuffle, repeat) = sala.modes();
    let track = sala.current();
    State { playing: sala.playing() && track.is_some(), shuffle, repeat, volume: sala.volume(), art: sala.art(), resting: sala.resting(), track }
}

fn root_property(name: &str) -> glib::Variant {
    match name {
        "CanRaise" => true.to_variant(),
        "Identity" => "Spoty".to_variant(),
        "DesktopEntry" => "io.github.ariot117.Spoty".to_variant(),
        "SupportedUriSchemes" | "SupportedMimeTypes" => Vec::<String>::new().to_variant(),
        // CanQuit y HasTrackList.
        _ => false.to_variant(),
    }
}

fn register(bus: &gio::DBusConnection, sala: &Sala, window: &gtk::ApplicationWindow) -> Result<(), glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(INTERFACES)?;
    let info = |name| node.lookup_interface(name).expect("interfaz declarada arriba");
    let shown = window.downgrade();
    bus.register_object(PATH, &info(ROOT))
        .method_call(move |_, _, _, _, method, _, call| {
            if method == "Raise"
                && let Some(window) = shown.upgrade()
            {
                window.present();
            }
            call.return_value(None);
        })
        .property(|_, _, _, _, name| root_property(name))
        .build()?;

    let (source, target, writer) = (sala.clone(), sala.clone(), sala.clone());
    bus.register_object(PATH, &info(PLAYER))
        .method_call(move |_, _, _, _, name, args, call| {
            if name == "OpenUri" {
                call.return_dbus_error("org.freedesktop.DBus.Error.NotSupported", "Spoty no abre direcciones");
                return;
            }
            // El mismo camino que los botones de la Sala, con su reversión.
            let commands = method(name, &args, &snapshot(&target), target.position_ms());
            commands.into_iter().for_each(|command| target.send(command));
            call.return_value(None);
        })
        .property(move |_, _, _, _, name| match name {
            "Position" => (source.position_ms() as i64 * 1000).to_variant(),
            _ => property(name, &snapshot(&source)).unwrap_or_else(|| false.to_variant()),
        })
        .set_property(move |_, _, _, _, name, value| {
            match (name, volume(&value)) {
                ("Volume", Some(volume)) => writer.choose_volume(volume),
                _ => write(name, &value, &snapshot(&writer)).into_iter().for_each(|command| writer.send(command)),
            }
            true
        })
        .build()?;
    Ok(())
}

fn announce(bus: &gio::DBusConnection, state: &State, names: &[&str]) {
    let values = glib::VariantDict::new(None);
    for &name in names {
        if let Some(value) = property(name, state) {
            values.insert_value(name, &value);
        }
    }
    let body = glib::Variant::tuple_from_iter([PLAYER.to_variant(), values.end(), Vec::<String>::new().to_variant()]);
    let _ = bus.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&body));
}

/// Los reproductores que hay que mirar para pausar cuando Spoty empieza a sonar.
fn others<'a>(names: &'a [String], own: &'a str) -> impl Iterator<Item = &'a str> {
    names.iter().map(String::as_str).filter(move |name| {
        let player = name.strip_prefix(ROOT).and_then(|rest| rest.strip_prefix('.'));
        // Spotify puede reflejar por Connect lo que suena aquí y playerctld reenvía al activo: pausarlos pausaría a Spoty.
        *name != own && player.is_some_and(|p| !matches!(p.split('.').next(), Some("spotify" | "playerctld")))
    })
}

/// GNOME no suelta las teclas de música mientras el reproductor que tiene diga "Playing".
async fn pause_others(bus: gio::DBusConnection, own: &str) {
    let call = |to: &str, path: &str, interface: &str, method: &str, args: Option<glib::Variant>| {
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        bus.call_future(Some(to), path, interface, method, args.as_ref(), None, flags, 500)
    };
    let dbus = "org.freedesktop.DBus";
    let reply = call(dbus, "/org/freedesktop/DBus", dbus, "ListNames", None).await;
    let Some((names,)) = reply.ok().and_then(|r| r.get::<(Vec<String>,)>()) else { return };
    for name in others(&names, own) {
        let args = (PLAYER, "PlaybackStatus").to_variant();
        let status = call(name, PATH, "org.freedesktop.DBus.Properties", "Get", Some(args)).await;
        let status = status.ok().and_then(|r| r.try_child_value(0)?.as_variant());
        if status.as_ref().and_then(|s| s.str()) == Some("Playing") {
            let _ = call(name, PATH, PLAYER, "Pause", None).await;
        }
    }
}

/// Si el aviso de otro reproductor dice que dejó de sonar.
fn stopped(parameters: &glib::Variant) -> bool {
    let status = parameters
        .get::<(String, glib::VariantDict, Vec<String>)>()
        .and_then(|(_, changed, _)| changed.lookup::<String>("PlaybackStatus").ok().flatten());
    status.is_some_and(|s| s != "Playing")
}

/// GNOME solo pasa las teclas a quien avisa que suena cuando el actual ya calló: si otro calla o se va, se repite.
fn watch_others(bus: &gio::DBusConnection, sala: &Sala) -> [gio::SignalSubscription; 2] {
    let repeat = |sala: Sala| {
        move |bus: &gio::DBusConnection| {
            let state = snapshot(&sala);
            if state.playing {
                announce(bus, &state, &["PlaybackStatus"]);
            }
        }
    };
    let (quiet, gone) = (repeat(sala.clone()), repeat(sala.clone()));
    let changed = bus.subscribe_to_signal(
        None,
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        Some(PATH),
        Some(PLAYER),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let own = signal.connection.unique_name();
            if own.as_deref() != Some(signal.sender_name) && stopped(signal.parameters) {
                quiet(signal.connection);
            }
        },
    );
    let left = bus.subscribe_to_signal(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        Some(ROOT),
        gio::DBusSignalFlags::MATCH_ARG0_NAMESPACE,
        move |signal| {
            if signal.parameters.get::<(String, String, String)>().is_some_and(|(_, _, new)| new.is_empty()) {
                gone(signal.connection);
            }
        },
    );
    [changed, left]
}

/// Avisa por el bus de lo que cambió desde la vez anterior. Con `own`, al empezar a sonar pausa a los demás.
fn publish(bus: &gio::DBusConnection, sala: &Sala, last: &mut (State, u64, Instant), own: Option<&'static str>) {
    let (state, position, now) = (snapshot(sala), sala.position_ms(), Instant::now());
    let (old, old_position, at) = std::mem::replace(last, (state.clone(), position, now));
    let changed = changes(&old, &state);
    if !changed.is_empty() {
        announce(bus, &state, &changed);
    }
    if let Some(own) = own
        && !old.playing
        && state.playing
    {
        glib::spawn_future_local(pause_others(bus.clone(), own));
    }
    let elapsed = now.saturating_duration_since(at).as_millis() as u64;
    if jumped(&old, old_position, elapsed, &state, position) {
        let body = (position as i64 * 1000,).to_variant();
        let _ = bus.emit_signal(None, PATH, PLAYER, "Seeked", Some(&body));
    }
}

/// Se anuncia en el bus de sesión. Sin bus, o con el nombre ya tomado, la app sigue igual.
pub fn run(sala: &Sala, window: &gtk::ApplicationWindow, demo: bool) {
    let name = if demo { "org.mpris.MediaPlayer2.spoty.demo" } else { "org.mpris.MediaPlayer2.spoty" };
    let (sala, window) = (sala.clone(), window.clone());
    gio::bus_own_name(
        gio::BusType::Session,
        name,
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        move |bus, _| {
            if let Err(error) = register(&bus, &sala, &window) {
                eprintln!("No se pudieron activar las teclas multimedia: {error}");
                return;
            }
            let last = RefCell::new((snapshot(&sala), sala.position_ms(), Instant::now()));
            let source = sala.clone();
            let watching = watch_others(&bus, &sala);
            let pause = (!demo).then_some(name);
            sala.connect_changed(move || {
                // Las suscripciones viven lo que viva este aviso.
                let _ = &watching;
                publish(&bus, &source, &mut last.borrow_mut(), pause);
            });
        },
        |_, _| {},
        |_, name| eprintln!("Sin teclas multimedia: no se pudo tomar el nombre {name}"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            track: Some(Track {
                uri: "spotify:track:abc".into(),
                title: "Título".into(),
                artist: "Artista".into(),
                album: "Álbum".into(),
                cover_url: None,
                thumb_url: None,
                duration_ms: 200_000,
            }),
            playing: true,
            volume: 60,
            ..State::default()
        }
    }

    fn call(name: &str, args: impl ToVariant, state: &State) -> Vec<Command> {
        method(name, &args.to_variant(), state, 50_000)
    }

    fn position(id: &str, us: i64) -> glib::Variant {
        (glib::variant::ObjectPath::try_from(id.to_string()).unwrap(), us).to_variant()
    }

    #[test]
    fn what_arrives_by_dbus_is_checked() {
        let now = state();
        let id = track_path("spotify:track:abc");
        assert!(matches!(method("SetPosition", &position(&id, 3_000_000), &now, 0)[..], [Command::Seek(3000)]));
        for (path, us) in [(id.as_str(), -1), (id.as_str(), 200_000_001), (id.as_str(), i64::MAX), ("/otra", 1000)] {
            assert!(method("SetPosition", &position(path, us), &now, 0).is_empty(), "{path} {us}");
        }
        assert!(matches!(call("Seek", (10_000_000i64,), &now)[..], [Command::Seek(60_000)]));
        assert!(matches!(call("Seek", (i64::MIN,), &now)[..], [Command::Seek(0)]));
        assert!(matches!(call("Seek", (i64::MAX,), &now)[..], [Command::Next]));
        assert!(call("Seek", ("texto",), &now).is_empty());
        assert!(call("Seek", (1i64,), &State::default()).is_empty());
        assert!(call("OpenUri", ("file:///etc/passwd",), &now).is_empty());

        for (value, expected) in [(-3.0, Some(0)), (0.5, Some(50)), (9e9, Some(100)), (f64::NAN, None)] {
            assert_eq!(volume(&value.to_variant()), expected, "{value}");
        }
        assert_eq!(volume(&"alto".to_variant()), None);
    }

    #[test]
    fn controls_only_do_what_is_missing() {
        let playing = state();
        let paused = State { playing: false, ..state() };
        assert!(call("Play", (), &playing).is_empty());
        assert!(call("Pause", (), &paused).is_empty());
        assert!(call("Stop", (), &paused).is_empty());
        for (name, now) in [("Play", &paused), ("Pause", &playing), ("Stop", &playing), ("PlayPause", &paused)] {
            assert!(matches!(call(name, (), now)[..], [Command::PlayPause]), "{name}");
        }
        assert!(matches!(call("Next", (), &playing)[..], [Command::Next]));
        assert!(matches!(call("Previous", (), &playing)[..], [Command::Previous]));

        assert!(write("Shuffle", &false.to_variant(), &playing).is_empty());
        assert!(matches!(write("Shuffle", &true.to_variant(), &playing)[..], [Command::Shuffle]));
        assert!(matches!(write("LoopStatus", &"Track".to_variant(), &playing)[..], [Command::Repeat, Command::Repeat]));
        assert!(write("LoopStatus", &"None".to_variant(), &playing).is_empty());
        assert!(write("LoopStatus", &"Otra".to_variant(), &playing).is_empty());
        assert!(write("Rate", &2.0.to_variant(), &playing).is_empty());
    }

    #[test]
    fn what_cannot_be_done_sends_nothing() {
        let nothing = State::default();
        for name in ["Play", "PlayPause", "Next", "Previous", "Pause", "Stop"] {
            assert!(call(name, (), &nothing).is_empty(), "{name}");
        }
        let resting = State { playing: false, resting: true, ..state() };
        assert!(call("Next", (), &resting).is_empty());
        assert!(call("Previous", (), &resting).is_empty());
        assert!(call("Seek", (1_000_000i64,), &resting).is_empty());
        let id = track_path("spotify:track:abc");
        assert!(method("SetPosition", &position(&id, 1_000_000), &resting, 0).is_empty());
        assert!(matches!(call("Play", (), &resting)[..], [Command::PlayPause]));
        for (name, can) in [("CanGoNext", false), ("CanGoPrevious", false), ("CanSeek", false), ("CanPlay", true)] {
            assert_eq!(property(name, &resting), Some(can.to_variant()), "{name}");
        }
    }

    #[test]
    fn signals_only_when_something_changes() {
        let now = state();
        assert!(changes(&now, &now.clone()).is_empty());
        assert_eq!(changes(&now, &State { playing: false, ..state() }), ["PlaybackStatus"]);
        assert_eq!(changes(&now, &State { volume: 61, ..state() }), ["Volume"]);
        let art = State { art: Some("/tmp/a".into()), ..state() };
        assert_eq!(changes(&now, &art), ["Metadata"]);
        let gone = changes(&now, &State { playing: false, track: None, ..state() });
        for name in ["PlaybackStatus", "Metadata", "CanPlay", "CanPause", "CanSeek", "CanGoNext", "CanGoPrevious"] {
            assert!(gone.contains(&name), "{name}");
        }

        // Avanzar no es saltar; en pausa, quedarse tampoco.
        assert!(!jumped(&now, 10_000, 5_000, &now, 15_200));
        assert!(jumped(&now, 10_000, 5_000, &now, 60_000));
        assert!(jumped(&now, 10_000, 5_000, &now, 10_000));
        let paused = State { playing: false, ..state() };
        assert!(!jumped(&paused, 10_000, 60_000, &paused, 10_000));
        // Otra canción se anuncia con Metadata, no con Seeked.
        let mut other = state();
        other.track.as_mut().unwrap().uri = "spotify:track:xyz".into();
        assert!(!jumped(&now, 10_000, 0, &other, 0));
    }

    #[test]
    fn spotify_playerctld_and_itself_are_never_paused() {
        let names: Vec<String> = [
            "org.mpris.MediaPlayer2.spoty",
            "org.mpris.MediaPlayer2.spotify",
            "org.mpris.MediaPlayer2.spotify.instance7",
            "org.mpris.MediaPlayer2.playerctld",
            "org.mpris.MediaPlayer2.brave.instance2",
            "org.mpris.MediaPlayer2.spotifyd",
            "org.gnome.Shell",
            ":1.5",
        ]
        .map(String::from)
        .into();
        let found: Vec<_> = others(&names, "org.mpris.MediaPlayer2.spoty").collect();
        assert_eq!(found, ["org.mpris.MediaPlayer2.brave.instance2", "org.mpris.MediaPlayer2.spotifyd"]);

        let body = |status: &str| {
            let changed = glib::VariantDict::new(None);
            changed.insert("PlaybackStatus", status);
            glib::Variant::tuple_from_iter([PLAYER.to_variant(), changed.end(), Vec::<String>::new().to_variant()])
        };
        assert!(stopped(&body("Paused")) && stopped(&body("Stopped")) && !stopped(&body("Playing")));
        assert!(!stopped(&"otra cosa".to_variant()));
    }

    /// En un bus privado, con reproductores de mentiras.
    #[test]
    fn only_those_playing_are_asked_to_pause() {
        let server = gio::TestDBus::new(gio::TestDBusFlags::NONE);
        server.up();
        let address = server.bus_address().unwrap();
        let connect = || {
            let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
            gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap()
        };
        let context = glib::MainContext::new();
        let paused: std::rc::Rc<RefCell<Vec<&str>>> = Default::default();
        context
            .with_thread_default(|| {
                let node = gio::DBusNodeInfo::for_xml(INTERFACES).unwrap();
                let players = [("brave", "Playing"), ("vlc", "Paused"), ("spotify", "Playing")].map(|(who, status)| {
                    let bus = connect();
                    let log = paused.clone();
                    bus.register_object(PATH, &node.lookup_interface(PLAYER).unwrap())
                        .method_call(move |_, _, _, _, method, _, call| {
                            assert_eq!(method, "Pause");
                            log.borrow_mut().push(who);
                            call.return_value(None);
                        })
                        .property(move |_, _, _, _, _| status.to_variant())
                        .build()
                        .unwrap();
                    let (dbus, name) = ("org.freedesktop.DBus", format!("{ROOT}.{who}"));
                    let args = (name, 0u32).to_variant();
                    let flags = gio::DBusCallFlags::NONE;
                    bus.call_sync(
                        Some(dbus), "/org/freedesktop/DBus", dbus, "RequestName", Some(&args), None, flags, 1000,
                        gio::Cancellable::NONE,
                    )
                    .unwrap();
                    bus
                });
                context.block_on(pause_others(connect(), "org.mpris.MediaPlayer2.spoty"));
                drop(players);
            })
            .unwrap();
        assert_eq!(*paused.borrow(), ["brave"]);
        server.down();
    }

    #[test]
    fn publishes_the_song_and_its_cached_cover() {
        let with_art = State { art: Some("/tmp/con espacio".into()), ..state() };
        let data = glib::VariantDict::new(Some(&metadata(&with_art)));
        let text = |key| data.lookup::<String>(key).unwrap().unwrap();
        assert_eq!(text("xesam:title"), "Título");
        assert_eq!(text("mpris:artUrl"), "file:///tmp/con%20espacio");
        assert_eq!(text("xesam:url"), "https://open.spotify.com/track/abc");
        assert_eq!(data.lookup::<i64>("mpris:length").unwrap(), Some(200_000_000));
        assert_eq!(data.lookup::<Vec<String>>("xesam:artist").unwrap().unwrap(), ["Artista"]);
    }
}
