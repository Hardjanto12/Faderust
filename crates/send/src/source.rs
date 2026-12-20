//! What the sender sends: the sound of this computer. Windows reads an output
//! device in loopback (cpal). Linux asks PulseAudio / PipeWire for the monitor
//! of an output (`pactl` lists them, `parec` records one), because cpal's ALSA
//! backend does not show those monitors.

use std::io::Read;
use std::net::UdpSocket;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use faderust_engine::net::secure;
use faderust_engine::net::{encode, MAX_PACKET_FRAMES};

pub(crate) fn device_name(d: &Device) -> String {
    d.description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "?".into())
}

/// How a source is recorded.
pub(crate) enum Kind {
    /// A cpal device; `loopback` reads an output device (Windows).
    Cpal { device: Device, loopback: bool },
    /// The monitor of a PulseAudio / PipeWire output, recorded with `parec`.
    Pulse { monitor: String },
}

/// One entry of the list the window and `--list` show.
pub(crate) struct Source {
    pub label: String,
    pub kind: Kind,
}

/// The outputs of the sound server with their monitors: (description,
/// monitor source name, is the default). Empty when `pactl` is not there.
fn pulse_monitors() -> Vec<(String, String, bool)> {
    let run = |args: &[&str]| {
        Command::new("pactl")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    let default = run(&["get-default-sink"])
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let Some(json) = run(&["-f", "json", "list", "sinks"]) else {
        return Vec::new();
    };
    parse_sinks(&json, &default)
}

/// Reads the output of `pactl -f json list sinks`.
fn parse_sinks(json: &str, default: &str) -> Vec<(String, String, bool)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String, bool)> = value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|sink| {
                    let name = sink.get("name")?.as_str()?;
                    let monitor = sink
                        .get("monitor_source")
                        .and_then(|m| m.as_str())
                        .map_or_else(|| format!("{name}.monitor"), str::to_string);
                    let text = sink
                        .get("description")
                        .and_then(|d| d.as_str())
                        .unwrap_or(name)
                        .to_string();
                    Some((text, monitor, name == default))
                })
                .collect()
        })
        .unwrap_or_default();
    // The default output first, the rest as the server lists them.
    out.sort_by_key(|(_, _, is_default)| !*is_default);
    out
}

/// The list the window and `--list` show: only the computer's own sound.
pub(crate) fn sources(host: &cpal::Host) -> Vec<Source> {
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Ok(outputs) = host.output_devices() {
            let default = host.default_output_device().map(|d| device_name(&d));
            let mut list: Vec<Source> = outputs
                .map(|d| Source {
                    label: format!("Computer-Audio: {}", device_name(&d)),
                    kind: Kind::Cpal {
                        device: d,
                        loopback: true,
                    },
                })
                .collect();
            // The default output first.
            list.sort_by_key(|s| {
                !default
                    .as_deref()
                    .is_some_and(|n| s.label == format!("Computer-Audio: {n}"))
            });
            out.extend(list);
        }
        return out;
    }
    for (text, monitor, _) in pulse_monitors() {
        out.push(Source {
            label: format!("Computer-Audio: {text}"),
            kind: Kind::Pulse { monitor },
        });
    }
    if out.is_empty() {
        // No sound server tools: the monitors that ALSA shows, if any.
        if let Ok(inputs) = host.input_devices() {
            for d in inputs {
                let name = device_name(&d);
                if name.to_lowercase().contains("monitor") {
                    out.push(Source {
                        label: format!("Computer-Audio: {name}"),
                        kind: Kind::Cpal {
                            device: d,
                            loopback: false,
                        },
                    });
                }
            }
        }
    }
    out
}

/// The source with this label (exact), else one whose label contains `wanted`
/// (for `--device`), else the first one, which is the default output.
pub(crate) fn pick(host: &cpal::Host, wanted: Option<&str>) -> Result<Source, String> {
    let mut all = sources(host);
    if all.is_empty() {
        return Err("no computer audio device found (see --list)".to_string());
    }
    let pos = match wanted {
        None => Some(0),
        Some(w) => all.iter().position(|s| s.label == w).or_else(|| {
            let part = w.to_lowercase();
            all.iter()
                .position(|s| s.label.to_lowercase().contains(&part))
        }),
    };
    match pos {
        Some(i) => Ok(all.swap_remove(i)),
        None => Err(format!(
            "no source matches \"{}\" (see --list)",
            wanted.unwrap_or_default()
        )),
    }
}

/// Keeps what the device delivers until a packet is full, then sends it.
pub(crate) struct Packer {
    socket: UdpSocket,
    key: [u8; 32],
    name: String,
    rate: u32,
    channels: usize,
    pending: Vec<i16>,
    counter: u32,
    /// The loudest sample since the window last looked (0..=32768).
    level: Arc<AtomicU32>,
}

impl Packer {
    fn push(&mut self, samples: &[i16]) {
        if let Some(peak) = samples.iter().map(|s| u32::from(s.unsigned_abs())).max() {
            self.level.fetch_max(peak, Relaxed);
        }
        self.pending.extend_from_slice(samples);
        let size = MAX_PACKET_FRAMES * self.channels;
        while self.pending.len() >= size {
            if let Some(p) = encode(
                &self.name,
                self.counter,
                self.rate,
                self.channels,
                &self.pending[..size],
            ) {
                // Sealed with the pairing's key; a lost packet is a gap, not retried.
                if let Some(sealed) = secure::seal_packet(&self.key, &p) {
                    let _ = self.socket.send(&sealed);
                }
            }
            self.counter = self.counter.wrapping_add(1);
            self.pending.drain(..size);
        }
    }
}

/// A running capture. Dropping it stops the sound and ends the recorder.
pub(crate) struct Running {
    _stream: Option<cpal::Stream>,
    child: Option<Arc<Mutex<Child>>>,
    level: Arc<AtomicU32>,
}

impl Running {
    /// The loudest sample since the last call, 0.0..=1.0.
    pub fn take_level(&self) -> f32 {
        self.level.swap(0, Relaxed) as f32 / 32768.0
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = &self.child {
            if let Ok(mut c) = child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

fn start_cpal<T>(
    device: &Device,
    config: StreamConfig,
    mut packer: Packer,
    errors: mpsc::Sender<String>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    i16: FromSample<T>,
{
    let device_channels = config.channels as usize;
    let sent = packer.channels;
    let mut scratch: Vec<i16> = Vec::new();
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                scratch.clear();
                // Mono stays mono, everything else is cut to the first two channels.
                for frame in data.chunks_exact(device_channels) {
                    scratch.extend(frame[..sent].iter().map(|s| i16::from_sample(*s)));
                }
                packer.push(&scratch);
            },
            move |e: cpal::Error| {
                let _ = errors.send(e.to_string());
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// Records a monitor with `parec` (48 kHz, 16 bit, stereo) and feeds `packer`.
fn start_pulse(
    monitor: &str,
    mut packer: Packer,
    errors: mpsc::Sender<String>,
) -> Result<Arc<Mutex<Child>>, String> {
    let mut child = Command::new("parec")
        .args([
            "--device",
            monitor,
            "--raw",
            "--format=s16le",
            "--rate=48000",
            "--channels=2",
            "--latency-msec=20",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("parec (PulseAudio/PipeWire) startet nicht: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("parec: no output")?;
    let child = Arc::new(Mutex::new(child));
    let watched = Arc::clone(&child);
    std::thread::Builder::new()
        .name("faderust-send-parec".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            let mut samples: Vec<i16> = Vec::with_capacity(2048);
            // A byte left over when a read ends in the middle of a sample.
            let mut odd: Option<u8> = None;
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        samples.clear();
                        let mut bytes = buf[..n].iter().copied();
                        if let Some(low) = odd.take() {
                            if let Some(high) = bytes.next() {
                                samples.push(i16::from_le_bytes([low, high]));
                            }
                        }
                        let rest: Vec<u8> = bytes.collect();
                        let mut pairs = rest.chunks_exact(2);
                        samples.extend(pairs.by_ref().map(|p| i16::from_le_bytes([p[0], p[1]])));
                        odd = pairs.remainder().first().copied();
                        packer.push(&samples);
                    }
                }
            }
            // Killed by a drop: the receiver is gone, nobody listens.
            let ended = watched
                .lock()
                .ok()
                .and_then(|mut c| c.try_wait().ok().flatten());
            let _ = errors.send(match ended {
                Some(status) if !status.success() => {
                    "Die Aufnahme (parec) wurde beendet. Gibt es den Ausgang noch?".into()
                }
                _ => String::new(),
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(child)
}

/// Starts sending `source` to `addr` under the stream name `token`. It runs
/// until the returned value is dropped; errors come back on the receiver.
pub(crate) fn open(
    source: &Source,
    addr: std::net::SocketAddr,
    token: String,
    key_hex: String,
) -> Result<(Running, mpsc::Receiver<String>), String> {
    let key: [u8; 32] = secure::from_hex(&key_hex)
        .and_then(|k| k.try_into().ok())
        .ok_or("the saved pairing has no valid key: pair again")?;
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket.connect(addr).map_err(|e| e.to_string())?;
    let level = Arc::new(AtomicU32::new(0));
    let (tx, rx) = mpsc::channel();
    let packer = |rate: u32, channels: usize| Packer {
        socket: socket.try_clone().expect("socket clones"),
        key,
        name: token.clone(),
        rate,
        channels,
        pending: Vec::new(),
        counter: 0,
        level: Arc::clone(&level),
    };
    match &source.kind {
        Kind::Pulse { monitor } => {
            let child = start_pulse(monitor, packer(48_000, 2), tx)?;
            Ok((
                Running {
                    _stream: None,
                    child: Some(child),
                    level,
                },
                rx,
            ))
        }
        Kind::Cpal { device, loopback } => {
            // Computer sound is read from an output device in loopback (Windows).
            let supported = if *loopback {
                device.default_output_config()
            } else {
                device.default_input_config()
            }
            .map_err(|e| e.to_string())?;
            let rate = supported.sample_rate();
            let device_channels = supported.channels();
            let channels = usize::from(device_channels.min(2));
            let config = StreamConfig {
                channels: device_channels,
                sample_rate: rate,
                buffer_size: cpal::BufferSize::Default,
            };
            if encode("", 0, rate, channels, &vec![0; channels]).is_none() {
                return Err(format!("the sample rate {rate} Hz has no VBAN index"));
            }
            let p = packer(rate, channels);
            let stream = match supported.sample_format() {
                SampleFormat::F32 => start_cpal::<f32>(device, config, p, tx),
                SampleFormat::I16 => start_cpal::<i16>(device, config, p, tx),
                SampleFormat::I32 => start_cpal::<i32>(device, config, p, tx),
                SampleFormat::U16 => start_cpal::<u16>(device, config, p, tx),
                other => Err(format!("unsupported sample format {other:?}")),
            }?;
            stream.play().map_err(|e| e.to_string())?;
            Ok((
                Running {
                    _stream: Some(stream),
                    child: None,
                    level,
                },
                rx,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinks_come_with_their_monitors_default_first() {
        let json = r#"[
            {"name":"alsa_output.hdmi","description":"HDMI","monitor_source":"alsa_output.hdmi.monitor"},
            {"name":"alsa_output.usb","description":"USB Headset"}
        ]"#;
        let list = parse_sinks(json, "alsa_output.usb");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].0, "USB Headset");
        assert_eq!(list[0].1, "alsa_output.usb.monitor");
        assert!(list[0].2);
        assert_eq!(list[1].1, "alsa_output.hdmi.monitor");
    }

    #[test]
    fn garbage_gives_no_sinks() {
        assert!(parse_sinks("not json", "").is_empty());
        assert!(parse_sinks("{}", "").is_empty());
    }
}
