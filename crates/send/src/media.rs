//! Pause and play across the link. A command from Faderust is carried out on
//! this computer's media players (MPRIS, the standard on Linux desktops), and
//! the window can send one to Faderust.
//!
//! No port has to be opened here: the listener tells Faderust every few
//! seconds where it is (from the socket it listens on), and Faderust answers
//! to that address, which a firewall treats as a reply.

use std::net::{IpAddr, UdpSocket};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use faderust_engine::net::media::{self, Cmd, To};
use faderust_engine::net::pair::CONTROL_PORT;

/// Asks Faderust (at `ip`) to pause or resume what plays there.
pub fn send_to_faderust(ip: IpAddr, token: &str, key: &[u8; 32], cmd: Cmd) -> Result<(), String> {
    let msg = media::message(To::Faderust, token, key, cmd).ok_or("Verschlüsseln nicht möglich")?;
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket
        .send_to(msg.as_bytes(), (ip, CONTROL_PORT))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// How often the listener tells Faderust where it is.
const ANNOUNCE_EVERY: Duration = Duration::from_secs(5);

/// Listens for commands from Faderust while the sender runs.
pub struct Listener {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub fn start(faderust: IpAddr, token: String, key: [u8; 32]) -> Result<Listener, String> {
        let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
        socket
            .set_read_timeout(Some(Duration::from_millis(300)))
            .map_err(|e| e.to_string())?;
        let target = (faderust, CONTROL_PORT);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("faderust-send-media".into())
            .spawn(move || {
                let mut buf = [0u8; 512];
                let mut seen = 0u64;
                let mut players = Players::default();
                let mut announced: Option<Instant> = None;
                while !flag.load(Relaxed) {
                    if announced.is_none_or(|t| t.elapsed() >= ANNOUNCE_EVERY) {
                        if let Some(m) = media::listen_message(&token, &key) {
                            let _ = socket.send_to(m.as_bytes(), target);
                        }
                        announced = Some(Instant::now());
                    }
                    let Ok((n, from)) = socket.recv_from(&mut buf) else {
                        continue;
                    };
                    // Only Faderust may give commands.
                    if from.ip() != faderust {
                        continue;
                    }
                    let Ok(text) = std::str::from_utf8(&buf[..n]) else {
                        continue;
                    };
                    let Some((t, hex)) = media::parse_message(text) else {
                        continue;
                    };
                    if t != token {
                        continue;
                    }
                    if let Some(cmd) = media::open(To::Sender, &key, hex, &mut seen) {
                        players.apply(cmd);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Listener {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The players this program paused, so "play" resumes exactly those.
#[derive(Default)]
struct Players {
    paused: Vec<String>,
}

const PREFIX: &str = "org.mpris.MediaPlayer2.";

impl Players {
    fn apply(&mut self, cmd: Cmd) {
        let names = mpris_players();
        let playing: Vec<&String> = names.iter().filter(|n| status(n) == "Playing").collect();
        let pause = match cmd {
            Cmd::Pause => true,
            Cmd::Play => false,
            Cmd::Toggle => !playing.is_empty(),
        };
        if pause {
            for name in playing {
                if call(name, "Pause") && !self.paused.contains(name) {
                    self.paused.push(name.clone());
                }
            }
        } else {
            for name in std::mem::take(&mut self.paused) {
                // Only what is still there and still paused.
                if names.contains(&name) && status(&name) == "Paused" {
                    call(&name, "Play");
                }
            }
        }
    }
}

fn dbus_send(args: &[&str]) -> Option<String> {
    Command::new("dbus-send")
        .args(["--session", "--type=method_call", "--print-reply"])
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
}

/// The bus names of the running media players.
fn mpris_players() -> Vec<String> {
    dbus_send(&[
        "--dest=org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus.ListNames",
    ])
    .map(|text| parse_names(&text))
    .unwrap_or_default()
}

fn parse_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("string \""))
        .filter_map(|l| l.strip_suffix('"'))
        .filter(|n| n.starts_with(PREFIX))
        .map(str::to_string)
        .collect()
}

/// "Playing", "Paused" or "Stopped" (empty when the player does not say).
fn status(name: &str) -> String {
    dbus_send(&[
        &format!("--dest={name}"),
        "/org/mpris/MediaPlayer2",
        "org.freedesktop.DBus.Properties.Get",
        "string:org.mpris.MediaPlayer2.Player",
        "string:PlaybackStatus",
    ])
    .and_then(|t| parse_status(&t))
    .unwrap_or_default()
}

fn parse_status(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.contains("variant"))?;
    let start = line.find('"')? + 1;
    let end = line.rfind('"')?;
    (end > start).then(|| line[start..end].to_string())
}

fn call(name: &str, method: &str) -> bool {
    dbus_send(&[
        &format!("--dest={name}"),
        "/org/mpris/MediaPlayer2",
        &format!("org.mpris.MediaPlayer2.Player.{method}"),
    ])
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_are_found_in_the_name_list() {
        let text = "method return time=1 sender=:1.5 -> dest=:1.90 reply_serial=2\n   array [\n      string \"org.freedesktop.DBus\"\n      string \"org.mpris.MediaPlayer2.vlc\"\n      string \":1.7\"\n      string \"org.mpris.MediaPlayer2.firefox.instance_1_42\"\n   ]\n";
        assert_eq!(
            parse_names(text),
            vec![
                "org.mpris.MediaPlayer2.vlc",
                "org.mpris.MediaPlayer2.firefox.instance_1_42"
            ]
        );
    }

    #[test]
    fn the_playback_status_is_read() {
        let text = "method return time=1 sender=:1.5 -> dest=:1.90 reply_serial=2\n   variant       string \"Playing\"\n";
        assert_eq!(parse_status(text).as_deref(), Some("Playing"));
        assert_eq!(parse_status("nothing"), None);
    }
}
