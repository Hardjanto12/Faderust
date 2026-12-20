//! Finding the computer that runs Faderust and pairing with it.

use std::io::{BufRead, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use faderust_engine::net::pair::{clean, hello, parse_here, CONTROL_PORT, MAGIC};
use faderust_engine::net::secure;
use spake2::{Ed25519Group, Identity, Password, Spake2};

/// How long answers to the search are collected.
const SEARCH: Duration = Duration::from_millis(3000);
/// How often the question is asked again during a search.
const SEND_EVERY: Duration = Duration::from_millis(750);
const ANSWER: Duration = Duration::from_secs(3);

/// A computer that runs Faderust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub ip: IpAddr,
    pub name: String,
}

/// The IPv4 address this computer uses for the network (no packet is sent).
fn local_ipv4() -> Option<std::net::Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v) if !v.is_unspecified() => Some(v),
        _ => None,
    }
}

/// The IPv4 networks this computer is in: (address, prefix length). Read
/// from `ip` where there is one; otherwise the network of the default route,
/// taken as a /24.
fn local_networks() -> Vec<(Ipv4Addr, u8)> {
    let from_ip = Command::new("ip")
        .args(["-4", "-o", "addr", "show"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_ip_addr(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    if !from_ip.is_empty() {
        return from_ip;
    }
    local_ipv4().map(|v| (v, 24)).into_iter().collect()
}

/// Reads `ip -4 -o addr show`; loopback, link-local and container bridges
/// are left out.
fn parse_ip_addr(text: &str) -> Vec<(Ipv4Addr, u8)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(name) = words.nth(1) else { continue };
        let name = name.trim_end_matches(':');
        if name == "lo"
            || ["docker", "br-", "veth", "virbr"]
                .iter()
                .any(|p| name.starts_with(p))
        {
            continue;
        }
        let Some(cidr) = line.split_whitespace().skip_while(|w| *w != "inet").nth(1) else {
            continue;
        };
        let Some((addr, prefix)) = cidr.split_once('/') else {
            continue;
        };
        let (Ok(addr), Ok(prefix)) = (addr.parse::<Ipv4Addr>(), prefix.parse::<u8>()) else {
            continue;
        };
        if addr.is_loopback() || addr.is_link_local() || prefix > 30 {
            continue;
        }
        if !out.contains(&(addr, prefix)) {
            out.push((addr, prefix));
        }
    }
    out
}

/// Where to ask in one network: its broadcast address, and every other
/// address in it (a unicast question gets through where a broadcast does not,
/// e.g. Wi-Fi that filters broadcasts). Networks larger than /22 only get the
/// /22 around the own address.
fn targets_in(addr: Ipv4Addr, prefix: u8) -> (Ipv4Addr, Vec<Ipv4Addr>) {
    let prefix = prefix.clamp(22, 30);
    let mask = u32::MAX << (32 - u32::from(prefix));
    let net = u32::from(addr) & mask;
    let broadcast = Ipv4Addr::from(net | !mask);
    let hosts = (net + 1..net | !mask)
        .map(Ipv4Addr::from)
        .filter(|h| *h != addr)
        .collect();
    (broadcast, hosts)
}

/// Asks the whole network (and `extra`, an address given by hand) who runs
/// Faderust. The question goes out as a broadcast on every network of this
/// computer and, as a second way, to every address of those networks one by
/// one. It is sent again a few times, since UDP may drop it.
pub fn search(extra: Option<IpAddr>) -> Result<Vec<Found>, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket.set_broadcast(true).map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(|e| e.to_string())?;
    let msg = hello();
    let mut broadcasts: Vec<IpAddr> = vec![IpAddr::from([255, 255, 255, 255])];
    let mut sweep: Vec<IpAddr> = Vec::new();
    for (addr, prefix) in local_networks() {
        let (broadcast, hosts) = targets_in(addr, prefix);
        broadcasts.push(IpAddr::V4(broadcast));
        sweep.extend(hosts.into_iter().map(IpAddr::V4));
    }
    if let Some(ip) = extra {
        broadcasts.push(ip);
    }
    let mut found: Vec<Found> = Vec::new();
    let mut buf = [0u8; 512];
    let start = Instant::now();
    let mut next_send = start;
    let mut round = 0;
    while start.elapsed() < SEARCH {
        if Instant::now() >= next_send {
            for ip in &broadcasts {
                let _ = socket.send_to(msg.as_bytes(), SocketAddr::new(*ip, CONTROL_PORT));
            }
            // The one-by-one question twice is enough.
            if round % 2 == 0 {
                for ip in &sweep {
                    let _ = socket.send_to(msg.as_bytes(), SocketAddr::new(*ip, CONTROL_PORT));
                }
            }
            round += 1;
            next_send += SEND_EVERY;
        }
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let name = std::str::from_utf8(&buf[..n]).ok().and_then(parse_here);
        if let Some(name) = name {
            // One entry per computer, even if it answers from several addresses.
            if !found.iter().any(|f| f.name == name) {
                found.push(Found {
                    ip: from.ip(),
                    name,
                });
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

    #[test]
    fn ip_addr_output_is_read() {
        let text = "1: lo    inet 127.0.0.1/8 scope host lo\n\
2: enp3s0    inet 192.168.178.20/24 brd 192.168.178.255 scope global dynamic enp3s0\n\
3: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n\
4: wlan0    inet 169.254.3.4/16 scope link wlan0\n";
        assert_eq!(
            parse_ip_addr(text),
            vec![("192.168.178.20".parse().unwrap(), 24)]
        );
    }

    #[test]
    fn a_network_is_asked_address_by_address() {
        let (broadcast, hosts) = targets_in("192.168.178.20".parse().unwrap(), 24);
        assert_eq!(broadcast, Ipv4Addr::new(192, 168, 178, 255));
        assert_eq!(hosts.len(), 253);
        assert!(!hosts.contains(&Ipv4Addr::new(192, 168, 178, 20)));
        // A big network is cut to /22 around the address.
        let (_, big) = targets_in("10.1.2.3".parse().unwrap(), 8);
        assert_eq!(big.len(), 1021);
    }
}
