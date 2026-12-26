// Letra de LRCLIB: lectura, búsqueda y caché. Lo que llega de la red no es de fiar.

use crate::ui::Track;
use gtk::glib;
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const BASE: &str = "https://lrclib.net";
const MAX_BYTES: u64 = 1 << 20;
const MISSING_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
// Topes para que una respuesta rara no llene la memoria ni congele la ventana.
const MAX_LINES: usize = 1000;
const MAX_LINE: usize = 300;
const MAX_PLAIN: usize = 20_000;

#[derive(Debug, PartialEq)]
pub struct Line {
    pub at_ms: u64,
    pub text: String,
}

#[derive(Debug, PartialEq)]
pub enum Lyrics {
    Synced(Vec<Line>),
    Plain(String),
    Instrumental,
    Missing,
}

#[derive(Debug, PartialEq)]
pub enum LyricsError {
    Offline,
    /// Segundos que pide esperar el servicio.
    Wait(u64),
    /// Detalle para el registro; nunca lleva datos de la canción.
    Other(String),
}

/// Sin controles: un NUL tumbaría la ventana.
fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|&c| c == '\n' || !c.is_control()).take(max).collect()
}

/// `mm:ss`, `mm:ss.f`, `mm:ss.ff` o `mm:ss.fff`.
fn time(tag: &str) -> Option<u64> {
    let number = |s: &str, max: usize| {
        (!s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (minutes, rest) = tag.split_once(':')?;
    let (seconds, fraction) = rest.split_once(['.', ':']).unwrap_or((rest, "0"));
    let ms = number(fraction, 3)? * 10u64.pow(3 - fraction.len() as u32);
    let seconds = number(seconds, 2).filter(|&s| s < 60)?;
    Some(number(minutes, 4)? * 60_000 + seconds * 1000 + ms)
}

pub fn parse_lrc(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(at) = time(tag) else { break };
            times.push(at);
            rest = after.trim_start();
        }
        let text = clean(rest, MAX_LINE);
        let room = MAX_LINES - lines.len();
        lines.extend(times.into_iter().take(room).map(|at_ms| Line { at_ms, text: text.clone() }));
    }
    lines.sort_by_key(|l| l.at_ms);
    lines
}

/// La línea que suena; `None` antes de la primera. `lines` va en orden.
pub fn current(lines: &[Line], position_ms: u64) -> Option<usize> {
    lines.partition_point(|l| l.at_ms <= position_ms).checked_sub(1)
}

fn seconds(track: &Track) -> u64 {
    track.duration_ms.saturating_add(500) / 1000
}

/// Identifica la canción en la caché y en las respuestas pendientes.
pub fn key(track: &Track) -> String {
    let id = json!([track.title, track.artist, track.album, seconds(track)]).to_string();
    glib::compute_checksum_for_string(glib::ChecksumType::Sha256, &id)
        .expect("SHA-256")
        .into()
}

fn parse(body: &str) -> Option<Lyrics> {
    let value: Value = serde_json::from_str(body).ok()?;
    let object = value.as_object()?;
    let text = |name| object.get(name).and_then(Value::as_str).unwrap_or_default();
    if object.get("instrumental").and_then(Value::as_bool) == Some(true) {
        return Some(Lyrics::Instrumental);
    }
    let lines = parse_lrc(text("syncedLyrics"));
    if !lines.is_empty() {
        return Some(Lyrics::Synced(lines));
    }
    let plain = clean(text("plainLyrics").trim(), MAX_PLAIN);
    Some(if plain.is_empty() { Lyrics::Missing } else { Lyrics::Plain(plain) })
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension(format!("tmp-{}-{:?}", std::process::id(), std::thread::current().id()));
    let done = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    done
}

/// Se guarda la respuesta tal cual; `{}` es "no encontrada" y caduca.
fn cached(file: &Path) -> Option<Lyrics> {
    let handle = std::fs::File::open(file).ok()?;
    let age = handle.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
    let mut body = String::new();
    handle.take(MAX_BYTES).read_to_string(&mut body).ok()?;
    parse(&body).filter(|l| *l != Lyrics::Missing || age.is_some_and(|a| a < MISSING_TTL))
}

pub fn fetch(track: &Track) -> Result<Lyrics, LyricsError> {
    fetch_from(BASE, &glib::user_cache_dir().join("spoty/lyrics"), track)
}

fn fetch_from(base: &str, cache: &Path, track: &Track) -> Result<Lyrics, LyricsError> {
    // Un anuncio o algo sin nombre no se pregunta.
    if track.title.is_empty() || track.artist.is_empty() {
        return Ok(Lyrics::Missing);
    }
    let file = cache.join(key(track)).with_extension("json");
    if let Some(lyrics) = cached(&file) {
        return Ok(lyrics);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("Spoty")
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(format!("{base}/api/get"))
        .query("artist_name", &track.artist)
        .query("track_name", &track.title)
        .query("album_name", &track.album)
        .query("duration", seconds(track).to_string())
        .call()
        .map_err(|_| LyricsError::Offline)?;
    let body = match response.status().as_u16() {
        200 => response.body_mut().with_config().limit(MAX_BYTES).read_to_string().map_err(|e| {
            LyricsError::Other(match e {
                ureq::Error::BodyExceedsLimit(_) => "respuesta demasiado grande".into(),
                _ => "respuesta ilegible".into(),
            })
        })?,
        404 => "{}".into(),
        429 => {
            let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok());
            return Err(LyricsError::Wait(wait.unwrap_or(60)));
        }
        code => return Err(LyricsError::Other(format!("el servicio respondió {code}"))),
    };
    let lyrics = parse(&body).ok_or_else(|| LyricsError::Other("respuesta ilegible".into()))?;
    // Si no se puede guardar, la letra igual se muestra.
    let _ = write_atomic(&file, body.as_bytes());
    Ok(lyrics)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    pub fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spoty-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn track(title: &str) -> Track {
        Track {
            uri: "x".into(),
            title: title.into(),
            artist: "Ana y Luz".into(),
            album: "Álbum".into(),
            cover_url: None,
            thumb_url: None,
            duration_ms: 232_600,
        }
    }

    /// Contesta siempre lo mismo y apunta cada petición (línea y cabeceras).
    fn server(status: &str, body: impl Into<Vec<u8>>) -> (String, Arc<Mutex<Vec<String>>>) {
        let body = body.into();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, status) = (seen.clone(), status.to_string());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = String::new();
                let mut reader = BufReader::new(&stream);
                while reader.read_line(&mut request).unwrap_or(0) > 2 {}
                log.lock().unwrap().push(request);
                let length = body.len();
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(&body);
            }
        });
        (base, seen)
    }

    #[test]
    fn lrc() {
        let l = parse_lrc("[ar:X]\n[00:12.50]uno\n[01:02.003][01:30.00]dos\nbasura\n[00:20.00]");
        assert_eq!(l.iter().map(|x| x.at_ms).collect::<Vec<_>>(), [12_500, 20_000, 62_003, 90_000]);
        assert_eq!(current(&l, 0), None);
        assert_eq!(current(&l, 12_500), Some(0));
        assert_eq!(current(&l, 999_999), Some(3));
        assert_eq!(current(&[], 5), None);
    }

    #[test]
    fn hostile_lrc_neither_panics_nor_explodes() {
        let bad = "[99999999999999999999:00]a\n[00:99]b\n[00:01.1234]c\n[:]\n[00:]\n[é:é]d\n[00:02\n[00:03.5]e\0f";
        assert_eq!(parse_lrc(bad), [Line { at_ms: 3500, text: "ef".into() }]);
        let bomb = format!("{}{}", "[00:01]".repeat(20_000), "x".repeat(100_000));
        let lines = parse_lrc(&bomb);
        assert_eq!((lines.len(), lines[0].text.len()), (MAX_LINES, MAX_LINE));
    }

    #[test]
    fn asks_once_with_only_the_song_data_then_uses_the_cache() {
        let body = r#"{"syncedLyrics":"[00:01.00]hola","plainLyrics":"hola"}"#;
        let (base, seen) = server("200 OK", body);
        let dir = temp_dir("cache");
        let wanted = Lyrics::Synced(vec![Line { at_ms: 1000, text: "hola".into() }]);
        let song = track("../../Mi Canción");
        assert_eq!(fetch_from(&base, &dir, &song).unwrap(), wanted);
        assert_eq!(fetch_from(&base, &dir, &song).unwrap(), wanted);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let request = seen[0].to_lowercase();
        assert!(request.starts_with("get /api/get?artist_name=ana%20y%20luz&track_name="), "{request}");
        assert!(request.contains("&duration=233 ") && request.contains("user-agent: spoty\r\n"), "{request}");
        assert!(!request.contains("cookie") && !request.contains("authorization"));
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, [std::ffi::OsString::from(format!("{}.json", key(&song)))]);
    }

    #[test]
    fn plain_and_instrumental() {
        let dir = temp_dir("kinds");
        let (base, _) = server("200 OK", r#"{"syncedLyrics":null,"plainLyrics":"<b>uno</b>\ndos"}"#);
        assert_eq!(fetch_from(&base, &dir, &track("a")).unwrap(), Lyrics::Plain("<b>uno</b>\ndos".into()));
        let (base, _) = server("200 OK", r#"{"instrumental":true,"syncedLyrics":null}"#);
        assert_eq!(fetch_from(&base, &dir, &track("b")).unwrap(), Lyrics::Instrumental);
    }

    #[test]
    fn missing_is_asked_again_after_seven_days() {
        let (base, seen) = server("404 Not Found", r#"{"code":404}"#);
        let dir = temp_dir("missing");
        let song = track("nada");
        assert_eq!(fetch_from(&base, &dir, &song).unwrap(), Lyrics::Missing);
        assert_eq!(fetch_from(&base, &dir, &song).unwrap(), Lyrics::Missing);
        assert_eq!(seen.lock().unwrap().len(), 1);
        let file = dir.join(key(&song)).with_extension("json");
        let old = std::time::SystemTime::now() - MISSING_TTL - Duration::from_secs(60);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(old).unwrap();
        assert_eq!(fetch_from(&base, &dir, &song).unwrap(), Lyrics::Missing);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn failures_are_not_cached() {
        let dir = temp_dir("failures");
        for (status, body, expected) in [
            ("429 Too Many Requests", String::new(), LyricsError::Wait(60)),
            ("500 Oops", String::new(), LyricsError::Other("el servicio respondió 500".into())),
            ("200 OK", "<html>".into(), LyricsError::Other("respuesta ilegible".into())),
            ("200 OK", " ".repeat(MAX_BYTES as usize + 1), LyricsError::Other("respuesta demasiado grande".into())),
        ] {
            let (base, _) = server(status, body);
            assert_eq!(fetch_from(&base, &dir, &track("x")), Err(expected));
        }
        let (base, _) = server("200 OK", &b"{\"plainLyrics\":\"\xff\"}"[..]);
        assert!(matches!(fetch_from(&base, &dir, &track("x")), Err(LyricsError::Other(_))));
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(fetch_from(&format!("http://{closed}"), &dir, &track("x")), Err(LyricsError::Offline));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
}
