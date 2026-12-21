#![cfg_attr(not(windows), allow(dead_code))]
//! Pausing what is playing (video, music) while an update restarts Faderust,
//! and playing it again afterwards. Uses the Windows media session list, so
//! only sessions that are playing are touched, and only those get resumed.

use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::Mutex;

use faderust_core::net::media::Cmd;

/// Pausing that long ago is too old to resume (the user moved on).
const RESUME_WITHIN_SECS: u64 = 15 * 60;
/// How long the resume waits for the players to show up again.
const RESUME_WAIT_SECS: u64 = 25;

fn file(dir: &Path) -> PathBuf {
    dir.join("media-resume.json")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Pauses every playing media session and remembers them for [`resume`].
/// Returns how many were paused.
#[cfg(windows)]
pub fn pause_playing(dir: &Path) -> usize {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    init();
    let Ok(manager) = manager() else {
        return 0;
    };
    let Ok(sessions) = manager.GetSessions() else {
        return 0;
    };
    let mut ids = Vec::new();
    for session in sessions {
        let playing = session
            .GetPlaybackInfo()
            .and_then(|i| i.PlaybackStatus())
            .is_ok_and(|s| s == Status::Playing);
        if !playing {
            continue;
        }
        let id = session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if session
            .TryPauseAsync()
            .and_then(|r| r.join())
            .unwrap_or(false)
            && !id.is_empty()
        {
            ids.push(id);
        }
    }
    if !ids.is_empty() {
        let _ = std::fs::write(
            file(dir),
            serde_json::json!({ "at": now(), "ids": ids }).to_string(),
        );
    }
    ids.len()
}

/// Plays again what [`pause_playing`] paused before the last restart.
/// Waits a little for the players; does nothing without a fresh note.
#[cfg(windows)]
pub fn resume(dir: &Path) {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    let path = file(dir);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let note: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    if now().saturating_sub(note["at"].as_u64().unwrap_or(0)) > RESUME_WITHIN_SECS {
        return;
    }
    let mut want: Vec<String> = note["ids"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    init();
    for _ in 0..RESUME_WAIT_SECS {
        if want.is_empty() {
            return;
        }
        if let Ok(sessions) = manager().and_then(|m| m.GetSessions()) {
            for session in sessions {
                let Ok(id) = session.SourceAppUserModelId().map(|s| s.to_string()) else {
                    continue;
                };
                let Some(at) = want.iter().position(|w| *w == id) else {
                    continue;
                };
                let paused = session
                    .GetPlaybackInfo()
                    .and_then(|i| i.PlaybackStatus())
                    .is_ok_and(|s| s == Status::Paused);
                if paused
                    && session
                        .TryPlayAsync()
                        .and_then(|r| r.join())
                        .unwrap_or(false)
                {
                    want.remove(at);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// The players a command from the network sender paused (by app id), so the
/// next "play" resumes exactly those.
#[cfg(windows)]
static REMOTE_PAUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A pause / play / toggle request from a paired sender on another computer.
#[cfg(windows)]
pub fn command(cmd: Cmd) {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    init();
    let Ok(sessions) = manager().and_then(|m| m.GetSessions()) else {
        return;
    };
    let status = |session: &windows::Media::Control::GlobalSystemMediaTransportControlsSession| {
        session
            .GetPlaybackInfo()
            .and_then(|i| i.PlaybackStatus())
            .ok()
    };
    let id_of = |session: &windows::Media::Control::GlobalSystemMediaTransportControlsSession| {
        session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default()
    };
    let any_playing = sessions
        .into_iter()
        .any(|session| status(&session) == Some(Status::Playing));
    let pause = match cmd {
        Cmd::Pause => true,
        Cmd::Play => false,
        Cmd::Toggle => any_playing,
    };
    let Ok(sessions) = manager().and_then(|m| m.GetSessions()) else {
        return;
    };
    let mut paused = REMOTE_PAUSED.lock().unwrap_or_else(|e| e.into_inner());
    for session in sessions {
        let id = id_of(&session);
        if pause {
            if status(&session) == Some(Status::Playing)
                && session
                    .TryPauseAsync()
                    .and_then(|r| r.join())
                    .unwrap_or(false)
                && !id.is_empty()
                && !paused.contains(&id)
            {
                paused.push(id);
            }
        } else if let Some(at) = paused.iter().position(|p| *p == id) {
            if status(&session) == Some(Status::Paused)
                && session
                    .TryPlayAsync()
                    .and_then(|r| r.join())
                    .unwrap_or(false)
            {
                paused.remove(at);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn command(_cmd: Cmd) {}

/// The media session manager, waiting for the asynchronous request.
#[cfg(windows)]
fn manager(
) -> windows::core::Result<windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager>
{
    windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?
        .join()
}

/// The Windows Runtime wants COM on the calling thread; an error only means
/// it is there already.
#[cfg(windows)]
fn init() {
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
}

#[cfg(not(windows))]
pub fn pause_playing(_dir: &Path) -> usize {
    0
}

#[cfg(not(windows))]
pub fn resume(_dir: &Path) {}
