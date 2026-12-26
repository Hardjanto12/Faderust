//! Ultra-lightweight LAN Mobile Web Remote (PWA + WebSocket) on one TCP port.
//!
//! Performance budget:
//! - Disabled (default): 0 threads, 0 sockets, 0 allocations.
//! - Enabled, 0 clients: 1 thread blocked in kernel `TcpListener::accept()`.
//! - Active clients (max 4): JSON state pushed only on change; compact `i8`
//!   meter arrays (~40 B) pushed at ~15 Hz while visible, paused automatically
//!   when the phone screen turns off or the tab is hidden.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tungstenite::handshake::server::{ErrorResponse, Request as Handshake, Response};
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::CloseFrame;
use tungstenite::Message;

use crate::audio::{Command, OsdFor};
use crate::config::{Config, Gain, RecordFormat};
use crate::remote::{load_or_create_token, token_matches};
use crate::AppState;

/// Dedicated LAN remote port (separate from localhost Stream Deck port 47811).
pub const PORT: u16 = 47812;
pub const TOKEN_FILE: &str = "mobile.token";
pub const MAX_CLIENTS: usize = 4;

const HELLO_WITHIN: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(66); // ~15 Hz max meter cadence
const UI_HTML: &str = include_str!("mobile_ui.html");
const MANIFEST_JSON: &str = r##"{
  "name": "Faderust Remote",
  "short_name": "Faderust",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#111318",
  "theme_color": "#111318"
}"##;
const SW_JS: &str = "self.addEventListener('fetch', () => {});";

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static CLIENTS: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_TOKEN: Mutex<Option<String>> = Mutex::new(None);
static SERVER_PORT: AtomicUsize = AtomicUsize::new(PORT as usize);

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MobileStatus {
    pub running: bool,
    pub port: u16,
    pub url: String,
    pub qr_url: String,
    pub clients: usize,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputFxKind {
    Denoise,
    Gate,
    Comp,
    Limiter,
    Reverb,
    Echo,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OutputFxKind {
    Eq,
    Limiter,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
enum MobileRequest {
    Hello {
        token: String,
    },
    SetGain {
        input: usize,
        output: usize,
        db: f32,
    },
    AddStripGain {
        input: usize,
        delta: f32,
    },
    SetMuted {
        input: usize,
        output: usize,
        muted: bool,
    },
    ToggleMuted {
        input: usize,
        output: usize,
    },
    SetInputMuted {
        input: usize,
        muted: bool,
    },
    SetMasterGain {
        output: usize,
        db: f32,
    },
    SetMasterMuted {
        output: usize,
        muted: bool,
    },
    ToggleInputFx {
        input: usize,
        effect: InputFxKind,
    },
    ToggleOutputFx {
        output: usize,
        effect: OutputFxKind,
    },
    LoadPreset {
        name: String,
    },
    ToggleRecording {
        output: usize,
    },
    PauseMeters {
        paused: bool,
    },
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct MobileInputFx {
    denoise: bool,
    gate: bool,
    comp: bool,
    limiter: bool,
    reverb: bool,
    echo: bool,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct MobileOutputFx {
    eq: bool,
    limiter: bool,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct MobileInput {
    label: String,
    muted: bool,
    strip_db: f32,
    fx: MobileInputFx,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct MobileOutput {
    label: String,
    db: f32,
    muted: bool,
    exclusive: bool,
    direct_rate: Option<u32>,
    recording: bool,
    fx: MobileOutputFx,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct MobileState {
    inputs: Vec<MobileInput>,
    outputs: Vec<MobileOutput>,
    gains: Vec<Vec<Gain>>,
    presets: Vec<String>,
    active_preset: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "camelCase")]
enum MobilePush {
    State(MobileState),
    Meters { inputs: Vec<i8>, outputs: Vec<i8> },
}

impl MobileState {
    fn from_app(config: &Config, ui: Option<&crate::audio::UiState>) -> Self {
        let inputs = config
            .inputs
            .iter()
            .enumerate()
            .map(|(i, inp)| {
                let strip_db = config
                    .gains
                    .get(i)
                    .and_then(|row| row.iter().map(|g| g.db).reduce(f32::max))
                    .unwrap_or(0.0);
                MobileInput {
                    label: inp.label.clone(),
                    muted: inp.muted,
                    strip_db,
                    fx: MobileInputFx {
                        denoise: inp.fx.denoise,
                        gate: inp.fx.gate,
                        comp: inp.fx.comp,
                        limiter: inp.fx.limiter,
                        reverb: inp.fx.reverb,
                        echo: inp.fx.echo,
                    },
                }
            })
            .collect();
        let outputs = config
            .outputs
            .iter()
            .enumerate()
            .map(|(o, out)| {
                let uo = ui.and_then(|s| s.outputs.get(o));
                MobileOutput {
                    label: out.label.clone(),
                    db: out.master.db,
                    muted: out.master.muted,
                    exclusive: out.exclusive,
                    direct_rate: uo.and_then(|d| d.direct_active_rate),
                    recording: uo.is_some_and(|d| d.recording),
                    fx: MobileOutputFx {
                        eq: out.fx.eq_enabled,
                        limiter: out.fx.limiter,
                    },
                }
            })
            .collect();
        let presets = config.presets.iter().map(|p| p.name.clone()).collect();
        let active_preset = config.active_scene.clone();
        Self {
            inputs,
            outputs,
            gains: config.gains.clone(),
            presets,
            active_preset,
        }
    }
}

/// Fast zero-packet lookup of the active LAN IPv4 address.
pub fn local_lan_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

pub fn token_path(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(TOKEN_FILE)
}

pub fn load_or_create_mobile_token(config_path: &Path) -> io::Result<String> {
    let tok = load_or_create_token(&token_path(config_path))?;
    *ACTIVE_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(tok.clone());
    Ok(tok)
}

pub fn regenerate_token(config_path: &Path) -> io::Result<String> {
    let p = token_path(config_path);
    let _ = fs::remove_file(&p);
    let tok = load_or_create_token(&p)?;
    *ACTIVE_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(tok.clone());
    Ok(tok)
}

pub fn is_running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

pub fn has_clients() -> bool {
    CLIENTS.load(Ordering::Relaxed) > 0
}

pub fn status(config_path: &Path) -> MobileStatus {
    let running = is_running();
    let port = SERVER_PORT.load(Ordering::Relaxed) as u16;
    let ip = local_lan_ipv4()
        .map(|a| a.to_string())
        .unwrap_or_else(|| "127.0.0.1".into());
    let url = format!("http://{ip}:{port}");
    let tok = ACTIVE_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .or_else(|| load_or_create_token(&token_path(config_path)).ok())
        .unwrap_or_default();
    let qr_url = if tok.is_empty() {
        url.clone()
    } else {
        format!("{url}/#token={tok}")
    };
    MobileStatus {
        running,
        port,
        url,
        qr_url,
        clients: CLIENTS.load(Ordering::Relaxed),
    }
}

pub fn start(state: Arc<AppState>) -> Result<MobileStatus, String> {
    start_on(state, PORT)
}

pub fn start_on(state: Arc<AppState>, port: u16) -> Result<MobileStatus, String> {
    if RUNNING.load(Ordering::SeqCst) {
        return Ok(status(&state.path));
    }
    let _ = load_or_create_mobile_token(&state.path).map_err(|e| e.to_string())?;
    let listener =
        TcpListener::bind(("0.0.0.0", port)).map_err(|e| format!("LAN remote port {port}: {e}"))?;
    let bound_port = listener.local_addr().map_or(port, |a| a.port());
    SERVER_PORT.store(bound_port as usize, Ordering::Relaxed);
    STOP.store(false, Ordering::SeqCst);
    RUNNING.store(true, Ordering::SeqCst);

    let server_state = Arc::clone(&state);
    thread::Builder::new()
        .name("faderust-mobile-remote".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if STOP.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else { continue };
                if CLIENTS.load(Ordering::Relaxed) >= MAX_CLIENTS * 2 {
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                let st = Arc::clone(&server_state);
                let _ = thread::Builder::new()
                    .name("faderust-mobile-client".into())
                    .spawn(move || handle_connection(stream, st));
            }
            RUNNING.store(false, Ordering::SeqCst);
        })
        .map_err(|e| {
            RUNNING.store(false, Ordering::SeqCst);
            e.to_string()
        })?;

    Ok(status(&state.path))
}

pub fn stop() {
    if !RUNNING.load(Ordering::SeqCst) {
        return;
    }
    STOP.store(true, Ordering::SeqCst);
    let port = SERVER_PORT.load(Ordering::Relaxed) as u16;
    // Wake the blocking `accept()` immediately.
    let _ = TcpStream::connect(("127.0.0.1", port));
}

fn handle_connection(stream: TcpStream, state: Arc<AppState>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut peek_buf = [0u8; 2048];
    let n = match stream.peek(&mut peek_buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let head = String::from_utf8_lossy(&peek_buf[..n]);
    let lower = head.to_ascii_lowercase();
    if lower.contains("upgrade: websocket") {
        handle_websocket(stream, state);
    } else {
        handle_http(stream, &head);
    }
}

fn handle_http(mut stream: TcpStream, head: &str) {
    let mut drain = [0u8; 2048];
    let _ = stream.read(&mut drain);
    let path = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");
    let (status_line, ctype, body) = match path.split('?').next().unwrap_or("/") {
        "/" | "/index.html" => ("200 OK", "text/html; charset=utf-8", UI_HTML.as_bytes()),
        "/manifest.webmanifest" => (
            "200 OK",
            "application/manifest+json; charset=utf-8",
            MANIFEST_JSON.as_bytes(),
        ),
        "/sw.js" => (
            "200 OK",
            "application/javascript; charset=utf-8",
            SW_JS.as_bytes(),
        ),
        _ => ("404 Not Found", "text/plain; charset=utf-8", b"Not Found".as_slice()),
    };
    let resp = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn current_token() -> String {
    ACTIVE_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

fn handle_websocket(stream: TcpStream, state: Arc<AppState>) {
    if CLIENTS.load(Ordering::Relaxed) >= MAX_CLIENTS {
        return;
    }
    let _ = stream.set_nodelay(true);
    let Ok(mut ws) = tungstenite::accept_hdr(stream, |_req: &Handshake, resp: Response| {
        Ok::<Response, ErrorResponse>(resp)
    }) else {
        return;
    };

    let _ = ws.get_ref().set_read_timeout(Some(HELLO_WITHIN));
    let expected = current_token();
    let authed = match ws.read() {
        Ok(Message::Text(text)) => match serde_json::from_str::<MobileRequest>(&text) {
            Ok(MobileRequest::Hello { token }) => token_matches(&expected, &token),
            _ => false,
        },
        _ => false,
    };
    if !authed {
        let _ = ws.close(Some(CloseFrame {
            code: CloseCode::Library(4401),
            reason: "unauthorized".into(),
        }));
        return;
    }

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            CLIENTS.fetch_sub(1, Ordering::Relaxed);
        }
    }
    CLIENTS.fetch_add(1, Ordering::Relaxed);
    let _guard = Guard;

    let _ = ws.get_ref().set_read_timeout(Some(POLL));
    let mut last_state: Option<MobileState> = None;
    let mut last_meters: (Vec<i8>, Vec<i8>) = (Vec::new(), Vec::new());
    let mut meters_paused = false;
    let mut last_meter_push = Instant::now();

    loop {
        if STOP.load(Ordering::SeqCst) || !token_matches(&current_token(), &expected) {
            let _ = ws.close(Some(CloseFrame {
                code: CloseCode::Library(4401),
                reason: "revoked".into(),
            }));
            break;
        }

        // Push state only when something actually changed.
        let snap = {
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner());
            let ui = state.last_state.lock().unwrap_or_else(|e| e.into_inner());
            MobileState::from_app(&cfg, ui.as_ref())
        };
        if last_state.as_ref() != Some(&snap) {
            let push = MobilePush::State(snap.clone());
            if let Ok(json) = serde_json::to_string(&push) {
                if ws.send(Message::text(json)).is_err() {
                    break;
                }
            }
            last_state = Some(snap);
        }

        // Push compact integer dB meters at ~15 Hz only when visible and changed.
        if !meters_paused && last_meter_push.elapsed() >= POLL {
            last_meter_push = Instant::now();
            let (in_m, out_m) = {
                let ui = state.last_state.lock().unwrap_or_else(|e| e.into_inner());
                match ui.as_ref() {
                    Some(s) => (
                        s.inputs
                            .iter()
                            .map(|d| d.level_db.clamp(-96.0, 12.0).round() as i8)
                            .collect::<Vec<_>>(),
                        s.outputs
                            .iter()
                            .map(|d| d.level_db.clamp(-96.0, 12.0).round() as i8)
                            .collect::<Vec<_>>(),
                    ),
                    None => (Vec::new(), Vec::new()),
                }
            };
            let any_active = in_m.iter().any(|&v| v > -60) || out_m.iter().any(|&v| v > -60);
            if (in_m != last_meters.0 || out_m != last_meters.1)
                && (any_active || !last_meters.0.is_empty())
            {
                let push = MobilePush::Meters {
                    inputs: in_m.clone(),
                    outputs: out_m.clone(),
                };
                if let Ok(json) = serde_json::to_string(&push) {
                    if ws.send(Message::text(json)).is_err() {
                        break;
                    }
                }
                last_meters = (in_m, out_m);
            }
        }

        match ws.read() {
            Ok(Message::Text(text)) => {
                if let Ok(req) = serde_json::from_str::<MobileRequest>(&text) {
                    handle_request(&state, req, &mut meters_paused);
                }
            }
            Ok(Message::Ping(p)) => {
                let _ = ws.send(Message::Pong(p));
            }
            Ok(Message::Close(_)) => break,
            Err(tungstenite::Error::Io(ref e))
                if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => break,
            _ => {}
        }
    }
}

fn handle_request(state: &AppState, req: MobileRequest, meters_paused: &mut bool) {
    match req {
        MobileRequest::Hello { .. } => {}
        MobileRequest::PauseMeters { paused } => {
            *meters_paused = paused;
        }
        MobileRequest::SetGain { input, output, db } => {
            let _ = crate::send(state, Command::SetGain(input, output, db));
        }
        MobileRequest::AddStripGain { input, delta } => {
            let _ = crate::send(state, Command::AddStripGain(input, delta));
        }
        MobileRequest::SetMuted {
            input,
            output,
            muted,
        } => {
            let _ = crate::send(state, Command::SetMuted(input, output, muted));
        }
        MobileRequest::ToggleMuted { input, output } => {
            let _ = crate::send(state, Command::ToggleMuted(input, output));
        }
        MobileRequest::SetInputMuted { input, muted } => {
            let _ = crate::send(state, Command::SetInputMuted(input, muted));
        }
        MobileRequest::SetMasterGain { output, db } => {
            let _ = crate::send(state, Command::SetMasterGain(output, db));
        }
        MobileRequest::SetMasterMuted { output, muted } => {
            let _ = crate::send(state, Command::SetMasterMuted(output, muted));
        }
        MobileRequest::ToggleInputFx { input, effect } => {
            let next_fx = {
                let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.inputs.get(input).map(|i| {
                    let mut fx = i.fx;
                    match effect {
                        InputFxKind::Denoise => fx.denoise = !fx.denoise,
                        InputFxKind::Gate => fx.gate = !fx.gate,
                        InputFxKind::Comp => fx.comp = !fx.comp,
                        InputFxKind::Limiter => fx.limiter = !fx.limiter,
                        InputFxKind::Reverb => fx.reverb = !fx.reverb,
                        InputFxKind::Echo => fx.echo = !fx.echo,
                    }
                    fx
                })
            };
            if let Some(fx) = next_fx {
                let _ = crate::send(state, Command::SetFx(input, fx));
            }
        }
        MobileRequest::ToggleOutputFx { output, effect } => {
            let next_fx = {
                let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.outputs.get(output).map(|o| {
                    let mut fx = o.fx;
                    match effect {
                        OutputFxKind::Eq => fx.eq_enabled = !fx.eq_enabled,
                        OutputFxKind::Limiter => fx.limiter = !fx.limiter,
                    }
                    fx
                })
            };
            if let Some(fx) = next_fx {
                let _ = crate::send(state, Command::SetOutputFx(output, fx));
            }
        }
        MobileRequest::LoadPreset { name } => {
            if crate::apply_preset(state, &name).is_ok() {
                let _ = crate::send(
                    state,
                    Command::Osd(OsdFor::Text("Preset".into(), name)),
                );
            }
        }
        MobileRequest::ToggleRecording { output } => {
            let is_rec = state
                .last_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .and_then(|s| s.outputs.get(output))
                .is_some_and(|o| o.recording);
            if is_rec {
                let _ = crate::send(state, Command::StopRecording(output));
            } else {
                let (dir, fmt, label) = {
                    let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner());
                    let label = cfg
                        .outputs
                        .get(output)
                        .map(|o| o.label.clone())
                        .unwrap_or_else(|| format!("out{}", output + 1));
                    let dir = if cfg.record_dir.trim().is_empty() {
                        std::env::temp_dir()
                    } else {
                        PathBuf::from(cfg.record_dir.trim())
                    };
                    (dir, cfg.record_format, label)
                };
                let ext = match fmt {
                    RecordFormat::AiffI16 | RecordFormat::AiffI24 => "aiff",
                    _ => "wav",
                };
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let safe: String = label
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect();
                let path = dir.join(format!("faderust_{safe}_{ts}.{ext}"));
                let _ = crate::send(state, Command::StartRecording(output, path, fmt));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mobile_requests() {
        let req: MobileRequest =
            serde_json::from_str(r#"{"type":"toggleInputFx","input":0,"effect":"denoise"}"#)
                .unwrap();
        assert_eq!(
            req,
            MobileRequest::ToggleInputFx {
                input: 0,
                effect: InputFxKind::Denoise
            }
        );
        let pause: MobileRequest =
            serde_json::from_str(r#"{"type":"pauseMeters","paused":true}"#).unwrap();
        assert_eq!(pause, MobileRequest::PauseMeters { paused: true });
    }

    #[test]
    fn http_serves_pwa_assets_and_404() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            for _ in 0..3 {
                let (stream, _) = listener.accept().unwrap();
                let mut peek = [0u8; 2048];
                let n = stream.peek(&mut peek).unwrap();
                let head = String::from_utf8_lossy(&peek[..n]).into_owned();
                handle_http(stream, &head);
            }
        });

        let get = |path: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let mut buf = String::new();
            s.read_to_string(&mut buf).unwrap();
            buf
        };

        let index = get("/");
        assert!(index.starts_with("HTTP/1.1 200 OK"));
        assert!(index.contains("FADERUST REMOTE"));

        let manifest = get("/manifest.webmanifest");
        assert!(manifest.starts_with("HTTP/1.1 200 OK"));
        assert!(manifest.contains("Faderust Remote"));

        let missing = get("/nope");
        assert!(missing.starts_with("HTTP/1.1 404 Not Found"));

        server.join().unwrap();
    }
}
