// Portadas de Spotify: descarga acotada y caché en disco. La dirección no es de fiar.

use crate::lyrics::write_atomic;
use gtk::glib;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};
use ureq::http::Uri;

const MAX_IMAGE: u64 = 5 << 20;
const MAX_CACHE: u64 = 200 << 20;
const MAX_REDIRECTS: usize = 3;
// Uno para todas: con uno por portada, cada una abría su conexión TLS.
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("Spoty")
        // Se siguen a mano, para revisar cada dirección.
        .max_redirects(0)
        // De fábrica guarda 3 por servidor; bajan hasta 6 filas, 6 de la repisa y la Sala a la vez.
        .max_idle_connections_per_host(13)
        .max_idle_connections(16)
        .build()
        .into()
});

fn allowed(uri: &Uri) -> bool {
    uri.scheme_str() == Some("https")
        && uri.host().is_some_and(|h| h.ends_with(".scdn.co") || h.ends_with(".spotifycdn.com"))
}

/// La portada en disco, descargándola si hace falta. Bloquea: fuera del hilo de la ventana.
pub fn fetch(url: &str) -> Option<PathBuf> {
    fetch_in(&glib::user_cache_dir().join("spoty/covers"), url, allowed, MAX_CACHE)
}

fn fetch_in(dir: &Path, url: &str, allowed: fn(&Uri) -> bool, cap: u64) -> Option<PathBuf> {
    let mut uri: Uri = url.parse().ok()?;
    if !allowed(&uri) {
        return None;
    }
    let name = glib::compute_checksum_for_string(glib::ChecksumType::Sha256, url)?;
    let file = dir.join(name.as_str());
    if file.is_file() {
        return Some(file);
    }
    for _ in 0..=MAX_REDIRECTS {
        let mut response = AGENT.get(uri.clone()).call().ok()?;
        if response.status().is_redirection() {
            let next = response.headers().get("location")?.to_str().ok()?;
            uri = if next.starts_with('/') && !next.starts_with("//") {
                format!("{}://{}{next}", uri.scheme_str()?, uri.authority()?).parse().ok()?
            } else {
                next.parse().ok()?
            };
            if !allowed(&uri) {
                return None;
            }
            continue;
        }
        if response.status() != 200 {
            return None;
        }
        let bytes = response.body_mut().with_config().limit(MAX_IMAGE).read_to_vec().ok()?;
        write_atomic(&file, &bytes).ok()?;
        trim(dir, cap, &file);
        return Some(file);
    }
    None
}

/// Borra lo más viejo de la carpeta (solo sus archivos) hasta caber en `cap`.
fn trim(dir: &Path, cap: u64, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, size, path) in files {
        if total <= cap {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

/// Qué portada se espera: una que llega tarde se descarta.
#[derive(Default)]
pub struct Slot {
    wanted: Option<String>,
    arrived: bool,
}

impl Slot {
    /// `true` si cambió y hay que actuar.
    pub fn want(&mut self, url: Option<&str>) -> bool {
        if self.wanted.as_deref() == url {
            return false;
        }
        (self.wanted, self.arrived) = (url.map(String::from), false);
        true
    }

    /// `true` si todavía sirve.
    pub fn arrive(&mut self, url: &str) -> bool {
        let still = self.wanted.as_deref() == Some(url);
        self.arrived |= still;
        still
    }

    pub fn overdue(&self, url: &str) -> bool {
        !self.arrived && self.wanted.as_deref() == Some(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::tests::temp_dir;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn local(uri: &Uri) -> bool {
        uri.scheme_str() == Some("http") && uri.host() == Some("127.0.0.1")
    }

    /// La dirección y cuántas conexiones le han abierto.
    fn server() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let connections = Arc::new(AtomicUsize::new(0));
        let count = connections.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                count.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || answer(stream.unwrap()));
            }
        });
        (base, connections)
    }

    /// Contesta todo lo que llegue por la misma conexión.
    fn answer(mut stream: std::net::TcpStream) {
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        while let Some(Ok(request)) = lines.next() {
            while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
            let path = request.split(' ').nth(1).unwrap();
            let (head, body) = match path {
                "/big" => ("200 OK".to_string(), vec![0; MAX_IMAGE as usize + 1]),
                "/moved" => ("302 Found\r\nLocation: /a".to_string(), Vec::new()),
                "/away" => ("302 Found\r\nLocation: http://example.invalid/a".to_string(), Vec::new()),
                "/loop" => ("302 Found\r\nLocation: /loop".to_string(), Vec::new()),
                "/gone" => ("404 Not Found".to_string(), Vec::new()),
                _ => ("200 OK".to_string(), vec![7; 100]),
            };
            let head = format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\n\r\n", body.len());
            if stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body)).is_err() {
                break;
            }
        }
    }

    #[test]
    fn only_spotify_over_https() {
        let ok = |u: &str| allowed(&u.parse().unwrap());
        assert!(ok("https://i.scdn.co/image/x"));
        assert!(ok("https://image-cdn-ak.spotifycdn.com/image/x"));
        for bad in [
            "http://i.scdn.co/x",
            "https://scdn.co.evil.com/x",
            "https://evilscdn.co/x",
            "https://i.scdn.co@evil.com/x",
            "/etc/passwd",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        assert_eq!(fetch_in(Path::new("/nada"), "file:///etc/passwd", allowed, 1), None);
    }

    #[test]
    fn downloads_once_within_limits_and_trims_the_oldest() {
        let (base, _) = server();
        let dir = temp_dir("covers").join("covers");
        let get = |path: &str, cap| fetch_in(&dir, &format!("{base}{path}"), local, cap);

        let first = get("/a", 250).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), [7; 100]);
        assert_eq!(get("/a", 250), Some(first.clone()));
        assert!(get("/moved", 250).is_some());
        for bad in ["/big", "/away", "/loop", "/gone"] {
            assert_eq!(get(bad, 250), None, "{bad}");
        }
        let old = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&first).unwrap().set_modified(old).unwrap();
        let newest = get("/b", 250).unwrap();
        assert!(!first.exists() && newest.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    }

    #[test]
    fn covers_share_one_connection() {
        let (base, connections) = server();
        let dir = temp_dir("covers-shared").join("covers");
        for path in ["/1", "/2", "/3", "/4"] {
            assert!(fetch_in(&dir, &format!("{base}{path}"), local, 1000).is_some());
        }
        assert_eq!(connections.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_late_cover_is_dropped() {
        let mut slot = Slot::default();
        assert!(slot.want(Some("a")) && !slot.want(Some("a")));
        assert!(slot.overdue("a"));
        assert!(slot.want(Some("b")));
        assert!(!slot.arrive("a") && !slot.overdue("a"));
        assert!(slot.arrive("b") && !slot.overdue("b"));
        assert!(slot.want(None));
        assert!(!slot.arrive("b"));
    }
}
