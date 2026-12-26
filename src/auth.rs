// Entrada a la cuenta con PKCE. El token de renovación vive en el llavero; el de acceso, solo en memoria.

use gtk::{gio, glib};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const SCOPES: &str = "user-library-read playlist-read-private playlist-read-collaborative user-read-playback-state user-modify-playback-state user-read-recently-played";
const MAX_REQUEST: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AuthError {
    NeedsLogin,
    Offline,
    Denied,
    Keyring,
    /// Otro programa (u otro Spoty entrando) ocupa el puerto de retorno.
    PortBusy,
    /// Lo cancelaron o nadie contestó a tiempo.
    Cancelled,
    NoBrowser,
}

pub trait Store: Send + Sync {
    fn get(&self) -> Result<Option<String>, AuthError>;
    fn set(&self, token: &str) -> Result<(), AuthError>;
    fn delete(&self) -> Result<(), AuthError>;
}

const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const ADDRESS: &str = "127.0.0.1:8898";
const REDIRECT: &str = "http://127.0.0.1:8898/login";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
/// Se renueva antes de caducar para que no venza a media petición.
const EARLY: u64 = 60;

/// El llavero de GNOME (Secret Service).
struct Keyring;

impl Keyring {
    fn entry() -> Result<keyring_core::Entry, AuthError> {
        // Solo se recuerda el éxito: si el servicio no contestó, el siguiente intento vuelve a probar.
        static READY: Mutex<bool> = Mutex::new(false);
        let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
        if !*ready {
            let store = zbus_secret_service_keyring_store::Store::new().map_err(|_| AuthError::Keyring)?;
            keyring_core::set_default_store(store);
            *ready = true;
        }
        keyring_core::Entry::new("io.github.ariot117.Spoty", "refresh-token").map_err(|_| AuthError::Keyring)
    }
}

impl Store for Keyring {
    fn get(&self) -> Result<Option<String>, AuthError> {
        match Self::entry()?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(_) => Err(AuthError::Keyring),
        }
    }

    fn set(&self, token: &str) -> Result<(), AuthError> {
        Self::entry()?.set_password(token).map_err(|_| AuthError::Keyring)
    }

    fn delete(&self) -> Result<(), AuthError> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(_) => Err(AuthError::Keyring),
        }
    }
}

/// Sin `Debug`: guarda tokens.
struct Tokens {
    access: String,
    refresh: Option<String>,
    expires: Instant,
}

pub struct Auth {
    token_url: String,
    store: Box<dyn Store>,
    /// El candado se sostiene durante la renovación: así solo hay una a la vez.
    session: Mutex<Session>,
}

/// Sin `Debug`: guarda tokens.
#[derive(Default)]
struct Session {
    access: Option<(String, Instant)>,
    /// Token de renovación rotado que el llavero no quiso guardar; manda sobre el del llavero.
    unsaved: Option<String>,
}

/// La sesión de la app, contra Spotify y el llavero.
pub fn shared() -> &'static Auth {
    static AUTH: LazyLock<Auth> = LazyLock::new(|| Auth::new(TOKEN_URL.into(), Box::new(Keyring)));
    &AUTH
}

pub fn client_id() -> Result<String, AuthError> {
    crate::settings::read(&crate::settings::path(), "client_id")
        .and_then(|v| v.as_str().map(String::from))
        .ok_or(AuthError::NeedsLogin)
}

/// Abre el navegador y espera la vuelta. Bloquea: va en un hilo de red.
pub fn login(client_id: &str, cancel: &AtomicBool) -> Result<(), AuthError> {
    shared().sign_in(client_id, bind(ADDRESS)?, cancel, LOGIN_TIMEOUT, |url| {
        gio::AppInfo::launch_default_for_uri(url, None::<&gio::AppLaunchContext>).is_ok()
    })
}

fn base64url(bytes: &[u8]) -> String {
    glib::base64_encode(bytes).replace('+', "-").replace('/', "_").replace('=', "")
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .expect("/dev/urandom");
    base64url(&bytes)
}

fn challenge(verifier: &str) -> String {
    let hex = glib::compute_checksum_for_string(glib::ChecksumType::Sha256, verifier).expect("SHA-256");
    let digest: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hexadecimal"))
        .collect();
    base64url(&digest)
}

fn escape(text: &str) -> glib::GString {
    glib::Uri::escape_string(text, None, false)
}

fn bind(address: &str) -> Result<TcpListener, AuthError> {
    let listener = TcpListener::bind(address).map_err(|_| AuthError::PortBusy)?;
    listener.set_nonblocking(true).map_err(|_| AuthError::PortBusy)?;
    Ok(listener)
}

/// La línea de petición, con tope de tamaño y de tiempo en total.
fn read_request(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut request = Vec::new();
    let mut chunk = [0; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        let n = stream.read(&mut chunk).ok().filter(|&n| n > 0)?;
        request.extend_from_slice(&chunk[..n]);
        if request.len() > MAX_REQUEST {
            return None;
        }
    }
    Some(String::from_utf8_lossy(&request).lines().next()?.to_string())
}

/// Página fija: nunca repite nada de lo que llegó.
fn reply(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!("<!doctype html><html lang=\"es-MX\"><meta charset=\"utf-8\"><title>Spoty</title><p>{text}</p>");
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Espera a que el navegador vuelva a `/login` con nuestro `state`. Lo demás no termina la espera.
fn wait_for_code(listener: &TcpListener, state: &str, cancel: &AtomicBool, timeout: Duration) -> Result<String, AuthError> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            return Err(AuthError::Cancelled);
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let Some(line) = read_request(&mut stream) else { continue };
        let target = line.strip_prefix("GET ").and_then(|r| r.split(' ').next()).unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != "/login" {
            reply(&mut stream, "404 Not Found", "Aquí no hay nada.");
            continue;
        }
        let param = |name| {
            let value = query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='))?;
            glib::Uri::unescape_string(value, None).map(String::from)
        };
        if param("state").as_deref() != Some(state) {
            reply(&mut stream, "400 Bad Request", "Esta respuesta no es de Spoty.");
            continue;
        }
        return match param("code") {
            Some(code) => {
                reply(&mut stream, "200 OK", "Listo. Ya puedes cerrar esta pestaña y volver a Spoty.");
                Ok(code)
            }
            None => {
                reply(&mut stream, "200 OK", "No se autorizó la entrada. Vuelve a Spoty para intentarlo de nuevo.");
                Err(AuthError::Denied)
            }
        };
    }
}

impl Auth {
    pub fn new(token_url: String, store: Box<dyn Store>) -> Auth {
        Auth { token_url, store, session: Mutex::default() }
    }

    /// El token de acceso. `stale` es uno que la API ya rechazó.
    pub fn token(&self, client_id: &str, stale: Option<&str>) -> Result<String, AuthError> {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((token, expires)) = session.access.as_ref()
            && *expires > Instant::now()
            && stale != Some(token.as_str())
        {
            return Ok(token.clone());
        }
        session.access = None;
        let refresh = match &session.unsaved {
            Some(token) => token.clone(),
            None => self.store.get()?.ok_or(AuthError::NeedsLogin)?,
        };
        let form = [("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", client_id)];
        match self.request(&form) {
            Ok(tokens) => {
                session.access = Some((tokens.access.clone(), tokens.expires));
                if let Some(keep) = tokens.refresh.or_else(|| session.unsaved.take()) {
                    // El de acceso sirve aunque no se pueda guardar; se reintenta en la siguiente renovación.
                    session.unsaved = self.store.set(&keep).is_err().then_some(keep);
                }
                Ok(tokens.access)
            }
            Err(error) => {
                if error == AuthError::NeedsLogin {
                    session.unsaved = None;
                    // Si no se puede borrar, igual hay que volver a entrar.
                    let _ = self.store.delete();
                }
                Err(error)
            }
        }
    }

    pub fn sign_in(
        &self,
        client_id: &str,
        listener: TcpListener,
        cancel: &AtomicBool,
        timeout: Duration,
        open: impl FnOnce(&str) -> bool,
    ) -> Result<(), AuthError> {
        let (verifier, state) = (random(), random());
        let url = format!(
            "{AUTHORIZE_URL}?client_id={}&response_type=code&redirect_uri={}&scope={}&state={state}&code_challenge_method=S256&code_challenge={}",
            escape(client_id),
            escape(REDIRECT),
            escape(SCOPES),
            challenge(&verifier),
        );
        if !open(&url) {
            return Err(AuthError::NoBrowser);
        }
        let code = wait_for_code(&listener, &state, cancel, timeout)?;
        let tokens = self.request(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", REDIRECT),
            ("client_id", client_id),
            ("code_verifier", &verifier),
        ])?;
        let refresh = tokens.refresh.ok_or(AuthError::Denied)?;
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        self.store.set(&refresh)?;
        *session = Session { access: Some((tokens.access, tokens.expires)), unsaved: None };
        Ok(())
    }

    /// Una petición al punto de tokens. Los errores nunca llevan el cuerpo de la respuesta.
    fn request(&self, form: &[(&str, &str)]) -> Result<Tokens, AuthError> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent("Spoty")
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into();
        let mut response = agent
            .post(&self.token_url)
            .send_form(form.iter().copied())
            .map_err(|_| AuthError::Offline)?;
        let status = response.status().as_u16();
        if status == 429 || status >= 500 {
            return Err(AuthError::Offline);
        }
        let body = response.body_mut().with_config().limit(1 << 16).read_to_string().map_err(|_| AuthError::Offline)?;
        let value: Value = serde_json::from_str(&body).unwrap_or_default();
        let text = |name| value.get(name).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
        if status != 200 {
            return Err(match text("error").as_deref() {
                Some("invalid_grant") => AuthError::NeedsLogin,
                _ => AuthError::Denied,
            });
        }
        let lifetime = value.get("expires_in").and_then(Value::as_u64).unwrap_or(3600).min(86_400);
        Ok(Tokens {
            access: text("access_token").ok_or(AuthError::Denied)?,
            refresh: text("refresh_token"),
            expires: Instant::now() + Duration::from_secs(lifetime.saturating_sub(EARLY)),
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;

    /// Almacén en memoria: las pruebas nunca tocan el llavero real.
    #[derive(Clone, Default)]
    pub struct Memory(pub Arc<Mutex<Option<String>>>);

    impl Store for Memory {
        fn get(&self) -> Result<Option<String>, AuthError> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn set(&self, token: &str) -> Result<(), AuthError> {
            *self.0.lock().unwrap() = Some(token.into());
            Ok(())
        }
        fn delete(&self) -> Result<(), AuthError> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    pub type Log = Arc<Mutex<Vec<String>>>;

    /// Servidor local: `answer` recibe la petición entera y devuelve (estado y cabeceras extra, cuerpo).
    pub fn fake(answer: impl Fn(&str, &str) -> (String, String) + Send + 'static) -> (String, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Log = Arc::default();
        let (log, own) = (seen.clone(), base.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                while reader.read_line(&mut request).unwrap_or(0) > 2 {}
                let length = request
                    .lines()
                    .find_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                request.push_str(std::str::from_utf8(&body).unwrap());
                log.lock().unwrap().push(request.clone());
                let (head, body) = answer(&request, &own);
                let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (base, seen)
    }

    pub fn token_reply(access: &str, refresh: Option<&str>, expires: u64) -> (String, String) {
        let mut body = serde_json::json!({ "access_token": access, "expires_in": expires });
        if let Some(refresh) = refresh {
            body["refresh_token"] = refresh.into();
        }
        ("200 OK".into(), body.to_string())
    }

    pub fn signed_in(token_url: String) -> (Auth, Memory) {
        let store = Memory::default();
        store.set("viejo").unwrap();
        (Auth::new(token_url, Box::new(store.clone())), store)
    }

    #[test]
    fn pkce_challenge_matches_rfc_7636() {
        let got = challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(got, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (a, b) = (random(), random());
        assert!(a.len() == 43 && a != b);
        assert!(a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'), "{a}");
    }

    #[test]
    fn invalid_grant_forgets_the_session_after_one_request() {
        let (url, seen) = fake(|_, _| ("400 Bad Request".into(), r#"{"error":"invalid_grant"}"#.into()));
        let (auth, store) = signed_in(url);
        assert_eq!(auth.token("id", None), Err(AuthError::NeedsLogin));
        assert_eq!(auth.token("id", None), Err(AuthError::NeedsLogin));
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(store.get().unwrap(), None);
        let request = seen.lock().unwrap()[0].clone();
        assert!(request.contains("grant_type=refresh_token&refresh_token=viejo&client_id=id"), "{request}");
        assert!(!request.to_lowercase().contains("authorization:"));
    }

    #[test]
    fn invalid_grant_also_drops_the_token_kept_in_memory() {
        use std::sync::atomic::AtomicUsize;
        let calls = AtomicUsize::new(0);
        let (url, seen) = fake(move |_, _| match calls.fetch_add(1, Ordering::SeqCst) {
            0 => ("200 OK".into(), r#"{"access_token":"a","expires_in":3600}"#.into()),
            _ => ("400 Bad Request".into(), r#"{"error":"invalid_grant"}"#.into()),
        });
        let (auth, _) = signed_in(url);
        assert_eq!(auth.token("id", None).as_deref(), Ok("a"));
        assert_eq!(auth.token("id", Some("a")), Err(AuthError::NeedsLogin));
        // Si quedara en memoria, esto devolvería "a" sin preguntar.
        assert_eq!(auth.token("id", None), Err(AuthError::NeedsLogin));
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn network_and_server_failures_keep_the_session() {
        let (down, _) = fake(|_, _| ("503 No".into(), String::new()));
        let (limited, _) = fake(|_, _| ("429 No".into(), String::new()));
        for url in ["http://127.0.0.1:1".into(), down, limited] {
            let (auth, store) = signed_in(url);
            assert_eq!(auth.token("id", None), Err(AuthError::Offline));
            assert_eq!(store.get().unwrap().as_deref(), Some("viejo"));
        }
        let (bad_client, _) = fake(|_, _| ("400 No".into(), r#"{"error":"invalid_client"}"#.into()));
        let (auth, store) = signed_in(bad_client);
        assert_eq!(auth.token("id", None), Err(AuthError::Denied));
        assert!(store.get().unwrap().is_some());
    }

    #[test]
    fn simultaneous_calls_renew_once_and_save_the_rotated_token() {
        let (url, seen) = fake(|_, _| {
            std::thread::sleep(Duration::from_millis(50));
            token_reply("acceso", Some("nuevo"), 3600)
        });
        let (auth, store) = signed_in(url);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| assert_eq!(auth.token("id", None).unwrap(), "acceso"));
            }
        });
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(store.get().unwrap().as_deref(), Some("nuevo"));
    }

    #[test]
    fn renews_before_expiry_and_keeps_the_token_when_none_comes_back() {
        let (url, seen) = fake(|_, _| token_reply("acceso", None, 30));
        let (auth, store) = signed_in(url);
        auth.token("id", None).unwrap();
        auth.token("id", None).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 2);
        assert_eq!(store.get().unwrap().as_deref(), Some("viejo"));
    }

    /// Llavero que no deja escribir mientras `broken`.
    struct Flaky(Memory, Arc<AtomicBool>);

    impl Store for Flaky {
        fn get(&self) -> Result<Option<String>, AuthError> {
            self.0.get()
        }
        fn set(&self, token: &str) -> Result<(), AuthError> {
            if self.1.load(Ordering::Relaxed) {
                return Err(AuthError::Keyring);
            }
            self.0.set(token)
        }
        fn delete(&self) -> Result<(), AuthError> {
            self.0.delete()
        }
    }

    #[test]
    fn a_rotated_token_that_cannot_be_saved_is_not_lost() {
        let count = std::sync::atomic::AtomicUsize::new(0);
        let (url, seen) = fake(move |_, _| {
            let first = count.fetch_add(1, Ordering::Relaxed) == 0;
            token_reply("acceso", first.then_some("nuevo"), 30)
        });
        let store = Memory::default();
        store.set("viejo").unwrap();
        let broken = Arc::new(AtomicBool::new(true));
        let auth = Auth::new(url, Box::new(Flaky(store.clone(), broken.clone())));
        assert_eq!(auth.token("id", None).unwrap(), "acceso");
        assert_eq!(auth.token("id", None).unwrap(), "acceso");
        assert!(seen.lock().unwrap()[1].contains("refresh_token=nuevo&"));
        assert_eq!(store.get().unwrap().as_deref(), Some("viejo"));
        broken.store(false, Ordering::Relaxed);
        auth.token("id", None).unwrap();
        assert_eq!(store.get().unwrap().as_deref(), Some("nuevo"));
    }

    fn param(url: &str, name: &str) -> String {
        let query = url.split_once('?').unwrap().1;
        let value = query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).unwrap();
        glib::Uri::unescape_string(value, None).unwrap().into()
    }

    fn visit(port: u16, target: &str) -> String {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        reply
    }

    fn sign_in(token_url: String, visits: fn(u16, String)) -> (Result<(), AuthError>, Memory, String) {
        let store = Memory::default();
        let auth = Auth::new(token_url, Box::new(store.clone()));
        let listener = bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut opened = String::new();
        let done = auth.sign_in("mi id", listener, &AtomicBool::new(false), Duration::from_secs(5), |url| {
            opened = url.into();
            let state = param(url, "state");
            std::thread::spawn(move || visits(port, state));
            true
        });
        (done, store, opened)
    }

    #[test]
    fn login_ignores_strangers_and_exchanges_the_code() {
        let (url, seen) = fake(|_, _| token_reply("acceso", Some("renovacion"), 3600));
        let (done, store, opened) = sign_in(url, |port, state| {
            assert!(visit(port, "/favicon.ico").starts_with("HTTP/1.1 404"));
            assert!(visit(port, "/login?code=malo&state=otro").starts_with("HTTP/1.1 400"));
            assert!(visit(port, "/login?error=access_denied").starts_with("HTTP/1.1 400"));
            assert!(visit(port, &format!("/otra?code=malo&state={state}")).starts_with("HTTP/1.1 404"));
            // Una petición enorme se corta sin tumbar la espera.
            let mut flood = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            let _ = flood.write_all(&vec![b'x'; MAX_REQUEST * 2]);
            drop(flood);
            let page = visit(port, &format!("/login?code=el%2Dcodigo&state={state}"));
            assert!(page.starts_with("HTTP/1.1 200") && !page.contains("el-codigo") && !page.contains(&state));
        });
        assert_eq!(done, Ok(()));
        assert_eq!(store.get().unwrap().as_deref(), Some("renovacion"));
        assert!(opened.starts_with("https://accounts.spotify.com/authorize?"), "{opened}");
        assert_eq!(param(&opened, "client_id"), "mi id");
        assert_eq!(param(&opened, "redirect_uri"), "http://127.0.0.1:8898/login");
        assert_eq!(param(&opened, "scope"), SCOPES);
        assert_eq!(param(&opened, "code_challenge_method"), "S256");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let form = format!("?{}", seen[0].lines().last().unwrap());
        assert_eq!(param(&form, "code"), "el-codigo");
        assert_eq!(param(&form, "grant_type"), "authorization_code");
        assert_eq!(challenge(&param(&form, "code_verifier")), param(&opened, "code_challenge"));
        assert!(!form.contains("secret"));
    }

    #[test]
    fn login_denied_cancelled_timed_out_or_without_port() {
        let (done, store, _) = sign_in("http://127.0.0.1:1".into(), |port, state| {
            visit(port, &format!("/login?error=access_denied&state={state}"));
        });
        assert_eq!(done, Err(AuthError::Denied));
        assert_eq!(store.get().unwrap(), None);

        let auth = Auth::new("http://127.0.0.1:1".into(), Box::new(Memory::default()));
        let listen = || bind("127.0.0.1:0").unwrap();
        let cancel = AtomicBool::new(false);
        let done = auth.sign_in("id", listen(), &cancel, Duration::from_secs(5), |_| {
            cancel.store(true, Ordering::Relaxed);
            true
        });
        assert_eq!(done, Err(AuthError::Cancelled));
        cancel.store(false, Ordering::Relaxed);
        let done = auth.sign_in("id", listen(), &cancel, Duration::from_millis(50), |_| true);
        assert_eq!(done, Err(AuthError::Cancelled));
        let done = auth.sign_in("id", listen(), &cancel, Duration::from_secs(5), |_| false);
        assert_eq!(done, Err(AuthError::NoBrowser));

        let taken = listen();
        let address = taken.local_addr().unwrap().to_string();
        assert_eq!(bind(&address).err(), Some(AuthError::PortBusy));
    }
}
