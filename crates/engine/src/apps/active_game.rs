//! Lightweight active game detector for Windows.
//!
//! Uses `GetForegroundWindow` + monitor bounds + common game install folders
//! and keeps a sticky reference while the game process stays alive so Alt-Tab
//! does not detach the game from its routing group or scene.

use std::sync::Mutex;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId};

use super::wasapi::exe_path;
use super::AppAudio;

const EXCLUDED_EXES: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "applicationframehost.exe",
    "systemsettings.exe",
    "lockapp.exe",
    "taskmgr.exe",
    "faderust.exe",
    "discord.exe",
    "discordptb.exe",
    "discordcanary.exe",
    "spotify.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "obs64.exe",
    "obs32.exe",
    "code.exe",
    "windowsterminal.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "teams.exe",
    "ms-teams.exe",
    "zoom.exe",
    "slack.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "epicgameslauncher.exe",
    "battle.net.exe",
    "vlc.exe",
    "mpv.exe",
];

const GAME_PATH_MARKERS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\gog games\\",
    "\\ubisoft\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\battle.net\\",
    "\\hoyoverse\\",
];

/// Returns true if `exe` is a shell, browser, chat, or productivity app that
/// should never be treated as a game even when maximized/fullscreen.
pub fn is_excluded_exe(exe: &str) -> bool {
    let lower = exe.to_ascii_lowercase();
    EXCLUDED_EXES.iter().any(|e| *e == lower)
}

/// Returns true if a full Windows executable path lives inside a common game library folder.
pub fn is_game_install_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    GAME_PATH_MARKERS.iter().any(|m| lower.contains(m))
}

/// Returns true if `window` covers at least the full `monitor` rectangle (fullscreen or borderless).
pub fn is_fullscreen_rect(window: RECT, monitor: RECT) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
        && (monitor.right - monitor.left) >= 640
        && (monitor.bottom - monitor.top) >= 480
}

#[derive(Default)]
struct StickyGame {
    exe: Option<String>,
}

impl StickyGame {
    fn update(&mut self, detected: Option<&str>, active_apps: &[AppAudio]) -> Option<String> {
        if let Some(exe) = detected {
            self.exe = Some(exe.to_ascii_lowercase());
            return self.exe.clone();
        }
        // Keep the last game attached while it still has a live audio session.
        if let Some(sticky) = &self.exe {
            let alive = active_apps
                .iter()
                .any(|a| a.exe.eq_ignore_ascii_case(sticky));
            if alive {
                return Some(sticky.clone());
            }
            self.exe = None;
        }
        None
    }
}

static STICKY: Mutex<StickyGame> = Mutex::new(StickyGame { exe: None });

/// Detects the currently active (or sticky Alt-Tabbed) game executable name,
/// if it has an active audio session in `active_apps`.
pub fn detect(active_apps: &[AppAudio]) -> Option<String> {
    let detected = foreground_game(active_apps);
    let mut sticky = STICKY.lock().unwrap_or_else(|e| e.into_inner());
    sticky.update(detected.as_deref(), active_apps)
}

fn foreground_game(active_apps: &[AppAudio]) -> Option<String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let path = exe_path(pid)?;
    let exe = path.rsplit('\\').next()?.to_string();
    if is_excluded_exe(&exe) {
        return None;
    }
    // Must currently have an audio session (or belong to a matching exe with one).
    if !active_apps.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) {
        return None;
    }
    if is_game_install_path(&path) || is_window_fullscreen(hwnd) {
        Some(exe.to_ascii_lowercase())
    } else {
        None
    }
}

fn is_window_fullscreen(hwnd: windows::Win32::Foundation::HWND) -> bool {
    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return false;
    }
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
    if monitor.0.is_null() {
        return false;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return false;
    }
    is_fullscreen_rect(win_rect, info.rcMonitor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(exe: &str) -> AppAudio {
        AppAudio {
            exe: exe.into(),
            path: None,
            name: exe.trim_end_matches(".exe").into(),
            pids: vec![123],
            device: None,
            volume: 1.0,
            muted: false,
        }
    }

    #[test]
    fn excludes_non_games() {
        assert!(is_excluded_exe("Discord.exe"));
        assert!(is_excluded_exe("chrome.exe"));
        assert!(is_excluded_exe("faderust.exe"));
        assert!(!is_excluded_exe("VALORANT-Win64-Shipping.exe"));
    }

    #[test]
    fn recognises_game_paths() {
        assert!(is_game_install_path(
            r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe"
        ));
        assert!(is_game_install_path(r"C:\Riot Games\VALORANT\live\VALORANT.exe"));
        assert!(!is_game_install_path(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
    }

    #[test]
    fn detects_fullscreen_rect() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(is_fullscreen_rect(mon, mon));
        let windowed = RECT { left: 100, top: 100, right: 1600, bottom: 900 };
        assert!(!is_fullscreen_rect(windowed, mon));
    }

    #[test]
    fn sticky_tracks_alt_tab_and_clears_on_exit() {
        let mut s = StickyGame::default();
        let cs2 = vec![app("cs2.exe")];
        assert_eq!(s.update(Some("cs2.exe"), &cs2).as_deref(), Some("cs2.exe"));
        // Alt-tabbed away: foreground detection is None, game still has audio.
        assert_eq!(s.update(None, &cs2).as_deref(), Some("cs2.exe"));
        // Game closed: clears sticky tracking.
        assert_eq!(s.update(None, &[]), None);
    }
}
