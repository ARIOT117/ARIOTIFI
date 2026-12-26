// Web API de Spotify: biblioteca, búsqueda y reproducción. Lo que llega de la red no es de fiar.

use crate::auth::{self, Auth, AuthError};
use crate::ui::Track;
use gtk::glib;
use serde_json::{Value, json};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

const BASE: &str = "https://api.spotify.com/v1";
const MAX_BYTES: u64 = 4 << 20;
// shortcut: 40 páginas (2000 elementos) por lista; subir si alguna biblioteca las pasa.
const MAX_PAGES: usize = 40;
/// Posiciones de Spotify que abarca cada llamada a `tracks`.
pub const PAGE: u32 = 50;
/// Canciones guardadas que se mandan por orden de reproducir.
pub const QUEUE: usize = 100;

// Uno para todas: la conexión se reutiliza. Una ociosa ya cerrada se descarta sola antes de usarla.
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("Spoty")
        .http_status_as_error(false)
        // El token no sigue redirecciones.
        .max_redirects(0)
        .build()
        .into()
});
/// El id del reproductor "Spoty", para no preguntarlo en cada orden.
static DEVICE: Mutex<Option<String>> = Mutex::new(None);

/// Las guardadas no son un contexto que la API reproduzca: se mandan las canciones.
#[derive(Default)]
pub struct Loaded {
    /// Las que el disco ya tiene, desde la tocada.
    pub uris: Vec<String>,
    /// Posición de Spotify desde la que se piden las que falten, si quedan.
    pub next: Option<u32>,
}

/// Playlist especial del DJ. Id conocido de memoria, sin verificar; la Web API no la entrega a apps personales.
pub const DJ: &str = "spotify:playlist:37i9dQZF1EYkqdzj48dyYq";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Liked,
    Album,
    Playlist,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub uri: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub cover_url: Option<String>,
    pub kind: Kind,
}

#[derive(Debug, PartialEq)]
pub enum ApiError {
    NeedsLogin,
    Offline,
    Wait(u64),
    NotAllowed,
    Other(String),
}

struct Api<'a> {
    base: &'a str,
    auth: &'a Auth,
    client_id: String,
    device: &'a Mutex<Option<String>>,
}

fn api() -> Result<Api<'static>, ApiError> {
    Ok(Api { base: BASE, auth: auth::shared(), client_id: auth::client_id()?, device: &DEVICE })
}

/// Playlists y álbumes guardados, con "Canciones que te gustan" al frente. Bloquean todas: van en hilos de red.
pub fn library() -> Result<Vec<Record>, ApiError> {
    api()?.library()
}

/// Las canciones de las posiciones `offset..offset + PAGE` (las que no se pueden tocar se omiten) y si hay más.
pub fn tracks(record: &Record, offset: u32) -> Result<(Vec<Track>, bool), ApiError> {
    api()?.tracks(record, offset)
}

pub fn search(q: &str) -> Result<Vec<Track>, ApiError> {
    api()?.search(q)
}

/// Reproduce `record` en el dispositivo "Spoty", desde `track_uri` si se da.
pub fn play_in(record: &Record, track_uri: Option<&str>, loaded: Loaded) -> Result<(), ApiError> {
    api()?.play_in(record, track_uri, loaded)
}

/// Soloist arranca de nuevo: su id puede ser otro.
pub fn forget_device() {
    *DEVICE.lock().unwrap() = None;
}

pub fn last_played() -> Result<Option<Track>, ApiError> {
    api()?.last_played()
}

impl From<AuthError> for ApiError {
    fn from(error: AuthError) -> ApiError {
        match error {
            AuthError::NeedsLogin => ApiError::NeedsLogin,
            AuthError::Offline => ApiError::Offline,
            AuthError::Keyring => ApiError::Other("no pude usar el llavero".into()),
            _ => ApiError::Other("Spotify rechazó la sesión".into()),
        }
    }
}

fn escape(text: &str) -> glib::GString {
    glib::Uri::escape_string(text, None, false)
}

fn status(code: u16) -> ApiError {
    ApiError::Other(format!("Spotify respondió {code}"))
}

fn unexpected() -> ApiError {
    ApiError::Other("respuesta inesperada de Spotify".into())
}

fn items(value: &Value) -> &[Value] {
    value.get("items").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text(value: &Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from)
}

fn artists(value: &Value) -> String {
    let list = value.get("artists").and_then(Value::as_array);
    list.into_iter().flatten().filter_map(|a| text(a, "name")).collect::<Vec<_>>().join(", ")
}

/// La primera imagen es la más grande.
fn image(value: &Value) -> Option<String> {
    text(value.get("images")?.get(0)?, "url")
}

/// La más chica que mida `side` px o más; los mosaicos no dicen cuánto miden y sale la primera.
fn cover(value: &Value, side: u64) -> Option<String> {
    let images = value.get("images")?.as_array()?;
    let width = |i: &&Value| i.get("width").and_then(Value::as_u64);
    let fitting = images.iter().filter(|i| width(i).is_some_and(|w| w >= side)).min_by_key(width);
    fitting.and_then(|i| text(i, "url")).or_else(|| image(value))
}

/// `None` para huecos, locales, episodios y lo que venga incompleto.
/// `album` suple al que no traen las canciones pedidas dentro de un álbum.
fn track(value: &Value, album: Option<&Record>) -> Option<Track> {
    if value.get("is_local").and_then(Value::as_bool) == Some(true)
        || value.get("type").and_then(Value::as_str).is_some_and(|t| t != "track")
    {
        return None;
    }
    let own = value.get("album").unwrap_or(&Value::Null);
    Some(Track {
        uri: text(value, "uri").filter(|u| u.starts_with("spotify:track:"))?,
        title: text(value, "name")?,
        artist: artists(value),
        album: album.map(|r| r.title.clone()).or_else(|| text(own, "name")).unwrap_or_default(),
        cover_url: album.and_then(|r| r.cover_url.clone()).or_else(|| image(own)),
        thumb_url: album.and_then(|r| r.cover_url.clone()).or_else(|| cover(own, 40)),
        duration_ms: value.get("duration_ms").and_then(Value::as_u64)?,
    })
}

/// La canción de un elemento de playlist (`item`) o de guardadas y recientes (`track`).
fn entry(value: &Value) -> Option<Track> {
    if value.get("is_local").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    track(value.get("item").or_else(|| value.get("track"))?, None)
}

fn record(value: &Value, kind: Kind) -> Option<Record> {
    let subtitle = match kind {
        Kind::Playlist => value.get("owner").and_then(|o| text(o, "display_name")).unwrap_or_default(),
        _ => artists(value),
    };
    Some(Record {
        uri: text(value, "uri")?,
        id: text(value, "id")?,
        title: text(value, "name")?,
        subtitle,
        cover_url: cover(value, 300),
        kind,
    })
}

impl Api<'_> {
    /// Una petición con sesión. Un 401 renueva y reintenta una sola vez; lo demás no se repite.
    fn call(&self, url: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        let mut token = self.auth.token(&self.client_id, None)?;
        for retried in [false, true] {
            let bearer = format!("Bearer {token}");
            let sent = match body {
                Some(body) => AGENT
                    .put(url)
                    .header("authorization", &bearer)
                    .header("content-type", "application/json")
                    .send(body.to_string()),
                None => AGENT.get(url).header("authorization", &bearer).call(),
            };
            let mut response = sent.map_err(|_| ApiError::Offline)?;
            match response.status().as_u16() {
                200..=299 => {
                    let text = response.body_mut().with_config().limit(MAX_BYTES).read_to_string().map_err(|_| unexpected())?;
                    // Las órdenes de reproducción contestan sin cuerpo (o con algo que no importa).
                    return match body {
                        Some(_) => Ok(Value::Null),
                        None => serde_json::from_str(&text).map_err(|_| unexpected()),
                    };
                }
                401 if !retried => token = self.auth.token(&self.client_id, Some(&token))?,
                401 => break,
                403 => return Err(ApiError::NotAllowed),
                429 => {
                    let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok());
                    return Err(ApiError::Wait(wait.unwrap_or(60)));
                }
                code => return Err(status(code)),
            }
        }
        Err(ApiError::NeedsLogin)
    }

    fn get(&self, path: &str) -> Result<Value, ApiError> {
        self.call(&format!("{}{path}", self.base), None)
    }

    /// Recorre las páginas desde `path` hasta que `each` devuelva `false` o no haya más.
    fn pages(&self, path: &str, mut each: impl FnMut(&Value) -> bool) -> Result<(), ApiError> {
        let mut url = format!("{}{path}", self.base);
        for _ in 0..MAX_PAGES {
            let page = self.call(&url, None)?;
            if !items(&page).iter().all(&mut each) {
                break;
            }
            let Some(next) = text(&page, "next") else { break };
            // El token solo viaja a la API.
            if !next.strip_prefix(self.base).is_some_and(|rest| rest.starts_with('/')) {
                return Err(unexpected());
            }
            url = next;
        }
        Ok(())
    }

    fn library(&self) -> Result<Vec<Record>, ApiError> {
        let mut records = vec![Record {
            uri: "spotify:collection:tracks".into(),
            id: String::new(),
            title: "Canciones que te gustan".into(),
            subtitle: String::new(),
            cover_url: None,
            kind: Kind::Liked,
        }];
        records.push(Record {
            uri: DJ.into(),
            id: String::new(),
            title: "DJ".into(),
            subtitle: "Toca para que elija".into(),
            cover_url: None,
            kind: Kind::Playlist,
        });
        self.pages("/me/playlists?limit=50", |item| {
            records.extend(record(item, Kind::Playlist));
            true
        })?;
        self.pages("/me/albums?limit=50", |item| {
            records.extend(item.get("album").and_then(|a| record(a, Kind::Album)));
            true
        })?;
        Ok(records)
    }

    fn tracks(&self, of: &Record, offset: u32) -> Result<(Vec<Track>, bool), ApiError> {
        let path = match of.kind {
            Kind::Liked => "/me/tracks".into(),
            _ if of.id.is_empty() || !of.id.bytes().all(|b| b.is_ascii_alphanumeric()) => {
                return Err(ApiError::Other("identificador no válido".into()));
            }
            Kind::Album => format!("/albums/{}/tracks", of.id),
            Kind::Playlist => format!("/playlists/{}/items", of.id),
        };
        let page = self.get(&format!("{path}?limit={PAGE}&offset={offset}"))?;
        let found = items(&page).iter().filter_map(|item| match of.kind {
            Kind::Album => track(item, Some(of)),
            _ => entry(item),
        });
        Ok((found.collect(), text(&page, "next").is_some()))
    }

    fn search(&self, q: &str) -> Result<Vec<Track>, ApiError> {
        // Spotify admite hasta 250 caracteres.
        let q: String = q.trim().chars().take(250).collect();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let found = self.get(&format!("/search?type=track&limit=10&q={}", escape(&q)))?;
        Ok(found.get("tracks").map_or(&[][..], items).iter().filter_map(|t| track(t, None)).collect())
    }

    fn last_played(&self) -> Result<Option<Track>, ApiError> {
        let recent = self.get("/me/player/recently-played?limit=1")?;
        Ok(items(&recent).iter().find_map(entry))
    }

    fn device(&self) -> Result<String, ApiError> {
        let all = self.get("/me/player/devices")?;
        all.get("devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|d| d.get("name").and_then(Value::as_str) == Some("Spoty"))
            .find_map(|d| text(d, "id"))
            .inspect(|id| *self.device.lock().unwrap() = Some(id.clone()))
            .ok_or_else(|| ApiError::Other("Spotify todavía no ve el reproductor «Spoty»".into()))
    }

    /// Las ya cargadas y, si no llegan a `QUEUE`, las páginas que falten.
    fn liked(&self, of: &Record, loaded: Loaded) -> Result<Vec<String>, ApiError> {
        let Loaded { mut uris, mut next } = loaded;
        // Tres páginas a lo sumo, aunque vengan con huecos.
        for _ in 0..3 {
            let Some(offset) = next.filter(|_| uris.len() < QUEUE) else { break };
            match self.tracks(of, offset) {
                Ok((found, more)) => {
                    uris.extend(found.into_iter().map(|t| t.uri));
                    next = more.then_some(offset + PAGE);
                }
                // Con lo que haya se puede empezar.
                Err(_) if !uris.is_empty() => break,
                Err(error) => return Err(error),
            }
        }
        uris.truncate(QUEUE);
        if uris.is_empty() {
            return Err(ApiError::Other("no hay canciones que reproducir".into()));
        }
        Ok(uris)
    }

    fn play_in(&self, of: &Record, track_uri: Option<&str>, loaded: Loaded) -> Result<(), ApiError> {
        let known = self.device.lock().unwrap().clone();
        let mut fresh = known.is_none();
        let mut device = match known {
            Some(id) => id,
            None => self.device()?,
        };
        let body = match of.kind {
            Kind::Liked => json!({ "uris": self.liked(of, loaded)? }),
            _ => {
                let mut body = json!({ "context_uri": of.uri });
                if let Some(uri) = track_uri {
                    body["offset"] = json!({ "uri": uri });
                }
                body
            }
        };
        loop {
            let url = format!("{}/me/player/play?device_id={}", self.base, escape(&device));
            match self.call(&url, Some(&body)) {
                // El recordado ya no existe: se pregunta una vez más.
                Err(error) if !fresh && error == status(404) => {
                    *self.device.lock().unwrap() = None;
                    (device, fresh) = (self.device()?, true);
                }
                done => return done.map(drop),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::{Log, fake, signed_in, token_reply};
    use serde_json::json;

    fn ok(body: Value) -> (String, String) {
        ("200 OK".into(), body.to_string())
    }

    fn song(name: &str) -> Value {
        json!({
            "type": "track", "uri": format!("spotify:track:{name}"), "name": name, "duration_ms": 1000,
            "artists": [{ "name": "Ana" }, { "name": "Luz" }],
            "album": { "name": "Disco", "images": [{ "url": "https://i.scdn.co/image/x" }] },
        })
    }

    /// Ejecuta `test` contra un servidor que hace de cuentas y de Web API.
    fn with<T>(
        answer: impl Fn(&str, &str) -> (String, String) + Send + 'static,
        test: impl FnOnce(&Api) -> T,
    ) -> (T, Vec<String>) {
        let (url, seen): (String, Log) = fake(move |request, base| {
            if request.starts_with("POST /token") {
                token_reply("acceso", None, 3600)
            } else {
                answer(request, base)
            }
        });
        let (auth, _) = signed_in(format!("{url}/token"));
        let out = test(&Api { base: &url, auth: &auth, client_id: "id".into(), device: &Mutex::default() });
        let seen = seen.lock().unwrap().iter().filter(|r| !r.starts_with("POST /token")).cloned().collect();
        (out, seen)
    }

    fn record(kind: Kind, id: &str) -> Record {
        Record {
            uri: format!("spotify:x:{id}"),
            id: id.into(),
            title: "Caja".into(),
            subtitle: String::new(),
            cover_url: Some("https://i.scdn.co/image/c".into()),
            kind,
        }
    }

    #[test]
    fn a_playlist_with_holes_keeps_the_other_songs() {
        let (tracks, seen) = with(
            |_, _| {
                let mut episode = song("e");
                episode["type"] = "episode".into();
                ok(json!({ "items": [
                    { "item": song("uno") }, { "item": null }, null, {},
                    { "is_local": true, "item": song("local") }, { "item": episode },
                    { "item": { "name": "sin uri" } }, { "item": song("dos") },
                ] }))
            },
            |api| api.tracks(&record(Kind::Playlist, "abc123"), 50).unwrap().0,
        );
        assert_eq!(tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["uno", "dos"]);
        let first = &tracks[0];
        assert_eq!((first.artist.as_str(), first.album.as_str(), first.duration_ms), ("Ana, Luz", "Disco", 1000));
        assert_eq!(first.cover_url.as_deref(), Some("https://i.scdn.co/image/x"));
        assert!(seen[0].starts_with("GET /playlists/abc123/items?limit=50&offset=50 "), "{}", seen[0]);
        assert!(seen[0].to_lowercase().contains("authorization: bearer acceso\r\n"));
    }

    #[test]
    fn album_songs_borrow_the_album_and_liked_songs_use_track() {
        let (tracks, _) = with(
            |request, _| {
                let mut bare = song("a");
                bare.as_object_mut().unwrap().remove("album");
                if request.starts_with("GET /albums/") {
                    ok(json!({ "items": [bare] }))
                } else {
                    ok(json!({ "items": [{ "track": song("b") }] }))
                }
            },
            |api| [api.tracks(&record(Kind::Album, "1"), 0).unwrap().0, api.tracks(&record(Kind::Liked, ""), 0).unwrap().0],
        );
        assert_eq!(tracks[0][0].album, "Caja");
        assert_eq!(tracks[0][0].cover_url.as_deref(), Some("https://i.scdn.co/image/c"));
        assert_eq!(tracks[1][0].title, "b");
    }

    #[test]
    fn a_page_of_holes_still_says_there_is_more() {
        for (next, more) in [(json!("https://api.spotify.com/v1/x"), true), (Value::Null, false)] {
            let (page, _) = with(
                move |_, _| ok(json!({ "items": [{ "item": null }], "next": next.clone() })),
                |api| api.tracks(&record(Kind::Playlist, "p"), 0).unwrap(),
            );
            assert!(page.0.is_empty());
            assert_eq!(page.1, more);
        }
    }

    #[test]
    fn shelf_covers_are_the_smallest_of_300_or_more() {
        let images = json!({ "images": [
            { "url": "grande", "width": 640 }, { "url": "media", "width": 300 }, { "url": "chica", "width": 64 },
        ] });
        assert_eq!(cover(&images, 300).as_deref(), Some("media"));
        assert_eq!(cover(&images, 40).as_deref(), Some("chica"));
        let own = json!({ "type": "track", "uri": "spotify:track:t", "name": "t", "duration_ms": 1, "album": images });
        let song = track(&own, None).unwrap();
        assert_eq!((song.cover_url.as_deref(), song.thumb_url.as_deref()), (Some("grande"), Some("chica")));
        assert_eq!(cover(&json!({ "images": [{ "url": "unica", "width": null }] }), 40).as_deref(), Some("unica"));
        assert_eq!(cover(&json!({ "images": null }), 40), None);
    }

    #[test]
    fn bad_ids_never_reach_the_url() {
        let (_, seen) = with(
            |_, _| ok(json!({})),
            |api| {
                for id in ["", "../me", "a?b", "a/b", "á"] {
                    assert!(matches!(api.tracks(&record(Kind::Album, id), 0), Err(ApiError::Other(_))), "{id}");
                }
            },
        );
        assert!(seen.is_empty());
    }

    #[test]
    fn library_walks_every_page() {
        let (records, seen) = with(
            |request, base| {
                if request.starts_with("GET /me/playlists?limit=50 ") {
                    ok(json!({
                        "items": [null, { "uri": "spotify:playlist:p1", "id": "p1", "name": "Uno",
                                          "owner": { "display_name": "Ana" }, "images": null }],
                        "next": format!("{base}/me/playlists?offset=50"),
                    }))
                } else if request.starts_with("GET /me/playlists?offset=50 ") {
                    ok(json!({ "items": [{ "uri": "spotify:playlist:p2", "id": "p2", "name": "Dos" }], "next": null }))
                } else {
                    ok(json!({ "items": [{ "album": { "uri": "spotify:album:a1", "id": "a1", "name": "Disco",
                        "artists": [{ "name": "Luz" }], "images": [{ "url": "https://i.scdn.co/image/a" }] } },
                        { "album": null }] }))
                }
            },
            |api| api.library().unwrap(),
        );
        let got: Vec<_> = records.iter().map(|r| (r.kind, r.title.as_str(), r.subtitle.as_str())).collect();
        assert_eq!(
            got,
            [
                (Kind::Liked, "Canciones que te gustan", ""),
                (Kind::Playlist, "DJ", "Toca para que elija"),
                (Kind::Playlist, "Uno", "Ana"),
                (Kind::Playlist, "Dos", ""),
                (Kind::Album, "Disco", "Luz"),
            ]
        );
        assert_eq!(records[4].cover_url.as_deref(), Some("https://i.scdn.co/image/a"));
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn next_to_another_host_is_refused() {
        let (other, elsewhere) = fake(|_, _| ok(json!({ "items": [] })));
        for next in [format!("{other}/me/playlists"), "https://api.spotify.com.evil.com/v1/me".into()] {
            let (result, seen) = with(move |_, _| ok(json!({ "items": [], "next": next.clone() })), |api| api.library());
            assert!(matches!(result, Err(ApiError::Other(_))));
            assert_eq!(seen.len(), 1);
        }
        assert!(elsewhere.lock().unwrap().is_empty());
    }

    #[test]
    fn endless_pages_are_cut() {
        let (result, seen) = with(
            |_, base| ok(json!({ "items": [], "next": format!("{base}/me/playlists?again") })),
            |api| api.library(),
        );
        assert!(result.is_ok());
        assert_eq!(seen.len(), 2 * MAX_PAGES);
    }

    #[test]
    fn failures_are_reported_without_repeating() {
        for (head, expected) in [
            ("429 No\r\nRetry-After: 7", ApiError::Wait(7)),
            ("429 No", ApiError::Wait(60)),
            ("403 No", ApiError::NotAllowed),
            ("500 No", ApiError::Other("Spotify respondió 500".into())),
        ] {
            let (result, seen) = with(move |_, _| (head.into(), "{}".into()), |api| api.search("x").map(|_| ()));
            assert_eq!(result, Err(expected));
            assert_eq!(seen.len(), 1);
        }
        let (result, _) = with(|_, _| ("200 OK".into(), " ".repeat(MAX_BYTES as usize + 1)), |api| api.search("x").map(|_| ()));
        assert!(matches!(result, Err(ApiError::Other(_))));
    }

    #[test]
    fn a_401_renews_once_and_does_not_loop() {
        let (url, seen) = fake(|request, _| {
            if request.starts_with("POST") {
                token_reply("acceso", None, 3600)
            } else {
                ("401 No".into(), "{}".into())
            }
        });
        let (auth, _) = signed_in(format!("{url}/token"));
        let api = Api { base: &url, auth: &auth, client_id: "id".into(), device: &Mutex::default() };
        assert!(matches!(api.last_played(), Err(ApiError::NeedsLogin)));
        let methods: Vec<_> = seen.lock().unwrap().iter().map(|r| r.split(' ').next().unwrap().to_string()).collect();
        assert_eq!(methods, ["POST", "GET", "POST", "GET"]);
    }

    #[test]
    fn search_encodes_the_text_and_last_played_is_optional() {
        let (found, seen) = with(
            |_, _| ok(json!({ "tracks": { "items": [song("z"), null] } })),
            |api| {
                assert!(api.search("  ").unwrap().is_empty());
                api.search("a b&type=album#ñ").unwrap()
            },
        );
        assert_eq!(found.len(), 1);
        assert_eq!(seen.len(), 1);
        assert!(seen[0].starts_with("GET /search?type=track&limit=10&q=a%20b%26type%3Dalbum%23%C3%B1 "), "{}", seen[0]);

        let (last, seen) = with(
            |_, _| ok(json!({ "items": [{ "track": song("u") }] })),
            |api| api.last_played().unwrap().unwrap(),
        );
        assert_eq!(last.title, "u");
        assert!(seen[0].starts_with("GET /me/player/recently-played?limit=1 "));
        let (none, _) = with(|_, _| ok(json!({ "items": [] })), |api| api.last_played().unwrap().is_none());
        assert!(none);
    }

    fn devices() -> (String, String) {
        ok(json!({ "devices": [{ "id": "otro", "name": "Tele" }, { "id": "d 1", "name": "Spoty" }] }))
    }

    fn sent(request: &str) -> Value {
        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[test]
    fn plays_a_context_on_the_spoty_device() {
        let (_, seen) = with(
            |request, _| if request.starts_with("PUT") { ("204 No Content".into(), String::new()) } else { devices() },
            |api| {
                api.play_in(&record(Kind::Album, "a"), Some("spotify:track:t"), Loaded::default()).unwrap();
                api.play_in(&record(Kind::Playlist, "p"), None, Loaded::default()).unwrap();
            },
        );
        assert!(seen[1].starts_with("PUT /me/player/play?device_id=d%201 "), "{}", seen[1]);
        assert_eq!(sent(&seen[1]), json!({ "context_uri": "spotify:x:a", "offset": { "uri": "spotify:track:t" } }));
        assert_eq!(seen.len(), 3);
        assert_eq!(sent(&seen[2]), json!({ "context_uri": "spotify:x:p" }));

        let (result, seen) = with(|_, _| ok(json!({ "devices": [] })), |api| api.play_in(&record(Kind::Album, "a"), None, Loaded::default()));
        assert!(matches!(result, Err(ApiError::Other(_))));
        assert_eq!(seen.len(), 1);
    }

    /// Guardadas de 230 canciones; la página de `broken` falla.
    fn liked_server(broken: &'static str) -> impl Fn(&str, &str) -> (String, String) {
        move |request, _| {
            if request.starts_with("PUT") {
                return ("204 No Content".into(), String::new());
            }
            if request.starts_with("GET /me/player/devices") {
                return devices();
            }
            let offset: u32 = request.split_once("offset=").unwrap().1.split(' ').next().unwrap().parse().unwrap();
            if !broken.is_empty() && request.contains(broken) {
                return ("500 No".into(), "{}".into());
            }
            let items: Vec<_> = (offset..230.min(offset + PAGE)).map(|n| json!({ "track": song(&format!("s{n}")) })).collect();
            ok(json!({ "items": items, "next": (offset + PAGE < 230).then_some("x") }))
        }
    }

    fn loaded(from: u32, to: u32, next: Option<u32>) -> Loaded {
        Loaded { uris: (from..to).map(|n| format!("spotify:track:s{n}")).collect(), next }
    }

    fn uris(from: u32, to: u32) -> Value {
        json!({ "uris": loaded(from, to, None).uris })
    }

    #[test]
    fn a_far_liked_song_already_loaded_costs_one_request() {
        let ((), seen) = with(liked_server(""), |api| {
            *api.device.lock().unwrap() = Some("d".into());
            api.play_in(&record(Kind::Liked, ""), Some("spotify:track:s104"), loaded(104, 230, Some(230))).unwrap();
        });
        assert_eq!(seen.len(), 1);
        assert_eq!(sent(&seen[0]), uris(104, 204));
    }

    #[test]
    fn only_the_missing_liked_pages_are_asked_for() {
        let ((), seen) = with(liked_server(""), |api| {
            *api.device.lock().unwrap() = Some("d".into());
            api.play_in(&record(Kind::Liked, ""), None, loaded(104, 150, Some(150))).unwrap();
        });
        let asked: Vec<_> = seen.iter().map(|r| r.split(' ').nth(1).unwrap()).collect();
        assert_eq!(asked[..2], ["/me/tracks?limit=50&offset=150", "/me/tracks?limit=50&offset=200"]);
        assert_eq!(seen.len(), 3);
        assert_eq!(sent(&seen[2]), uris(104, 204));

        // Si una falla, suena lo que ya había; sin nada, se avisa.
        let ((), seen) = with(liked_server("offset=150"), |api| {
            *api.device.lock().unwrap() = Some("d".into());
            api.play_in(&record(Kind::Liked, ""), None, loaded(104, 150, Some(150))).unwrap();
        });
        assert_eq!((seen.len(), sent(&seen[1])), (2, uris(104, 150)));
        let (result, _) = with(liked_server("offset=0"), |api| {
            api.play_in(&record(Kind::Liked, ""), None, loaded(0, 0, Some(0)))
        });
        assert!(matches!(result, Err(ApiError::Other(_))));
    }

    #[test]
    fn a_vanished_device_is_looked_up_again_once() {
        let answer = |request: &str, _: &str| {
            if request.starts_with("PUT") && request.contains("device_id=viejo") {
                ("404 No".into(), "{}".into())
            } else if request.starts_with("PUT") {
                ("204 No Content".into(), String::new())
            } else {
                devices()
            }
        };
        let ((), seen) = with(answer, |api| {
            *api.device.lock().unwrap() = Some("viejo".into());
            api.play_in(&record(Kind::Album, "a"), None, Loaded::default()).unwrap();
            assert_eq!(api.device.lock().unwrap().as_deref(), Some("d 1"));
        });
        let methods: Vec<_> = seen.iter().map(|r| r.split(' ').next().unwrap()).collect();
        assert_eq!(methods, ["PUT", "GET", "PUT"]);

        // Recién preguntado y aun así 404: no hay bucle.
        let (result, seen) = with(
            |request, _| if request.starts_with("PUT") { ("404 No".into(), "{}".into()) } else { devices() },
            |api| api.play_in(&record(Kind::Album, "a"), None, Loaded::default()),
        );
        assert_eq!((result, seen.len()), (Err(status(404)), 2));
    }

    #[test]
    fn a_connection_closed_while_idle_is_not_reported_as_offline() {
        use std::io::{Read, Write};
        // Promete seguir abierta y la cierra.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
        });
        let (tokens, _) = fake(|_, _| token_reply("acceso", None, 3600));
        let (auth, _) = signed_in(format!("{tokens}/token"));
        let api = Api { base: &url, auth: &auth, client_id: "id".into(), device: &Mutex::default() };
        for _ in 0..2 {
            api.get("/x").unwrap();
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
