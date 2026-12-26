// Mensajes de Soloist a estado, y lo que la ventana debe enseñar mientras Soloist confirma.
// Todo lo que llega por el canal se trata como no confiable.

use crate::api;
use crate::soloist::{self, Problem};
use crate::ui::{self, Repeat, Track};
use serde_json::Value;
use std::time::{Duration, Instant};

pub const MAX_MESSAGE: usize = 4 << 20;
const MAX_TEXT: usize = 300;
const MAX_URL: usize = 2000;
const MAX_QUEUE: usize = 50;
const MAX_DURATION: u64 = 24 * 3600 * 1000;
/// Cuánto se sostiene un toque sin confirmación antes de creerle otra vez a Soloist.
pub const HOLD: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Anchor {
    pub position_ms: u64,
    pub timestamp_ms: u64,
    pub speed: f64,
}

/// Duración 0 es desconocida: no detiene la posición en el inicio.
pub fn clamp_position(position_ms: u64, duration_ms: u64) -> u64 {
    position_ms.min(if duration_ms == 0 { MAX_DURATION } else { duration_ms })
}

impl Anchor {
    /// Posición en `now_ms` (epoch), sin salirse de la canción ni ir hacia atrás.
    pub fn at(&self, now_ms: u64, duration_ms: u64) -> u64 {
        let elapsed = now_ms.saturating_sub(self.timestamp_ms) as f64 * self.speed;
        clamp_position(self.position_ms.saturating_add(elapsed as u64), duration_ms)
    }
}

#[derive(Default)]
pub struct Playback {
    pub status: Status,
    pub track: Option<Track>,
    pub anchor: Anchor,
    pub volume: Option<u8>,
    pub active: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Uri de la lista o disco de donde sale lo que suena; puede faltar.
    pub context: String,
}

pub enum Event {
    Auth { logged_in: bool, active: bool },
    State(Box<Playback>),
    Position(Anchor),
    Volume(u8),
    /// La orden de volumen no llegó; lleva el que se pidió.
    VolumeFailed(u8),
    Active(bool),
    Options { shuffle: bool, repeat: Repeat },
    #[allow(dead_code)] // Lo usará la cola.
    Queue(Vec<Track>),
    Error(String),
    /// No llegó la orden de poner esta dirección.
    PlayFailed(String),
    /// Soloist se cayó; lo que sonaba ya no suena.
    Lost,
    Problem(Problem),
    Ignored,
}

/// Sin controles (un NUL tumbaría la ventana) y con tope.
fn text(value: &Value, max: usize) -> String {
    value.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(max).collect()
}

fn number(value: &Value) -> u64 {
    // `as` satura: negativos y NaN quedan en 0.
    value.as_f64().unwrap_or(0.0) as u64
}

fn volume(value: &Value) -> Option<u8> {
    value.as_f64().map(|v| v.round().clamp(0.0, 100.0) as u8)
}

fn anchor(value: &Value) -> Anchor {
    Anchor {
        position_ms: number(&value["position_ms"]).min(MAX_DURATION),
        timestamp_ms: number(&value["timestamp_ms"]),
        speed: value["speed"].as_f64().unwrap_or(0.0).clamp(0.0, 10.0),
    }
}

fn options(value: &Value) -> (bool, Repeat) {
    let repeat = match value["repeat"].as_str() {
        Some("context") => Repeat::All,
        Some("track") => Repeat::One,
        _ => Repeat::Off,
    };
    (value["shuffle"].as_bool().unwrap_or(false), repeat)
}

fn name(entity: &Value) -> String {
    text(&entity["decorations"]["identity"]["name"], MAX_TEXT)
}

/// Sin nombre (un anuncio, o nada) no hay canción que enseñar.
fn track(entity: &Value) -> Option<Track> {
    let title = name(entity);
    if title.is_empty() {
        return None;
    }
    let decorations = &entity["decorations"];
    let artists: Vec<_> = decorations["creators"]
        .as_array()
        .into_iter()
        .flatten()
        .take(10)
        .map(|c| name(&c["entity"]))
        .filter(|n| !n.is_empty())
        .collect();
    let size = |cover: &Value| match cover["size"].as_str() {
        Some("xlarge") => 3,
        Some("large") => 2,
        Some("default") => 1,
        _ => 0,
    };
    let cover_url = decorations["visual_identity"]["cover"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["url"].as_str().is_some_and(|u| !u.is_empty() && u.len() <= MAX_URL))
        .max_by_key(|c| size(c))
        .map(|c| text(&c["url"], MAX_URL));
    Some(Track {
        uri: text(&entity["uri"], MAX_TEXT),
        title,
        artist: artists.join(", ").chars().take(MAX_TEXT).collect(),
        album: name(&decorations["parent"]["entity"]),
        // La cola de Soloist no sale en filas: no hace falta otra.
        thumb_url: cover_url.clone(),
        cover_url,
        duration_ms: number(&decorations["playback"]["duration_ms"]).min(MAX_DURATION),
    })
}

pub fn parse(json: &str) -> Event {
    if json.len() > MAX_MESSAGE {
        return Event::Ignored;
    }
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Event::Ignored;
    };
    let flag = |key: &str| v[key].as_bool().unwrap_or(false);
    match v["type"].as_str() {
        Some("auth_state") => Event::Auth { logged_in: flag("logged_in"), active: flag("is_active") },
        Some("playback_state") => {
            let (shuffle, repeat) = options(&v["options"]);
            Event::State(Box::new(Playback {
                status: match v["status"].as_str() {
                    Some("playing") => Status::Playing,
                    Some("paused") => Status::Paused,
                    Some("buffering") => Status::Buffering,
                    _ => Status::Idle,
                },
                track: track(&v["item"]),
                anchor: anchor(&v["position"]),
                volume: volume(&v["volume"]),
                active: flag("is_active"),
                shuffle,
                repeat,
                context: text(&v["context"]["uri"], MAX_TEXT),
            }))
        }
        Some("position_sync") => Event::Position(anchor(&v["position"])),
        Some("volume_changed") => volume(&v["volume"]).map_or(Event::Ignored, Event::Volume),
        Some("device_changed") => Event::Active(flag("is_active")),
        Some("options_changed") => {
            let (shuffle, repeat) = options(&v["options"]);
            Event::Options { shuffle, repeat }
        }
        Some("queue_changed") => Event::Queue(
            v["upcoming"].as_array().into_iter().flatten().take(MAX_QUEUE).filter_map(|e| track(&e["item"])).collect(),
        ),
        Some("error") => Event::Error(text(&v["message"], MAX_TEXT)),
        _ => Event::Ignored,
    }
}

/// El volumen que se ve y el último que Soloist confirmó; solo ese se guarda.
#[derive(Clone, Copy)]
pub struct Volume {
    pub shown: u8,
    pub confirmed: u8,
    touched: Option<Instant>,
}

impl Volume {
    pub fn new(saved: u8) -> Volume {
        Volume { shown: saved, confirmed: saved, touched: None }
    }

    /// Un toque aquí: se ve al instante, sin confirmar todavía.
    pub fn touch(&mut self, volume: u8, now: Instant) {
        (self.shown, self.touched) = (volume, Some(now));
    }

    /// Lo que dice Soloist. Recién tocado aquí, los ecos atrasados no cambian lo que se ve.
    /// `true` si cambió lo que se ve.
    pub fn confirm(&mut self, volume: u8, now: Instant) -> bool {
        self.confirmed = volume;
        let touching = self.touched.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1));
        !touching && std::mem::replace(&mut self.shown, volume) != volume
    }

    /// La orden no llegó: se vuelve a lo confirmado, salvo que ya se haya pedido otro.
    pub fn fail(&mut self, volume: u8) {
        if self.shown == volume {
            (self.shown, self.touched) = (self.confirmed, None);
        }
    }
}

/// Lo que se le pide ver a la Sala.
pub struct View<'a> {
    pub track: Option<&'a Track>,
    pub playing: bool,
    pub position_ms: u64,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub context: &'a str,
}

/// Cómo estaba todo al pedir el DJ, para saber si de verdad arrancó.
pub struct DjWait {
    song: Option<String>,
    context: String,
    playing: bool,
    pub since: Instant,
}

impl DjWait {
    pub fn new(view: &View, since: Instant) -> DjWait {
        let song = view.track.map(|t| t.uri.clone());
        DjWait { song, context: view.context.into(), playing: view.playing, since }
    }

    /// Que suene algo no basta: tiene que ser del DJ, u otra cosa que no sea la lista anterior avanzando.
    pub fn started(&self, view: &View) -> bool {
        let song = view.track.map(|t| t.uri.as_str());
        // Sin nombre es el DJ hablando.
        let new_song = song != self.song.as_deref() || (song.is_none() && !self.playing);
        let new_context = view.context.is_empty() || view.context != self.context;
        view.playing && (view.context == api::DJ || (new_song && new_context))
    }
}

/// Lo que se tocó y Soloist todavía no confirma.
#[derive(Default)]
struct Hold {
    /// Valor pedido y cuándo deja de sostenerse.
    playing: Option<(bool, Instant)>,
    /// Posición pedida, desde cuándo corre y en qué canción.
    seek: Option<(u64, Instant, String)>,
    shuffle: Option<(bool, Instant)>,
    repeat: Option<(Repeat, Instant)>,
}

fn held<T: Copy>(hold: Option<(T, Instant)>, now: Instant) -> Option<T> {
    hold.filter(|(_, since)| now.saturating_duration_since(*since) < HOLD).map(|(value, _)| value)
}

/// El estado manda desde Soloist; los toques se adelantan hasta que él los confirma.
#[derive(Default)]
pub struct Player {
    truth: Playback,
    hold: Hold,
}

impl Player {
    pub fn apply(&mut self, event: Event, now: Instant, epoch_ms: u64) {
        match event {
            Event::State(playback) => self.truth = *playback,
            Event::Position(anchor) => self.truth.anchor = anchor,
            Event::Volume(v) => self.truth.volume = Some(v),
            Event::Active(active) | Event::Auth { active, .. } => self.truth.active = active,
            Event::Options { shuffle, repeat } => (self.truth.shuffle, self.truth.repeat) = (shuffle, repeat),
            Event::Lost => {
                self.truth.anchor.position_ms = self.truth_position(epoch_ms);
                self.truth.status = Status::Paused;
                self.truth.active = false;
                self.truth.anchor.speed = 0.0;
                self.hold = Hold::default();
            }
            // La orden falló: se vuelve a lo que dice Soloist.
            Event::Error(_) | Event::PlayFailed(_) => self.hold = Hold::default(),
            Event::VolumeFailed(_) | Event::Problem(_) | Event::Queue(_) | Event::Ignored => {}
        }
        self.settle(now, epoch_ms);
    }

    /// Suelta lo que Soloist ya confirmó.
    fn settle(&mut self, now: Instant, epoch_ms: u64) {
        let truth = &self.truth;
        let position = self.truth_position(epoch_ms);
        let playing = self.truth_playing();
        self.hold.playing = self.hold.playing.filter(|h| h.0 != playing);
        self.hold.shuffle = self.hold.shuffle.filter(|h| h.0 != truth.shuffle);
        self.hold.repeat = self.hold.repeat.filter(|h| h.0 != truth.repeat);
        let expected = self.expected_position(now);
        self.hold.seek = self.hold.seek.take().filter(|(_, _, uri)| {
            let same = truth.track.as_ref().is_some_and(|t| t.uri == *uri);
            same && expected.is_some_and(|e| position.abs_diff(e) > 2000)
        });
    }

    fn truth_playing(&self) -> bool {
        matches!(self.truth.status, Status::Playing | Status::Buffering)
    }

    fn truth_position(&self, epoch_ms: u64) -> u64 {
        let duration = self.truth.track.as_ref().map_or(0, |t| t.duration_ms);
        if self.truth_playing() {
            self.truth.anchor.at(epoch_ms, duration)
        } else {
            clamp_position(self.truth.anchor.position_ms, duration)
        }
    }

    fn expected_position(&self, now: Instant) -> Option<u64> {
        let (position, since, _) = self.hold.seek.as_ref()?;
        let elapsed = now.saturating_duration_since(*since);
        let playing = held(self.hold.playing, now).unwrap_or_else(|| self.truth_playing());
        let moved = if playing { elapsed.as_millis() as u64 } else { 0 };
        (elapsed < HOLD).then_some(position + moved)
    }

    pub fn view(&self, now: Instant, epoch_ms: u64) -> View<'_> {
        let track = self.truth.track.as_ref();
        let duration = track.map_or(0, |t| t.duration_ms);
        let same = |uri: &str| track.is_some_and(|t| t.uri == uri);
        let seek = self.hold.seek.as_ref().filter(|(_, _, uri)| same(uri));
        View {
            track,
            playing: held(self.hold.playing, now).unwrap_or_else(|| self.truth_playing()),
            position_ms: seek
                .and_then(|_| self.expected_position(now))
                .map_or_else(|| self.truth_position(epoch_ms), |p| clamp_position(p, duration)),
            shuffle: held(self.hold.shuffle, now).unwrap_or(self.truth.shuffle),
            repeat: held(self.hold.repeat, now).unwrap_or(self.truth.repeat),
            context: &self.truth.context,
        }
    }

    /// Una canción por su dirección. Lo tocado antes era de otra: se suelta.
    pub fn play(&mut self, uri: &str) -> Vec<soloist::Command> {
        use soloist::Command as Order;
        (self.hold.playing, self.hold.seek) = (None, None);
        let play = Order::Play(Some(uri.into()));
        if self.truth.active { vec![play] } else { vec![Order::Activate, play] }
    }

    /// Traduce lo que pide la Sala a órdenes y lo adelanta en la vista.
    pub fn request(&mut self, command: ui::Command, now: Instant, epoch_ms: u64) -> Vec<soloist::Command> {
        use soloist::Command as Order;
        let view = self.view(now, epoch_ms);
        let (playing, position, shuffle, repeat) = (view.playing, view.position_ms, view.shuffle, view.repeat);
        let uri = view.track.map(|t| t.uri.clone()).unwrap_or_default();
        match command {
            ui::Command::PlayPause => {
                // Sin canción a la vista no hay nada que adelantar.
                if !uri.is_empty() {
                    self.hold.playing = Some((!playing, now));
                    self.hold.seek = Some((position, now, uri));
                }
                match (playing, self.truth.active) {
                    (true, _) => vec![Order::Pause],
                    (false, true) => vec![Order::Play(None)],
                    (false, false) => vec![Order::Activate, Order::Play(None)],
                }
            }
            ui::Command::Next => {
                self.hold.seek = Some((0, now, uri));
                vec![Order::Next]
            }
            ui::Command::Previous => {
                self.hold.seek = Some((0, now, uri));
                vec![Order::Previous]
            }
            ui::Command::Seek(ms) => {
                self.hold.seek = Some((ms, now, uri));
                vec![Order::Seek(ms)]
            }
            ui::Command::Shuffle => {
                self.hold.shuffle = Some((!shuffle, now));
                vec![Order::Shuffle(!shuffle)]
            }
            ui::Command::Repeat => {
                let next = match repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                self.hold.repeat = Some((next, now));
                vec![Order::Repeat(next)]
            }
            ui::Command::Volume(v) => vec![Order::Volume(v)],
            // Soloist avanza solo.
            ui::Command::Ended => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AD_WITHOUT_DECORATIONS: &str =
        r#"{"type":"playback_state","status":"playing","item":{"uri":"spotify:ad:x","entity_type":"ad"}}"#;
    const STATE: &str = include_str!("../tests/fixtures/playback_state.json");

    fn full_state() -> String {
        let mut state: Value = serde_json::from_str(STATE).unwrap();
        state["item"] = serde_json::from_str(include_str!("../tests/fixtures/entity.json")).unwrap();
        state.to_string()
    }

    #[test]
    fn anchor() {
        let a = Anchor { position_ms: 45_000, timestamp_ms: 1_000, speed: 1.0 };
        assert_eq!(a.at(3_000, 210_000), 47_000);
        assert_eq!(a.at(9_999_999, 210_000), 210_000); // al despertar el equipo
        assert_eq!(a.at(0, 210_000), 45_000); // reloj hacia atrás
    }

    #[test]
    fn official_examples() {
        let Event::State(p) = parse(STATE) else { panic!() };
        assert_eq!(p.status, Status::Playing);
        assert_eq!(p.track.as_ref().unwrap().title, "My Song");
        assert_eq!(p.volume, Some(65));
        assert_eq!((p.active, p.shuffle, p.repeat == Repeat::Off), (true, false, true));
        assert_eq!(p.anchor, Anchor { position_ms: 45_000, timestamp_ms: 1_747_654_321_000, speed: 1.0 });

        let Event::State(p) = parse(&full_state()) else { panic!() };
        let t = p.track.unwrap();
        assert_eq!((t.artist.as_str(), t.album.as_str(), t.duration_ms), ("Artist Name", "Album Name", 210_000));
        assert_eq!(t.cover_url.as_deref(), Some("https://i.scdn.co/image/ab67616d00001e02..."));

        let auth = include_str!("../tests/fixtures/auth_state.json");
        assert!(matches!(parse(auth), Event::Auth { logged_in: true, active: true }));
        assert!(matches!(parse(include_str!("../tests/fixtures/position_sync.json")), Event::Position(a) if a.position_ms == 45_000));
        let Event::Queue(q) = parse(include_str!("../tests/fixtures/queue_changed.json")) else { panic!() };
        assert_eq!(q.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Next Song"]);
        assert!(matches!(parse(r#"{"type":"volume_changed","volume":42}"#), Event::Volume(42)));
        assert!(matches!(parse(r#"{"type":"error","message":"command requires authentication"}"#), Event::Error(_)));
    }

    #[test]
    fn largest_cover_wins() {
        let cover = |size| json!({"url": format!("https://i.scdn.co/{size}"), "size": size});
        let entity = json!({"decorations": {"identity": {"name": "x"},
            "visual_identity": {"cover": [cover("small"), cover("xlarge"), cover("large"), cover("default")]}}});
        assert_eq!(track(&entity).unwrap().cover_url.as_deref(), Some("https://i.scdn.co/xlarge"));
    }

    #[test]
    fn untrusted_input() {
        assert!(matches!(parse(AD_WITHOUT_DECORATIONS), Event::State(p) if p.track.is_none()));
        assert!(matches!(parse("{roto"), Event::Ignored));
        assert!(matches!(parse(r#"{"type":"algo_nuevo"}"#), Event::Ignored));
        assert!(matches!(parse("[1]"), Event::Ignored));
        assert!(matches!(parse(&format!(r#"{{"type":"error","x":"{}"}}"#, "a".repeat(MAX_MESSAGE))), Event::Ignored));
        assert!(matches!(parse(r#"{"type":"volume_changed","volume":900}"#), Event::Volume(100)));
        assert!(matches!(parse(r#"{"type":"volume_changed","volume":-3}"#), Event::Volume(0)));
        assert!(matches!(parse(r#"{"type":"volume_changed","volume":"mucho"}"#), Event::Ignored));
        let long = json!({"type": "playback_state", "item": {"decorations": {
            "identity": {"name": format!("\0{}", "a".repeat(100_000))},
            "playback": {"duration_ms": 1e30}}}, "position": {"position_ms": -5, "speed": 1e9}});
        let Event::State(p) = parse(&long.to_string()) else { panic!() };
        let t = p.track.unwrap();
        assert_eq!((t.title.len(), t.duration_ms), (MAX_TEXT, MAX_DURATION));
        assert!(!t.title.contains('\0'));
        assert_eq!((p.anchor.position_ms, p.anchor.speed), (0, 10.0));
    }

    #[test]
    fn a_stale_volume_failure_does_not_undo_a_newer_touch() {
        let (mut v, now) = (Volume::new(60), Instant::now());
        v.touch(65, now);
        v.touch(70, now);
        v.fail(65);
        assert_eq!(v.shown, 70);
        v.fail(70);
        assert_eq!(v.shown, 60);
    }

    #[test]
    fn a_volume_that_never_arrived_goes_back() {
        let t0 = Instant::now();
        let mut v = Volume::new(60);
        v.touch(65, t0);
        assert_eq!((v.shown, v.confirmed), (65, 60));
        v.fail(v.shown);
        assert_eq!((v.shown, v.confirmed), (60, 60));
        v.touch(65, t0);
        v.touch(70, t0);
        // La confirmación del anterior no hace retroceder lo que se ve.
        assert!(!v.confirm(65, t0));
        assert_eq!((v.shown, v.confirmed), (70, 65));
        // Falla el último: queda el que sí llegó.
        v.fail(v.shown);
        assert_eq!((v.shown, v.confirmed), (65, 65));
        assert!(v.confirm(30, t0));
        assert_eq!((v.shown, v.confirmed), (30, 30));
    }

    #[test]
    fn unknown_duration_does_not_pin_the_position() {
        let a = Anchor { position_ms: 45_000, timestamp_ms: 1_000, speed: 1.0 };
        assert_eq!(a.at(3_000, 0), 47_000);
        assert_eq!(Anchor { timestamp_ms: 0, ..a }.at(u64::MAX, 0), MAX_DURATION);
        let (mut player, t0, e) = (Player::default(), Instant::now(), 1_747_654_321_000);
        player.apply(parse(&STATE.replace("210000", "0")), t0, e);
        assert_eq!(player.view(t0, e + 2_000).position_ms, 47_000);
        player.request(ui::Command::PlayPause, t0, e);
        assert_eq!(player.view(t0, e).position_ms, 45_000);
    }

    #[test]
    fn a_lost_channel_freezes_the_song_where_it_was() {
        let (mut player, t0, e) = (Player::default(), Instant::now(), 1_747_654_321_000);
        player.apply(parse(STATE), t0, e);
        player.apply(Event::Lost, t0, e + 10_000);
        let view = player.view(t0, e + 60_000);
        assert_eq!((view.track.is_some(), view.playing, view.position_ms), (true, false, 55_000));
    }

    fn position(ms: u64, epoch: u64) -> Event {
        Event::Position(Anchor { position_ms: ms, timestamp_ms: epoch, speed: 1.0 })
    }

    #[test]
    fn taps_answer_at_once_and_never_flicker_back() {
        use soloist::Command as Order;
        let (mut player, t0, e) = (Player::default(), Instant::now(), 1_747_654_321_000);
        player.apply(parse(STATE), t0, e);
        assert_eq!(player.view(t0, e).position_ms, 45_000);

        assert_eq!(player.request(ui::Command::PlayPause, t0, e), [Order::Pause]);
        assert!(!player.view(t0, e).playing);
        // Llega algo anterior a la orden: no se parpadea hacia atrás.
        player.apply(parse(STATE), t0, e);
        assert!(!player.view(t0, e).playing);
        // Sin confirmación, al rato vuelve a mandar Soloist.
        assert!(player.view(t0 + HOLD, e).playing);

        assert_eq!(player.request(ui::Command::Seek(100_000), t0, e), [Order::Seek(100_000)]);
        player.apply(position(46_000, e), t0, e);
        assert_eq!(player.view(t0, e).position_ms, 100_000);
        player.apply(position(100_100, e), t0, e);
        assert_eq!(player.view(t0, e).position_ms, 100_100);
        // Confirmado: un salto desde el teléfono se ve al instante.
        player.apply(position(5_000, e), t0, e);
        assert_eq!(player.view(t0, e).position_ms, 5_000);

        assert_eq!(player.request(ui::Command::Next, t0, e), [Order::Next]);
        assert_eq!(player.view(t0, e).position_ms, 0);
        player.apply(parse(&STATE.replace("2JRo0", "otra0")), t0, e);
        assert_eq!(player.view(t0, e).position_ms, 45_000);

        assert_eq!(player.request(ui::Command::Shuffle, t0, e), [Order::Shuffle(true)]);
        assert_eq!(player.request(ui::Command::Shuffle, t0, e), [Order::Shuffle(false)]);
        assert_eq!(player.request(ui::Command::Repeat, t0, e), [Order::Repeat(Repeat::All)]);
        assert!(player.request(ui::Command::Ended, t0, e).is_empty());
    }

    #[test]
    fn a_song_by_uri_activates_only_an_idle_device() {
        let now = Instant::now();
        let mut player = Player::default();
        let play = soloist::Command::Play(Some("spotify:track:a".into()));
        assert_eq!(player.play("spotify:track:a"), [soloist::Command::Activate, play.clone()]);
        player.apply(Event::Active(true), now, 0);
        assert_eq!(player.play("spotify:track:a"), [play]);
    }

    #[test]
    fn the_dj_talking_leaves_no_stale_song() {
        let (mut player, t0) = (Player::default(), Instant::now());
        player.apply(parse(STATE), t0, 0);
        player.apply(parse(r#"{"type":"playback_state","status":"playing","item":{"uri":"spotify:media:x"}}"#), t0, 0);
        let view = player.view(t0, 0);
        assert!(view.playing && view.track.is_none() && view.context.is_empty());
    }

    #[test]
    fn the_dj_counts_as_started_only_when_what_plays_changes() {
        let t0 = Instant::now();
        let started = |before: &str, after: &str| {
            let mut player = Player::default();
            player.apply(parse(before), t0, 0);
            let wait = DjWait::new(&player.view(t0, 0), t0);
            player.apply(parse(after), t0, 0);
            wait.started(&player.view(t0, 0))
        };
        let next_song = STATE.replace("2JRo0", "otra0");
        let dj = STATE.replace("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M", api::DJ);
        let talk = r#"{"type":"playback_state","status":"playing","item":{}}"#;
        // Lo de antes sigue sonando, o su lista avanzó sola.
        assert!(!started(STATE, STATE));
        assert!(!started(STATE, &next_song));
        assert!(!started("{}", "{}"));
        assert!(started(STATE, &dj));
        assert!(started(&dj, &dj));
        assert!(started(STATE, talk));
        assert!(started(r#"{"type":"playback_state","status":"idle"}"#, talk));
        assert!(started(&STATE.replace("playing", "paused"), &next_song.replace("37i9d", "otro0")));
        assert!(!started(&STATE.replace("playing", "paused"), STATE));
    }

    #[test]
    fn play_activates_only_an_idle_device() {
        use soloist::Command as Order;
        let (mut player, t0) = (Player::default(), Instant::now());
        assert_eq!(player.request(ui::Command::PlayPause, t0, 0), [Order::Activate, Order::Play(None)]);
        assert!(!player.view(t0, 0).playing);
        let mut player = Player::default();
        player.apply(Event::Active(true), t0, 0);
        assert_eq!(player.request(ui::Command::PlayPause, t0, 0), [Order::Play(None)]);
        assert_eq!(player.request(ui::Command::Previous, t0, 0), [Order::Previous]);
    }
}
