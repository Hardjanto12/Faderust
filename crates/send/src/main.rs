//! `faderust-send`: sends a microphone (or any input device) over the network
//! to Faderust on another computer, as VBAN (UDP, 16 bit).
//!
//! faderust-send --list
//! faderust-send [--device NAME]            (finds Faderust, asks for the code once)
//! faderust-send --to 192.168.1.20 [--pair 123456]

use std::net::{IpAddr, ToSocketAddrs};
use std::process::ExitCode;

use faderust_engine::net::PORT;

mod gui;
mod link;
mod media;
mod source;
/// The very file Faderust draws with, so both windows look the same.
#[path = "../../gui/src/style.rs"]
#[allow(dead_code)]
mod style;
mod update;

use source::{open, pick, sources};

const USAGE: &str = "faderust-send: sends an input device to Faderust on another computer (VBAN)

  faderust-send --list
  faderust-send [--device NAME] [--pair CODE] [--to HOST[:PORT]]

The first time: in Faderust choose Devices > Network > Start pairing, then run
faderust-send and enter the code it shows (or give it with --pair). Faderust is
found on the network by itself; --to is only needed when it is not found.

  --device  part of the input device's name (default: the default input)
  --pair    the pairing code (asked for when needed)
  --to      address of the computer that runs Faderust (port 6980 by default)
  --list    show the input devices";

struct Args {
    to: Option<String>,
    device: Option<String>,
    pair: Option<String>,
    list: bool,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut out = Args {
        to: None,
        device: None,
        pair: None,
        list: false,
    };
    let mut args = args;
    while let Some(a) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{what} needs a value"));
        match a.as_str() {
            "--list" => out.list = true,
            "--to" => out.to = Some(value("--to")?),
            "--device" => out.device = Some(value("--device")?),
            "--pair" => out.pair = Some(value("--pair")?),
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(out)
}

pub(crate) fn connect(args: &Args) -> Result<(std::net::SocketAddr, String, String), String> {
    let given: Option<(IpAddr, u16)> = match &args.to {
        None => None,
        Some(to) => {
            let split = to
                .rsplit_once(':')
                .and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h, p)));
            let (host, port) = split.unwrap_or((to.as_str(), PORT));
            let addr = (host, port)
                .to_socket_addrs()
                .map_err(|e| format!("{to}: {e}"))?
                .next()
                .ok_or_else(|| format!("{to}: no address"))?;
            Some((addr.ip(), addr.port()))
        }
    };
    let found = link::search(given.map(|(ip, _)| ip))?;
    let saved = link::saved();
    let pc = found
        .iter()
        .find(|f| saved.iter().any(|(c, _, _)| *c == f.name))
        .or_else(|| found.first())
        .cloned();
    let Some(pc) = pc else {
        return Err(match given {
            Some((ip, _)) => format!(
                "{ip}: Faderust does not answer. Is the network input added in Faderust?"
            ),
            None => "Faderust was not found on the network. Is the network input added in Faderust? (--to <address> tries one address)".into(),
        });
    };
    let port = given.map_or(PORT, |(_, p)| p);
    let (token, key) = match saved.iter().find(|(c, _, _)| *c == pc.name) {
        Some((_, t, k)) if args.pair.is_none() => (t.clone(), k.clone()),
        _ => {
            let code = match &args.pair {
                Some(c) => c.clone(),
                None => link::ask_code(&pc.name)?,
            };
            let (token, key) = link::pair(pc.ip, &pc.name, &code, &link::own_name())?;
            link::save(&pc.name, &token, &key)?;
            println!("Paired with \"{}\".", pc.name);
            (token, key)
        }
    };
    Ok((std::net::SocketAddr::new(pc.ip, port), token, key))
}

fn run() -> Result<(), String> {
    let args = parse_args(std::env::args().skip(1))?;
    let host = cpal::default_host();
    if args.list {
        for s in sources(&host) {
            println!("{}", s.label);
        }
        return Ok(());
    }
    // Where the sound goes, and under which stream name (the pairing token).
    let (addr, token, key) = connect(&args)?;
    let source = pick(&host, args.device.as_deref())?;
    // Faderust can pause and resume what plays here while the sound runs.
    let _listener = faderust_engine::net::secure::from_hex(&key)
        .and_then(|k| k.try_into().ok())
        .and_then(|k| media::Listener::start(addr.ip(), token.clone(), k).ok());
    let (stream, errors) = open(&source, addr, token, key)?;
    println!(
        "Sending \"{}\" to {addr}. Press Ctrl+C to stop.",
        source.label
    );
    // The stream runs on its own thread; here only its errors are waited for.
    match errors.recv() {
        Ok(e) => Err(e),
        Err(_) => {
            drop(stream);
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    // Without options the window opens; with options it is the command line.
    if std::env::args().len() <= 1 {
        return match gui::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("faderust-send: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if e.is_empty() {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            eprintln!("faderust-send: {e}\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn options_are_read() {
        let a = parse_args(args(&[
            "--to", "10.0.0.2", "--device", "usb", "--pair", "123456",
        ]))
        .unwrap();
        assert_eq!(a.to.as_deref(), Some("10.0.0.2"));
        assert_eq!(a.device.as_deref(), Some("usb"));
        assert_eq!(a.pair.as_deref(), Some("123456"));
        assert!(parse_args(args(&["--list"])).unwrap().list);
    }

    #[test]
    fn wrong_options_are_refused() {
        assert!(parse_args(args(&["--nope"])).is_err());
        assert!(parse_args(args(&["--to"])).is_err());
        // --help comes back as the empty error that prints the usage.
        assert_eq!(parse_args(args(&["--help"])).err().as_deref(), Some(""));
    }
}
