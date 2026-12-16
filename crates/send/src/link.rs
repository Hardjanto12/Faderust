//! Finding the computer that runs Faderust and pairing with it.

use std::io::{BufRead, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use faderust_engine::net::pair::{clean, hello, parse_here, CONTROL_PORT, MAGIC};
use faderust_engine::net::secure;
use spake2::{Ed25519Group, Identity, Password, Spake2};

/// How long answers to the search are collected.
const SEARCH: Duration = Duration::from_millis(1500);
const ANSWER: Duration = Duration::from_secs(3);

/// A computer that runs Faderust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub ip: IpAddr,
    pub name: String,
}

/// Asks the whole network (and `extra`, an address given by hand) who runs
/// Faderust.
pub fn search(extra: Option<IpAddr>) -> Result<Vec<Found>, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket.set_broadcast(true).map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let msg = hello();
    let _ = socket.send_to(msg.as_bytes(), ("255.255.255.255", CONTROL_PORT));
    if let Some(ip) = extra {
        let _ = socket.send_to(msg.as_bytes(), SocketAddr::new(ip, CONTROL_PORT));
    }
    let mut found: Vec<Found> = Vec::new();
    let mut buf = [0u8; 512];
    let end = Instant::now() + SEARCH;
    while Instant::now() < end {
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let name = std::str::from_utf8(&buf[..n]).ok().and_then(parse_here);
        if let Some(name) = name {
            let f = Found {
                ip: from.ip(),
                name,
            };
            if !found.contains(&f) {
                found.push(f);
            }
        }
    }
    Ok(found)
}

/// Pairs with `code` (SPAKE2, so the code is never sent). Returns the token
/// the sound is sent under and the audio key, both as the Faderust computer
/// will know them.
pub fn pair(
    ip: IpAddr,
    computer: &str,
    code: &str,
    sender: &str,
) -> Result<(String, String), String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(ANSWER))
        .map_err(|e| e.to_string())?;
    let to = SocketAddr::new(ip, CONTROL_PORT);
    let computer = clean(computer);
    let sender = clean(sender);
    let wrong = || "wrong code, or pairing is not running (it ends after 2 minutes)".to_string();

    let (state, msg_a) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.as_bytes()),
        &Identity::new(sender.as_bytes()),
        &Identity::new(computer.as_bytes()),
    );
    let ask = format!("{MAGIC} PAKE1 {} {sender}", secure::to_hex(&msg_a));
    let answer = exchange(&socket, to, &ask)?;
    let msg_b = answer
        .strip_prefix("FDR1 PAKE2 ")
        .and_then(secure::from_hex)
        .ok_or_else(wrong)?;
    let shared = state.finish(&msg_b).map_err(|_| wrong())?;
    let keys = secure::keys(&shared);

    let proof = secure::seal(&keys.confirm, b"confirm", b"confirm")
        .ok_or("no random source to pair with")?;
    let answer = exchange(
        &socket,
        to,
        &format!("{MAGIC} CONF {}", secure::to_hex(&proof)),
    )?;
    let sealed = answer
        .strip_prefix("FDR1 OK ")
        .and_then(secure::from_hex)
        .ok_or_else(wrong)?;
    let plain = secure::open(&keys.token, b"token", &sealed).ok_or_else(wrong)?;
    let plain = String::from_utf8(plain).map_err(|_| wrong())?;
    let (token, _) = plain.split_once(' ').ok_or_else(wrong)?;
    Ok((token.to_string(), secure::to_hex(&keys.audio)))
}

/// Sends one request and returns the answer text.
fn exchange(socket: &UdpSocket, to: SocketAddr, msg: &str) -> Result<String, String> {
    socket
        .send_to(msg.as_bytes(), to)
        .map_err(|e| e.to_string())?;
    let mut buf = [0u8; 512];
    let (n, _) = socket
        .recv_from(&mut buf)
        .map_err(|_| "no answer: is pairing started in Faderust?".to_string())?;
    Ok(std::str::from_utf8(&buf[..n])
        .unwrap_or("")
        .trim()
        .to_string())
}

/// This computer's name, as shown to the Faderust computer.
pub fn own_name() -> String {
    for var in ["HOSTNAME", "COMPUTERNAME", "HOST"] {
        if let Ok(n) = std::env::var(var) {
            if !n.trim().is_empty() {
                return n.trim().to_string();
            }
        }
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "faderust-send".into())
}

fn store_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("faderust-send").join("paired.txt"))
}

/// The pairings saved earlier: (computer name, token, audio key in hex).
pub fn saved() -> Vec<(String, String, String)> {
    let text = store_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    parse_saved(&text)
}

fn parse_saved(text: &str) -> Vec<(String, String, String)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (c, t, k) = (f.next()?, f.next()?, f.next()?);
            (!c.is_empty() && !t.is_empty() && secure::from_hex(k)?.len() == 32)
                .then(|| (c.to_string(), t.to_string(), k.to_string()))
        })
        .collect()
}

/// Remembers a pairing (a newer one for the same computer replaces the old).
pub fn save(computer: &str, token: &str, key: &str) -> Result<(), String> {
    let path = store_path().ok_or("no home folder to save the pairing in")?;
    let mut all = saved();
    all.retain(|(c, _, _)| c != computer);
    all.push((computer.to_string(), token.to_string(), key.to_string()));
    let text: String = all
        .iter()
        .map(|(c, t, k)| format!("{c}\t{t}\t{k}\n"))
        .collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

/// Asks for the code on the terminal.
pub fn ask_code(computer: &str) -> Result<String, String> {
    print!("Start pairing in Faderust on \"{computer}\" and enter the 6 digit code: ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let code = line.trim().to_string();
    if code.is_empty() {
        return Err("no code entered".into());
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_pairings_are_read() {
        let key = "ab".repeat(32);
        let text =
            format!("Desk PC\tabc123\t{key}\nbroken line\nOld\tdef456\nOther\tdef456\t{key}\n");
        assert_eq!(
            parse_saved(&text),
            vec![
                ("Desk PC".to_string(), "abc123".to_string(), key.clone()),
                ("Other".to_string(), "def456".to_string(), key),
            ]
        );
    }
}
