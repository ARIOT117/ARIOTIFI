// El reproductor oficial (Soloist) como proceso aparte, controlado por WebSocket local.
// Su salida lleva el nombre de la cuenta: nunca se imprime ni se guarda.

use crate::player::{self, Event, MAX_MESSAGE};
use crate::ui::Repeat;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

const INSTALLER: &str = include_str!("../scripts/instalar-soloist.sh");
const LIFE_DAYS: i64 = 90;
const RETRIES: u32 = 3;
const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

unsafe extern "C" {
    safe fn kill(pid: i32, signal: i32) -> i32;
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Command {
    Play(Option<String>),
    Pause,
    Next,
    Previous,
    Seek(u64),
    Volume(u8),
    Shuffle(bool),
    Repeat(Repeat),
    Activate,
}

impl Command {
    pub fn to_json(&self) -> Vec<String> {
        let order = |name: &str, field: Option<(&str, Value)>| {
            let mut message = json!({"type": "command", "command": name});
            if let Some((key, value)) = field {
                message[key] = value;
            }
            message.to_string()
        };
        let enabled = |name, on: bool| order(name, Some(("enabled", on.into())));
        vec![match self {
            Command::Play(uri) => order("play", uri.as_deref().map(|u| ("uri", u.into()))),
            Command::Pause => order("pause", None),
            Command::Next => order("skip_next", None),
            Command::Previous => order("skip_prev", None),
            Command::Seek(ms) => order("seek", Some(("position_ms", (*ms).into()))),
            Command::Volume(v) => order("set_volume", Some(("volume", (*v).min(100).into()))),
            Command::Shuffle(on) => enabled("set_shuffle", *on),
            Command::Activate => order("activate", None),
            // En el orden de la documentación.
            Command::Repeat(mode) => {
                return match mode {
                    Repeat::Off => vec![enabled("set_repeat_track", false), enabled("set_repeat_context", false)],
                    Repeat::All => vec![enabled("set_repeat_track", false), enabled("set_repeat_context", true)],
                    Repeat::One => vec![enabled("set_repeat_context", false), enabled("set_repeat_track", true)],
                };
            }
        }]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Problem {
    NotInstalled,
    NoKey,
    NotPaired,
    Expired,
    /// Detalle para el registro; no sale de la salida de Soloist.
    Stopped(String),
}

impl Problem {
    pub fn from_exit(code: Option<i32>, stderr: &str) -> Problem {
        match code {
            Some(10) => Problem::Expired,
            Some(1) if stderr.contains("API key") => Problem::NoKey,
            Some(code) => Problem::Stopped(format!("código {code}")),
            None => Problem::Stopped("señal".into()),
        }
    }
}

/// Instala o renueva Soloist con el script incrustado; lo que diga se descarta. Bloquea.
pub fn install(mut bash: std::process::Command) -> bool {
    let child = bash.arg("-s").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    let sent = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(INSTALLER.as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && sent
}

/// Lo que dice `--version` (incluye la fecha de compilación); no inicia sesión ni toca datos.
pub fn version(bin: &std::path::Path) -> Option<String> {
    let output = std::process::Command::new(bin).arg("--version").stdin(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned())
}

/// Días que le quedan a la compilación; `None` si ya venció o no se reconoce la fecha.
pub fn days_left(version: &str, now: i64) -> Option<i64> {
    // La salida real: `soloist 2.1.1.16 build 1798221707 (20261225) (gf827bc67b2) (linux/x86_64)`.
    let built = version.split('(').find_map(|part| {
        let (date, _) = part.split_once(')')?;
        if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let number = |r: std::ops::Range<usize>| date[r].parse::<i32>().ok();
        gtk::glib::DateTime::from_utc(number(0..4)?, number(4..6)?, number(6..8)?, 0, 0, 0.0).ok()
    })?;
    let left = built.to_unix() + LIFE_DAYS * 86_400 - now;
    (left > 0).then(|| (left + 86_399) / 86_400)
}

#[derive(Clone)]
pub struct Config {
    pub bin: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub volume: u8,
    /// Cuánto se espera la sesión antes de decir que falta vincular.
    pub pair_wait: Duration,
    /// Primera espera antes de reintentar; se duplica.
    pub retry_wait: Duration,
    /// Cuánto puede tardar en abrir su WebSocket.
    pub connect_wait: Duration,
    /// Vivo este tiempo, los reintentos vuelven a cero.
    pub stable: Duration,
}

impl Config {
    pub fn standard(volume: u8) -> Config {
        let data = gtk::glib::user_data_dir().join("spoty");
        Config {
            bin: data.join("bin/soloist"),
            data: data.join("soloist"),
            cache: gtk::glib::user_cache_dir().join("spoty/soloist"),
            volume,
            pair_wait: Duration::from_secs(10),
            retry_wait: Duration::from_secs(1),
            connect_wait: Duration::from_secs(15),
            stable: Duration::from_secs(60),
        }
    }
}

pub struct Soloist {
    orders: mpsc::Sender<Command>,
    stop: Arc<AtomicBool>,
    supervisor: Option<JoinHandle<()>>,
}

type Port = Arc<Mutex<Option<u16>>>;
type Events = async_channel::Sender<Event>;

/// El canal debe ser sin tope: al soltar `Soloist` ya nadie lo lee.
pub fn start(config: Config, events: Events) -> Result<Soloist, Problem> {
    if !config.bin.is_file() {
        return Err(Problem::NotInstalled);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let port = Port::default();
    let (orders, queue) = mpsc::channel();
    let (tx, shared) = (events.clone(), port.clone());
    thread::spawn(move || sender(queue, shared, tx));
    let flag = stop.clone();
    let supervisor = thread::spawn(move || supervise(config, events, port, flag));
    Ok(Soloist { orders, stop, supervisor: Some(supervisor) })
}

impl Soloist {
    pub fn send(&self, command: Command) {
        let _ = self.orders.send(command);
    }

    /// Pide el cierre sin esperarlo.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Ya no queda proceso que esperar: soltarlo no bloquea.
    pub fn finished(&self) -> bool {
        self.supervisor.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Soloist {
    /// Termina al proceso. Espera a lo sumo un par de segundos.
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.supervisor.take() {
            let _ = thread.join();
        }
    }
}

fn connect(port: u16, timeout: Duration) -> Option<WebSocket<TcpStream>> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let url = format!("ws://127.0.0.1:{port}/");
    let (socket, _) = tungstenite::client::client_with_config(url, stream, Some(config)).ok()?;
    socket.get_ref().set_read_timeout(Some(timeout)).ok()?;
    Some(socket)
}

/// Una conexión corta por orden; cada mensaje espera su `command_result`.
fn deliver(port: u16, command: &Command) -> Result<(), ()> {
    let mut socket = connect(port, Duration::from_secs(3)).ok_or(())?;
    for message in command.to_json() {
        socket.send(Message::text(message)).map_err(drop)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let reply = socket.read().map_err(drop)?;
            let value: Option<Value> = reply.to_text().ok().and_then(|t| serde_json::from_str(t).ok());
            match value.as_ref().and_then(|v| v["type"].as_str()) {
                Some("command_result") => break,
                Some("error") => return Err(()),
                _ if Instant::now() > deadline => return Err(()),
                _ => {}
            }
        }
    }
    let _ = socket.close(None);
    Ok(())
}

/// Volumen y saltos: a lo sumo uno cada 100 ms, y el último siempre sale.
fn sender(orders: mpsc::Receiver<Command>, port: Port, events: Events) {
    const GAP: Duration = Duration::from_millis(100);
    let mut queue = VecDeque::new();
    let mut last: Option<Instant> = None;
    while let Some(mut command) = queue.pop_front().or_else(|| orders.recv().ok()) {
        if matches!(command, Command::Volume(_) | Command::Seek(_)) {
            if let Some(last) = last {
                thread::sleep(GAP.saturating_sub(last.elapsed()));
            }
            queue.extend(orders.try_iter());
            let kind = std::mem::discriminant(&command);
            while let Some(i) = queue.iter().position(|c| std::mem::discriminant(c) == kind) {
                command = queue.remove(i).expect("índice recién encontrado");
            }
            last = Some(Instant::now());
        }
        let port = *port.lock().expect("puerto");
        let sent = port.is_some_and(|port| deliver(port, &command).is_ok());
        let _ = match command {
            Command::Play(Some(uri)) if !sent => events.send_blocking(Event::PlayFailed(uri)),
            Command::Volume(volume) if sent => events.send_blocking(Event::Volume(volume)),
            Command::Volume(volume) => events.send_blocking(Event::VolumeFailed(volume)),
            _ if !sent => events.send_blocking(Event::Error("la orden no llegó".into())),
            _ => Ok(()),
        };
    }
}

enum Process {
    Own { child: Child, stderr: Arc<Mutex<Vec<u8>>>, reader: JoinHandle<()> },
    /// Quedó vivo de un Spoty que no cerró bien.
    Adopted(u32),
}

/// Que `pid` sea nuestro binario usando nuestra carpeta: nada más se toca.
fn is_ours(pid: u32, config: &Config) -> bool {
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let bin = std::fs::canonicalize(&config.bin).unwrap_or_else(|_| config.bin.clone());
    // Si se actualizó el binario mientras corría, el enlace lo dice.
    let exe = exe.as_os_str().as_bytes();
    let exe = exe.strip_suffix(b" (deleted)").unwrap_or(exe);
    let data = config.data.as_os_str().as_bytes();
    exe == bin.as_os_str().as_bytes()
        && std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.split(|&b| b == 0).any(|a| a == data))
}

fn adopt(config: &Config) -> Option<Process> {
    let pid: u32 = std::fs::read_to_string(config.data.join("soloist.pid")).ok()?.trim().parse().ok()?;
    (pid > 1 && i32::try_from(pid).is_ok() && is_ours(pid, config)).then_some(Process::Adopted(pid))
}

fn spawn(config: &Config) -> std::io::Result<Process> {
    // Los de un proceso muerto apuntan a un puerto que ya no es suyo.
    for file in ["ws.port", "ws.addr"] {
        let _ = std::fs::remove_file(config.data.join(file));
    }
    let mut command = std::process::Command::new(&config.bin);
    command
        .args(["-n", "Spoty", "--data-dir"])
        .arg(&config.data)
        .arg("--cache-dir")
        .arg(&config.cache)
        .args(["--cache-size", "500", "--ws", "127.0.0.1:0", "--initial-volume"])
        .arg(config.volume.min(100).to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        // Recién escrito (una actualización): se libera enseguida.
        Err(e) if e.kind() == ErrorKind::ExecutableFileBusy => {
            thread::sleep(Duration::from_millis(100));
            command.spawn()?
        }
        child => child?,
    };
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let (pipe, kept) = (child.stderr.take(), stderr.clone());
    let reader = thread::spawn(move || {
        let Some(mut pipe) = pipe else { return };
        let mut chunk = [0; 1024];
        while let Ok(read @ 1..) = pipe.read(&mut chunk) {
            let mut kept = kept.lock().expect("stderr");
            let room = 4096_usize.saturating_sub(kept.len()).min(read);
            kept.extend_from_slice(&chunk[..room]);
        }
    });
    Ok(Process::Own { child, stderr, reader })
}

impl Process {
    fn alive(&mut self, config: &Config) -> bool {
        match self {
            Process::Own { child, .. } => matches!(child.try_wait(), Ok(None)),
            Process::Adopted(pid) => is_ours(*pid, config),
        }
    }

    fn signal(&mut self, config: &Config, signal: i32) {
        if !self.alive(config) {
            return;
        }
        let pid = match self {
            Process::Own { child, .. } => child.id(),
            Process::Adopted(pid) => *pid,
        };
        kill(pid as i32, signal);
    }

    /// Termina si sigue vivo y dice por qué se había ido.
    fn finish(mut self, config: &Config) -> Problem {
        let died = !self.alive(config);
        self.signal(config, SIGTERM);
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.alive(config) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        self.signal(config, SIGKILL);
        match self {
            Process::Own { mut child, stderr, reader } => {
                let status = child.wait().ok();
                let deadline = Instant::now() + Duration::from_millis(200);
                while !reader.is_finished() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                let stderr = stderr.lock().expect("stderr");
                match status {
                    Some(status) if died => Problem::from_exit(status.code(), &String::from_utf8_lossy(&stderr)),
                    _ => Problem::Stopped("no respondía".into()),
                }
            }
            Process::Adopted(_) => Problem::Stopped("proceso adoptado".into()),
        }
    }
}

fn pause(wait: Duration, stop: &AtomicBool) {
    let deadline = Instant::now() + wait;
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20).min(wait));
    }
}

/// Se conecta y escucha hasta que se corte. Devuelve cuánto duró la conexión, si la hubo.
fn listen(config: &Config, process: &mut Process, events: &Events, port: &Port, stop: &AtomicBool) -> Option<Duration> {
    let deadline = Instant::now() + config.connect_wait;
    let mut socket = loop {
        if stop.load(Ordering::Relaxed) || !process.alive(config) || Instant::now() > deadline {
            return None;
        }
        let number = std::fs::read_to_string(config.data.join("ws.port")).ok().and_then(|p| p.trim().parse().ok());
        if let Some(number) = number
            && let Some(socket) = connect(number, Duration::from_millis(200))
        {
            *port.lock().expect("puerto") = Some(number);
            break socket;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let since = Instant::now();
    let mut logged_out: Option<Instant> = None;
    let mut told = false;
    while !stop.load(Ordering::Relaxed) && process.alive(config) {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let event = player::parse(&text);
                if let Event::Auth { logged_in, .. } = event {
                    if logged_in {
                        (logged_out, told) = (None, false);
                        let state = json!({"type": "command", "command": "get_state"}).to_string();
                        if socket.send(Message::text(state)).is_err() {
                            break;
                        }
                    } else {
                        logged_out.get_or_insert_with(Instant::now);
                    }
                }
                // Los errores de esta conexión son de `get_state`: no deshacen ningún toque.
                if !matches!(event, Event::Ignored | Event::Error(_)) {
                    let _ = events.send_blocking(event);
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        if !told && logged_out.is_some_and(|since| since.elapsed() >= config.pair_wait) {
            told = true;
            let _ = events.send_blocking(Event::Problem(Problem::NotPaired));
        }
    }
    Some(since.elapsed())
}

fn supervise(config: Config, events: Events, port: Port, stop: Arc<AtomicBool>) {
    let mut process: Option<Process> = None;
    // Cortes del canal y caídas del proceso cuentan juntos.
    let mut failures = 0;
    while !stop.load(Ordering::Relaxed) {
        let started = match process.take() {
            Some(running) => Ok(running),
            None => adopt(&config).map_or_else(|| spawn(&config), Ok),
        };
        let problem = match started {
            Ok(mut running) => {
                let lasted = listen(&config, &mut running, &events, &port, &stop);
                port.lock().expect("puerto").take();
                if stop.load(Ordering::Relaxed) {
                    process = Some(running);
                    break;
                }
                if let Some(lasted) = lasted {
                    let _ = events.send_blocking(Event::Lost);
                    if lasted >= config.stable {
                        failures = 0;
                    }
                    // Solo se cortó el canal (por ejemplo al suspender): se vuelve a conectar.
                    if failures < RETRIES && running.alive(&config) {
                        process = Some(running);
                        pause(config.retry_wait * (1 << failures), &stop);
                        failures += 1;
                        continue;
                    }
                }
                running.finish(&config)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Problem::NotInstalled,
            Err(e) => Problem::Stopped(e.kind().to_string()),
        };
        if !matches!(problem, Problem::Stopped(_)) || failures == RETRIES {
            let _ = events.send_blocking(Event::Problem(problem));
            return;
        }
        pause(config.retry_wait * (1 << failures), &stop);
        failures += 1;
    }
    if let Some(running) = process {
        running.finish(&config);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::tests::temp_dir;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;

    /// Soloist de mentiras: manda `auth_state`, anota lo que recibe y confirma las órdenes.
    fn server(logged_in: bool, drops: usize) -> (u16, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (log, received) = mpsc::channel();
        thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let log = log.clone();
                thread::spawn(move || {
                    let Ok(mut socket) = tungstenite::accept(stream.unwrap()) else { return };
                    let auth = json!({"type": "auth_state", "logged_in": logged_in}).to_string();
                    let _ = socket.send(Message::text(auth));
                    while let Ok(Message::Text(text)) = socket.read() {
                        let _ = log.send(text.to_string());
                        if n < drops && text.contains("get_state") {
                            return;
                        }
                        if !text.contains("get_state") {
                            let _ = socket.send(Message::text(r#"{"type":"command_result"}"#));
                        }
                    }
                });
            }
        });
        (port, received)
    }

    fn config(name: &str) -> Config {
        let dir = temp_dir(name);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        Config {
            bin: dir.join("soloist"),
            data: dir.join("data"),
            cache: dir.join("cache"),
            volume: 60,
            pair_wait: Duration::from_millis(150),
            retry_wait: Duration::from_millis(20),
            connect_wait: Duration::from_secs(5),
            stable: Duration::from_secs(60),
        }
    }

    fn script(config: &Config, body: &str) {
        std::fs::write(&config.bin, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&config.bin, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// Un Soloist que escribe su puerto y se queda; `$4` es la carpeta de datos.
    fn serving(config: &Config, port: u16) {
        script(config, &format!("echo {port} > \"$4/ws.port\"\necho $$ > \"$4/soloist.pid\"\nexec sleep 30"));
    }

    fn next(events: &async_channel::Receiver<Event>, mut wanted: impl FnMut(&Event) -> bool) -> Event {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match events.try_recv() {
                Ok(event) if wanted(&event) => return event,
                Ok(_) => {}
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
            assert!(Instant::now() < deadline, "no llegó el aviso");
        }
    }

    fn received(log: &mpsc::Receiver<String>) -> String {
        log.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn gone(pid: u32) -> bool {
        std::fs::read_link(format!("/proc/{pid}/exe")).is_err()
    }

    #[test]
    fn days_left_come_from_the_build_date() {
        let version = "soloist 2.1.1.16 build 1798221707 (20261225) (gf827bc67b2) (linux/x86_64)\n";
        let day = |n: i64| gtk::glib::DateTime::from_utc(2026, 12, 25, 0, 0, 0.0).unwrap().to_unix() + n * 86_400;
        assert_eq!(days_left(version, day(0)), Some(90));
        assert_eq!(days_left(version, day(83)), Some(7));
        assert_eq!(days_left(version, day(89) + 3600), Some(1));
        assert_eq!(days_left(version, day(90)), None);
        for unknown in ["", "soloist 2.1.1.16 (linux/x86_64)", "(20261345)", "build 1798221707"] {
            assert_eq!(days_left(unknown, day(0)), None, "{unknown}");
        }
    }

    /// El instalador de verdad por la entrada estándar, con un `curl` de mentiras.
    #[test]
    fn installer_replaces_the_binary_only_when_the_download_is_good() {
        let dir = temp_dir("soloist-install");
        std::fs::create_dir_all(dir.join("path")).unwrap();
        std::fs::create_dir_all(dir.join("new")).unwrap();
        let write = |path: PathBuf, body: &str| {
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        let tarball = dir.join("soloist.tar.gz");
        write(dir.join("path/curl"), &format!(
            "while [ $# -gt 1 ]; do [ \"$1\" = --output ] && exec cp {} \"$2\"; shift; done; exit 1",
            tarball.display()
        ));
        let run = || {
            let mut bash = std::process::Command::new("bash");
            let path = format!("{}:/usr/bin:/bin", dir.join("path").display());
            bash.env("PATH", path).env("XDG_DATA_HOME", dir.join("data"));
            install(bash)
        };
        assert!(!run(), "sin descarga");
        write(dir.join("new/soloist"), "cat >/dev/null; echo nuevo");
        let packed = std::process::Command::new("tar")
            .args(["-czf"]).arg(&tarball).arg("-C").arg(dir.join("new")).arg("soloist").status().unwrap();
        assert!(packed.success());
        assert!(run());
        let bin = dir.join("data/spoty/bin/soloist");
        let good = std::fs::read(&bin).unwrap();
        std::fs::write(&tarball, "roto").unwrap();
        assert!(!run());
        assert_eq!(std::fs::read(&bin).unwrap(), good);
        assert_eq!(std::fs::read_dir(dir.join("data/spoty")).unwrap().count(), 2, "sin restos de descarga");
    }

    #[test]
    fn messages() {
        assert_eq!(
            Command::Seek(30000).to_json(),
            [json!({"type": "command", "command": "seek", "position_ms": 30000}).to_string()]
        );
        let repeat = Command::Repeat(Repeat::One).to_json();
        assert!(repeat[0].contains("set_repeat_context") && repeat[0].contains("false"));
        assert!(repeat[1].contains("set_repeat_track") && repeat[1].contains("true"));
        assert!(Command::Play(None).to_json()[0].contains(r#""command":"play""#));
        assert_eq!(Problem::from_exit(Some(10), ""), Problem::Expired);
        assert_eq!(Problem::from_exit(Some(1), "Error: API key setup is incomplete."), Problem::NoKey);
        assert!(matches!(Problem::from_exit(Some(1), "otra cosa"), Problem::Stopped(_)));
        assert!(matches!(Problem::from_exit(None, ""), Problem::Stopped(_)));
    }

    #[test]
    fn order_reaches_the_server_and_is_confirmed() {
        let (port, log) = server(true, 0);
        assert_eq!(deliver(port, &Command::Repeat(Repeat::All)), Ok(()));
        assert!(received(&log).contains("set_repeat_track"));
        assert!(received(&log).contains("set_repeat_context"));
    }

    #[test]
    fn volume_is_rationed_and_the_last_one_goes_out() {
        let (port, log) = server(true, 0);
        let (events, _) = async_channel::unbounded();
        let (orders, queue) = mpsc::channel();
        for v in 1..=30 {
            orders.send(Command::Volume(v)).unwrap();
        }
        let shared = Arc::new(Mutex::new(Some(port)));
        let thread = thread::spawn(move || sender(queue, shared, events));
        assert!(received(&log).contains(r#""volume":30"#));
        for v in [31, 32, 33] {
            orders.send(Command::Volume(v)).unwrap();
        }
        let start = Instant::now();
        drop(orders);
        thread.join().unwrap();
        assert!(start.elapsed() >= Duration::from_millis(50));
        let rest: Vec<_> = std::iter::from_fn(|| log.recv_timeout(Duration::from_millis(200)).ok()).collect();
        assert!(rest.len() <= 2 && rest.last().unwrap().contains(r#""volume":33"#), "{rest:?}");
    }

    #[test]
    fn starts_past_a_stale_port_reconnects_and_stops_its_child() {
        let config = config("soloist-run");
        let (port, log) = server(true, 1);
        std::fs::write(config.data.join("ws.port"), "1").unwrap();
        serving(&config, port);
        let (tx, events) = async_channel::unbounded();
        let soloist = start(config.clone(), tx).unwrap();
        next(&events, |e| matches!(e, Event::Auth { logged_in: true, .. }));
        assert!(received(&log).contains("get_state"));
        // El servidor cortó la primera conexión: con el proceso vivo, se vuelve a pedir el estado.
        assert!(received(&log).contains("get_state"));
        let pid: u32 = std::fs::read_to_string(config.data.join("soloist.pid")).unwrap().trim().parse().unwrap();
        soloist.send(Command::Pause);
        assert!(received(&log).contains("pause"));
        assert!(!soloist.finished());
        soloist.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !soloist.finished() {
            assert!(Instant::now() < deadline, "no terminó");
            thread::sleep(Duration::from_millis(5));
        }
        drop(soloist);
        assert!(gone(pid));
    }

    #[test]
    fn volume_is_confirmed_or_reported_as_failed() {
        let (port, _log) = server(true, 0);
        for (port, confirmed) in [(Some(port), true), (None, false)] {
            let (tx, events) = async_channel::unbounded();
            let (orders, queue) = mpsc::channel();
            orders.send(Command::Volume(40)).unwrap();
            drop(orders);
            sender(queue, Arc::new(Mutex::new(port)), tx);
            let event = events.try_recv().unwrap();
            assert_eq!(matches!(event, Event::Volume(40)), confirmed);
            assert_eq!(matches!(event, Event::VolumeFailed(40)), !confirmed);
        }
    }

    #[test]
    fn a_cut_channel_is_told_once_and_recovers() {
        let config = config("soloist-cut");
        let (port, _log) = server(true, 1);
        serving(&config, port);
        let (tx, events) = async_channel::unbounded();
        let _soloist = start(config, tx).unwrap();
        next(&events, |e| matches!(e, Event::Auth { .. }));
        let mut lost = 0;
        next(&events, |e| {
            lost += usize::from(matches!(e, Event::Lost));
            matches!(e, Event::Auth { .. })
        });
        assert_eq!(lost, 1);
    }

    #[test]
    fn a_channel_that_keeps_cutting_gives_up() {
        let mut config = config("soloist-flapping");
        // El proceso llega a ser más viejo que `stable`; ninguna conexión sí.
        (config.retry_wait, config.stable) = (Duration::from_millis(60), Duration::from_millis(150));
        let (port, _log) = server(true, usize::MAX);
        serving(&config, port);
        let (tx, events) = async_channel::unbounded();
        let _soloist = start(config.clone(), tx).unwrap();
        let mut lost = 0;
        let problem = next(&events, |e| {
            lost += usize::from(matches!(e, Event::Lost));
            matches!(e, Event::Problem(_))
        });
        assert!(matches!(problem, Event::Problem(Problem::Stopped(_))));
        assert_eq!(lost, 4);
        let pid: u32 = std::fs::read_to_string(config.data.join("soloist.pid")).unwrap().trim().parse().unwrap();
        assert!(gone(pid));
    }

    #[test]
    fn stable_connections_start_the_count_over() {
        let mut config = config("soloist-stable");
        config.stable = Duration::ZERO;
        let (port, log) = server(true, 6);
        serving(&config, port);
        let (tx, _events) = async_channel::unbounded();
        let _soloist = start(config, tx).unwrap();
        for _ in 0..7 {
            assert!(received(&log).contains("get_state"));
        }
    }

    #[test]
    fn says_when_pairing_is_missing() {
        let config = config("soloist-pair");
        let (port, _log) = server(false, 0);
        serving(&config, port);
        let (tx, events) = async_channel::unbounded();
        let _soloist = start(config, tx).unwrap();
        next(&events, |e| matches!(e, Event::Problem(Problem::NotPaired)));
    }

    #[test]
    fn retries_three_times_and_never_when_it_cannot_help() {
        let cases = [
            ("exit 1", 4, Problem::Stopped("código 1".into())),
            ("exit 10", 1, Problem::Expired),
            ("echo 'Error: API key setup is incomplete.' >&2; exit 1", 1, Problem::NoKey),
        ];
        for (i, (body, runs, expected)) in cases.into_iter().enumerate() {
            let config = config(&format!("soloist-exit-{i}"));
            script(&config, &format!("echo x >> \"$4/runs\"\n{body}"));
            let (tx, events) = async_channel::unbounded();
            let _soloist = start(config.clone(), tx).unwrap();
            let problem = next(&events, |e| matches!(e, Event::Problem(_)));
            assert!(matches!(problem, Event::Problem(p) if p == expected));
            assert_eq!(std::fs::read_to_string(config.data.join("runs")).unwrap().lines().count(), runs);
        }
        let mut missing = config("soloist-missing");
        missing.bin = missing.bin.with_extension("no");
        assert!(matches!(start(missing, async_channel::unbounded().0), Err(Problem::NotInstalled)));
    }

    #[test]
    fn adopts_our_orphan_and_nothing_else() {
        let config = config("soloist-adopt");
        std::fs::copy("/bin/sh", &config.bin).unwrap();
        // Un proceso ajeno con su número en nuestro archivo no se toca.
        std::fs::write(config.data.join("soloist.pid"), std::process::id().to_string()).unwrap();
        assert!(adopt(&config).is_none());

        let mut command = std::process::Command::new(&config.bin);
        command.args(["-c", "read x", "--data-dir"]).arg(&config.data).stdin(Stdio::piped());
        let mut orphan = command.spawn().or_else(|_| {
            thread::sleep(Duration::from_millis(100));
            command.spawn()
        })
        .unwrap();
        let _stdin = orphan.stdin.take();
        let (port, log) = server(true, 0);
        std::fs::write(config.data.join("soloist.pid"), orphan.id().to_string()).unwrap();
        std::fs::write(config.data.join("ws.port"), port.to_string()).unwrap();
        let mut other = config.clone();
        other.data = other.data.join("otra");
        assert!(!is_ours(orphan.id(), &other));

        let (tx, events) = async_channel::unbounded();
        let soloist = start(config, tx).unwrap();
        next(&events, |e| matches!(e, Event::Auth { .. }));
        assert!(received(&log).contains("get_state"));
        drop(soloist);
        assert!(!orphan.wait().unwrap().success());
    }
}
