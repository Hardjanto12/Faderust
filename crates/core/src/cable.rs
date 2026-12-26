//! Faderust's own virtual cable: a USB sound card served over USB/IP by
//! [`faderust_usbcable`], so no audio driver of ours is needed. Windows
//! attaches it through usbip-win2 (BSD-2, signed by Microsoft), which a
//! one-time setup installs (without an entry of its own in Windows' app list)
//! together with scheduled tasks that attach the cables without asking for
//! administrator rights again. Faderust can remove it all again.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use faderust_usbcable::device::{CableSpec, MAX_CABLES};
use faderust_usbcable::server::{Server, Stopper, DEFAULT_PORT};
use serde::Serialize;

use crate::log;

/// Name of the scheduled task that attaches cable `cable` (counted from 0).
#[cfg_attr(not(windows), allow(dead_code))]
fn task_name(cable: usize) -> String {
    match cable {
        0 => "Faderust Cable".to_string(),
        n => format!("Faderust Cable {}", n + 1),
    }
}

/// How long a look at the scheduled tasks stays valid.
const INSTALLED_FOR: Duration = Duration::from_secs(30);
/// How often the watcher attaches a cable that is not attached.
const REATTACH_EVERY: Duration = Duration::from_secs(10);

/// The server's stopper and the number of cables it offers.
static RUNNING: Mutex<Option<(Stopper, usize)>> = Mutex::new(None);
/// Last answer of [`installed`]: when, for how many cables, and the result.
static INSTALLED: Mutex<Option<(Instant, usize, bool)>> = Mutex::new(None);
/// Number of the server run that is current; a watcher of an older one ends.
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Only Windows can attach the cable.
    pub supported: bool,
    /// usbip-win2 and the attach task are installed.
    pub installed: bool,
    /// The cable's server is running.
    pub running: bool,
    /// Number of cables on offer (while running, else the configured one).
    pub count: usize,
    /// For each cable: a host is attached to it.
    pub attached: Vec<bool>,
    /// Active UAC2 sample rate (Hz) selected by Windows for each cable.
    pub rates: Vec<u32>,
}

/// Number of cables from the configuration, kept within the limits.
pub fn clamp_count(count: u8) -> usize {
    (count as usize).clamp(1, MAX_CABLES)
}

pub fn status(configured: u8) -> Status {
    let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let count = running
        .as_ref()
        .map_or(clamp_count(configured), |(_, n)| *n);
    Status {
        supported: cfg!(windows),
        installed: installed(count),
        running: running.is_some(),
        count,
        attached: (0..count)
            .map(|i| running.as_ref().is_some_and(|(s, _)| s.attached(i)))
            .collect(),
        rates: (0..count)
            .map(|i| {
                running
                    .as_ref()
                    .and_then(|(s, _)| s.active_rate(i))
                    .unwrap_or(faderust_usbcable::device::DEFAULT_RATE)
            })
            .collect(),
    }
}

/// Binds the server's port; a server that was stopped a moment ago may
/// still hold it.
fn bind_specs(specs: Vec<CableSpec>) -> Result<Server, String> {
    let mut last = None;
    for _ in 0..10 {
        match Server::bind_specs(DEFAULT_PORT, specs.clone()) {
            Ok(server) => return Ok(server),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "{} {DEFAULT_PORT}: {}",
        faderust_engine::lang::tr("Port belegt:", "Port in use:"),
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

/// How often the cables' gaps are looked at.
const GAP_REPORT_EVERY: Duration = Duration::from_secs(30);

/// A 32-bit PCM peak in dBFS, "-" when silent.
fn peak_db(peak: u32) -> String {
    if peak == 0 {
        return "-".to_string();
    }
    format!("{:.1} dB", 20.0 * (peak as f64 / (1u64 << 31) as f64).log10())
}

/// Writes a line for every cable that carried sound (or gaps) since the last
/// look: the loudest sample going in and coming out, gaps in the sound (the
/// wire ran dry) and dropped audio (it overflowed), until the server is
/// replaced. Gaps and drops are what a call hears as crackling, a peak near
/// 0 dB as distortion. Only while the debug mode is on.
fn report_gaps(generation: u64, rings: &[std::sync::Arc<faderust_usbcable::ring::Ring>]) {
    let mut seen = vec![(0u64, 0u64, 0u64); rings.len()];
    while GENERATION.load(Ordering::SeqCst) == generation {
        std::thread::sleep(GAP_REPORT_EVERY);
        for (cable, (ring, last)) in rings.iter().zip(&mut seen).enumerate() {
            let now = (
                ring.written.load(Ordering::Relaxed),
                ring.underruns.load(Ordering::Relaxed),
                ring.dropped.load(Ordering::Relaxed),
            );
            let (peak_in, peak_out) = ring.take_peaks();
            // Without sound written there is nothing to run dry.
            let flowing = now.0 != last.0;
            let broken = now.1 != last.1 || now.2 != last.2;
            // Silence on both sides is not worth a line.
            if log::debug() && flowing && (broken || peak_in > 0 || peak_out > 0) {
                log::write(&format!(
                    "USB-Kabel {}: Spitze ein {}, aus {}, {} Lücken, {} Bytes verworfen (letzte {} s)",
                    cable + 1,
                    peak_db(peak_in),
                    peak_db(peak_out),
                    now.1 - last.1,
                    now.2 - last.2,
                    GAP_REPORT_EVERY.as_secs()
                ));
            }
            *last = now;
        }
    }
}

/// Starts the server for `count` legacy cables unless it runs.
pub fn start(count: usize) -> Result<(), String> {
    let count = count.clamp(1, MAX_CABLES);
    let specs = (0..count).map(CableSpec::legacy).collect();
    start_specs(specs)
}

/// Starts the server for custom [`CableSpec`] entries unless it runs.
pub fn start_specs(mut specs: Vec<CableSpec>) -> Result<(), String> {
    if specs.is_empty() {
        specs.push(CableSpec::legacy(0));
    }
    specs.truncate(MAX_CABLES);
    let count = specs.len();
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if running.is_some() {
        return Ok(());
    }
    let server = bind_specs(specs)?;
    let stopper = server.stopper();
    let rings: Vec<_> = (0..count).map(|cable| server.ring(cable)).collect();
    *running = Some((stopper.clone(), count));
    log::write(&format!("USB-Kabel gestartet ({count})"));
    std::thread::Builder::new()
        .name("faderust-usbcable".into())
        .spawn(move || {
            if let Err(e) = server.run() {
                log::write(&format!("USB-Kabel beendet: {e}"));
            }
        })
        .map_err(|e| e.to_string())?;
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::Builder::new()
        .name("faderust-usbcable-stats".into())
        .spawn(move || report_gaps(generation, &rings))
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("faderust-usbcable-attach".into())
        .spawn(move || {
            // Attaches now, and again whenever the host dropped a cable
            // (sleep, a restart of the audio service).
            while GENERATION.load(Ordering::SeqCst) == generation {
                if installed(count) {
                    for cable in 0..count {
                        if !stopper.attached(cable) {
                            attach(cable);
                        }
                    }
                }
                std::thread::sleep(REATTACH_EVERY);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let stopper = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((stopper, _)) = stopper {
        stopper.stop();
        log::write("USB-Kabel gestoppt");
    }
}

#[cfg(windows)]
mod sys {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    use super::{task_name, MAX_CABLES};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub fn usbip() -> PathBuf {
        PathBuf::from(
            std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into()),
        )
        .join("USBip")
        .join("usbip.exe")
    }

    fn hidden(program: &str) -> Command {
        let mut c = Command::new(program);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    }

    /// usbip-win2's entry in Windows' app list is still shown, i.e. it was
    /// installed before Faderust started hiding it. Running the setup again
    /// marks it as a system component.
    fn entry_visible() -> bool {
        const ROOTS: [&str; 2] = [
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ];
        ROOTS.iter().any(|root| {
            let Ok(found) = hidden("reg")
                .args(["query", root, "/s", "/f", "USBip", "/d"])
                .output()
            else {
                return false;
            };
            let found = String::from_utf8_lossy(&found.stdout);
            let mut keys: Vec<&str> = found
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with("HKEY_"))
                .collect();
            keys.dedup();
            keys.into_iter().any(|key| {
                !hidden("reg")
                    .args(["query", key, "/v", "SystemComponent"])
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
        })
    }

    /// usbip-win2 is installed and the tasks of the first `count` cables exist.
    pub fn installed(count: usize) -> bool {
        usbip().exists()
            && !entry_visible()
            && (0..count.min(MAX_CABLES)).all(|i| {
                hidden("schtasks")
                    .args(["/query", "/tn", &task_name(i)])
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
    }

    pub fn attach(cable: usize) {
        let _ = hidden("schtasks")
            .args(["/run", "/tn", &task_name(cable)])
            .output();
    }

    /// Powershell file that installs usbip-win2 and registers the task.
    /// Runs elevated; writes what went wrong to `result.txt` next to it.
    const SCRIPT: &str = include_str!("cable-setup.ps1");

    pub fn run_script(action: &str) -> Result<(), String> {
        let dir = std::env::temp_dir().join("faderust-cable-setup");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let script = dir.join("setup.ps1");
        // Windows PowerShell 5 reads a file without a UTF-8 BOM as ANSI, but a
        // double BOM causes PowerShell to treat line 1's `#` as a command name.
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(SCRIPT.trim_start_matches('\u{FEFF}').as_bytes());
        std::fs::write(&script, bytes).map_err(|e| e.to_string())?;
        let user = format!(
            "{}\\{}",
            std::env::var("USERDOMAIN").unwrap_or_default(),
            std::env::var("USERNAME").unwrap_or_default()
        );
        let quote = |s: &str| s.replace('\'', "''");
        let command = format!(
            "$p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden \
             -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','\"{}\"','\"{}\"','{}','{}'; \
             exit $p.ExitCode",
            quote(&script.to_string_lossy()),
            quote(&user),
            MAX_CABLES,
            quote(action)
        );
        let output = hidden("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &command])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        let why = std::fs::read_to_string(dir.join("result.txt")).unwrap_or_default();
        Err(if !why.trim().is_empty() {
            why.trim().to_string()
        } else {
            // Declining the administrator prompt or an early PowerShell failure ends up here.
            let stderr = String::from_utf8_lossy(&output.stderr);
            let msg = stderr.trim();
            if msg.is_empty() {
                format!(
                    "Setup failed (exit code {})",
                    output.status.code().unwrap_or(-1)
                )
            } else {
                msg.to_string()
            }
        })
    }
}

#[cfg(not(windows))]
mod sys {
    pub fn installed(_count: usize) -> bool {
        false
    }
    pub fn attach(_cable: usize) {}
    pub fn run_script(_action: &str) -> Result<(), String> {
        Err(faderust_engine::lang::tr(
            "Das USB-Kabel gibt es nur unter Windows.",
            "The USB cable is only available on Windows.",
        ))
    }
}

/// Whether the cables can be attached: usbip-win2 and the tasks are there.
/// Looked at every 30 s at most, since it starts a process per cable.
fn installed(count: usize) -> bool {
    let mut last = INSTALLED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, n, answer)) = *last {
        if n == count && at.elapsed() < INSTALLED_FOR {
            return answer;
        }
    }
    let answer = sys::installed(count);
    *last = Some((Instant::now(), count, answer));
    answer
}

fn attach(cable: usize) {
    sys::attach(cable);
}

/// Installs usbip-win2 and the attach task (one administrator prompt).
/// Blocks until the setup is done.
pub fn setup() -> Result<(), String> {
    log::write("USB-Kabel: Einrichtung gestartet");
    let result = sys::run_script("install");
    // The tasks are new: look again at once.
    *INSTALLED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    match &result {
        Ok(()) => log::write("USB-Kabel: Einrichtung fertig"),
        Err(e) => log::write(&format!("USB-Kabel: Einrichtung fehlgeschlagen: {e}")),
    }
    result
}

/// Removes usbip-win2 and installs it again with the attach tasks, all with
/// one administrator prompt. For a cable Windows stopped using (after an
/// update, say).
pub fn repair() -> Result<(), String> {
    log::write("USB-Kabel: Reparatur gestartet");
    let result = sys::run_script("repair");
    *INSTALLED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    match &result {
        Ok(()) => log::write("USB-Kabel: Reparatur fertig"),
        Err(e) => log::write(&format!("USB-Kabel: Reparatur fehlgeschlagen: {e}")),
    }
    result
}

/// Waits until every cable of the running server is attached, at most
/// `timeout`.
pub fn wait_attached(timeout: Duration) -> bool {
    let started = Instant::now();
    loop {
        let all = {
            let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
            running
                .as_ref()
                .is_some_and(|(s, n)| (0..*n).all(|i| s.attached(i)))
        };
        if all {
            return true;
        }
        if started.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Removes usbip-win2 and the attach tasks (one administrator prompt).
pub fn remove() -> Result<(), String> {
    log::write("USB-Kabel: Entfernen gestartet");
    let result = sys::run_script("remove");
    *INSTALLED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    match &result {
        Ok(()) => log::write("USB-Kabel: entfernt"),
        Err(e) => log::write(&format!("USB-Kabel: Entfernen fehlgeschlagen: {e}")),
    }
    result
}
