//! Pause and play across the network link: each side can ask the other to
//! pause or resume what it plays (video, music).
//!
//! A command is one UDP message, `FDR1 MEDIA <token> <hex>`. The hex part is
//! the command sealed with the audio key of the pairing, so only a paired
//! computer can send one. It carries its time, and a command that is old or
//! not newer than the last one is refused, so a recorded message cannot be
//! played again later. The direction is part of what is sealed, so a command
//! to the sender cannot be turned around and sent to Faderust.
//!
//! The sender needs no open port: while it sends, it tells Faderust every few
//! seconds where it listens (`FDR1 LISTEN <token> <hex>`, sent from the very
//! socket it listens on), and Faderust sends its commands back from its
//! control port ([`super::pair::CONTROL_PORT`]) to that address. A firewall
//! sees this as the answer to the sender's own traffic.

use std::time::{SystemTime, UNIX_EPOCH};

use super::pair::MAGIC;
use super::secure;

const LISTEN_AAD: &[u8] = b"media listen";
/// How far a command's time may be from ours (the clocks differ a little).
const WINDOW_MS: u64 = 10_000;

/// What to do with the playing media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Pause,
    Play,
    /// Pause what plays; if nothing plays, resume what was paused before.
    Toggle,
}

impl Cmd {
    fn name(self) -> &'static str {
        match self {
            Cmd::Pause => "PAUSE",
            Cmd::Play => "PLAY",
            Cmd::Toggle => "TOGGLE",
        }
    }

    fn parse(s: &str) -> Option<Cmd> {
        Some(match s {
            "PAUSE" => Cmd::Pause,
            "PLAY" => Cmd::Play,
            "TOGGLE" => Cmd::Toggle,
            _ => return None,
        })
    }
}

/// Who a command is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Faderust,
    Sender,
}

impl To {
    fn aad(self) -> &'static [u8] {
        match self {
            To::Faderust => b"media to faderust",
            To::Sender => b"media to sender",
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The message that asks the other side to do `cmd`.
pub fn message(to: To, token: &str, key: &[u8; 32], cmd: Cmd) -> Option<String> {
    message_at(to, token, key, cmd, now_ms())
}

fn message_at(to: To, token: &str, key: &[u8; 32], cmd: Cmd, at: u64) -> Option<String> {
    let sealed = secure::seal(key, to.aad(), format!("{at} {}", cmd.name()).as_bytes())?;
    Some(format!("{MAGIC} MEDIA {token} {}", secure::to_hex(&sealed)))
}

/// The token and the sealed part of a media message.
pub fn parse_message(msg: &str) -> Option<(&str, &str)> {
    let rest = msg
        .trim()
        .strip_prefix(MAGIC)?
        .trim_start()
        .strip_prefix("MEDIA ")?;
    let (token, hex) = rest.split_once(' ')?;
    Some((token, hex.trim()))
}

/// The message with which the sender announces where it listens.
pub fn listen_message(token: &str, key: &[u8; 32]) -> Option<String> {
    listen_message_at(token, key, now_ms())
}

fn listen_message_at(token: &str, key: &[u8; 32], at: u64) -> Option<String> {
    let sealed = secure::seal(key, LISTEN_AAD, format!("{at} LISTEN").as_bytes())?;
    Some(format!(
        "{MAGIC} LISTEN {token} {}",
        secure::to_hex(&sealed)
    ))
}

/// Opens an announcement; same rules as [`open`] (fresh, newer than `last`).
pub fn open_listen(key: &[u8; 32], hex: &str, last: &mut u64) -> bool {
    open_listen_at(key, hex, last, now_ms())
}

fn open_listen_at(key: &[u8; 32], hex: &str, last: &mut u64, now: u64) -> bool {
    let Some(plain) = secure::from_hex(hex).and_then(|c| secure::open(key, LISTEN_AAD, &c)) else {
        return false;
    };
    let Ok(plain) = String::from_utf8(plain) else {
        return false;
    };
    let Some((at, word)) = plain.split_once(' ') else {
        return false;
    };
    let Ok(at) = at.parse::<u64>() else {
        return false;
    };
    if word != "LISTEN" || at.abs_diff(now) > WINDOW_MS || at <= *last {
        return false;
    }
    *last = at;
    true
}

/// Opens a command. `last` is the time of the newest command accepted so far
/// for this pairing; it is moved forward when this one is accepted.
pub fn open(to: To, key: &[u8; 32], hex: &str, last: &mut u64) -> Option<Cmd> {
    open_at(to, key, hex, last, now_ms())
}

fn open_at(to: To, key: &[u8; 32], hex: &str, last: &mut u64, now: u64) -> Option<Cmd> {
    let plain = secure::open(key, to.aad(), &secure::from_hex(hex)?)?;
    let plain = String::from_utf8(plain).ok()?;
    let (at, cmd) = plain.split_once(' ')?;
    let at: u64 = at.parse().ok()?;
    if at.abs_diff(now) > WINDOW_MS || at <= *last {
        return None;
    }
    let cmd = Cmd::parse(cmd)?;
    *last = at;
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh key for each test: none is written down here.
    fn key() -> [u8; 32] {
        use std::hash::{BuildHasher, RandomState};
        let random = RandomState::new();
        std::array::from_fn(|i| random.hash_one(i) as u8)
    }

    #[test]
    fn a_command_goes_through_once() {
        let key = key();
        let msg = message_at(To::Sender, "tok", &key, Cmd::Toggle, 1_000_000).unwrap();
        let (token, hex) = parse_message(&msg).unwrap();
        assert_eq!(token, "tok");
        let mut last = 0;
        assert_eq!(
            open_at(To::Sender, &key, hex, &mut last, 1_000_500),
            Some(Cmd::Toggle)
        );
        // The same message again is a replay.
        assert_eq!(open_at(To::Sender, &key, hex, &mut last, 1_000_600), None);
    }

    #[test]
    fn an_old_command_is_refused() {
        let key = key();
        let msg = message_at(To::Faderust, "tok", &key, Cmd::Pause, 1_000_000).unwrap();
        let (_, hex) = parse_message(&msg).unwrap();
        assert_eq!(
            open_at(To::Faderust, &key, hex, &mut 0, 1_000_000 + WINDOW_MS + 1),
            None
        );
    }

    #[test]
    fn the_direction_and_the_key_matter() {
        let key = key();
        let msg = message_at(To::Sender, "tok", &key, Cmd::Play, 5_000).unwrap();
        let (_, hex) = parse_message(&msg).unwrap();
        assert_eq!(open_at(To::Faderust, &key, hex, &mut 0, 5_000), None);
        assert_eq!(
            open_at(To::Sender, &key.map(|b| !b), hex, &mut 0, 5_000),
            None
        );
        assert_eq!(
            open_at(To::Sender, &key, hex, &mut 0, 5_000),
            Some(Cmd::Play)
        );
    }

    #[test]
    fn a_listen_announcement_goes_through_once() {
        let key = key();
        let msg = listen_message_at("tok", &key, 1_000_000).unwrap();
        let hex = msg.rsplit(' ').next().unwrap();
        let mut last = 0;
        assert!(open_listen_at(&key, hex, &mut last, 1_000_100));
        assert!(!open_listen_at(&key, hex, &mut last, 1_000_200));
        assert!(!open_listen_at(&key.map(|b| !b), hex, &mut 0, 1_000_100));
        assert!(!open_listen_at(
            &key,
            hex,
            &mut 0,
            1_000_000 + WINDOW_MS + 1
        ));
    }

    #[test]
    fn other_messages_are_not_media() {
        assert!(parse_message("FDR1 HELLO").is_none());
        assert!(parse_message("FDR1 MEDIA onlytoken").is_none());
    }
}
