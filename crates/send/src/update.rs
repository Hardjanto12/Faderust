//! Updates of faderust-send: looks at the latest release (or the rolling test
//! build), downloads the Linux archive, checks its minisign signature against
//! the key of Faderust, replaces this program and starts it again.

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;

/// The release signing key, the same one Faderust checks its setup with.
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDg2QkYyMEVDMUZBNjkzNkEKUldScWs2WWY3Q0MvaHBVK25RbzlRMXBaUXN0NTJPVTcvTW5YTWt4aWNtOFRhdU1vT0pCU0N0R20K";
const RELEASE_API: &str = "https://api.github.com/repos/Niklas970/faderust/releases/latest";
/// The rolling test build: one prerelease, replaced by every build of main.
const TEST_API: &str = "https://api.github.com/repos/Niklas970/faderust/releases/tags/send-test";
const ASSET: &str = "faderust-send-linux-x86_64.tar.gz";

/// A newer sender that can be installed.
#[derive(Debug, Clone)]
pub struct Update {
    /// "0.8.11", or the test build's name.
    pub version: String,
    url: String,
    sig_url: String,
}

/// Build id of this program, set by CI for test builds; empty otherwise.
fn own_build() -> &'static str {
    option_env!("FADERUST_SEND_BUILD").unwrap_or("")
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("faderust-send").join("update-test"))
}

/// Whether the user chose to get test builds too.
pub fn test_channel() -> bool {
    config_path().is_some_and(|p| p.exists())
}

pub fn set_test_channel(on: bool) -> Result<(), String> {
    let path = config_path().ok_or("no configuration folder")?;
    if on {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, b"1").map_err(|e| e.to_string())
    } else {
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Downloads a small text file with curl (present on every desktop Linux).
fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "60",
            "-H",
            "User-Agent: faderust-send",
            url,
        ])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let host = url.split('/').nth(2).unwrap_or("?");
        Err(format!("Abruf von {host} fehlgeschlagen"))
    }
}

/// Numbers of a version: "0.8.11" → [0, 8, 11].
fn numbers(v: &str) -> Vec<u64> {
    v.trim_start_matches('v')
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

fn newer(a: &str, b: &str) -> bool {
    numbers(a) > numbers(b)
}

fn asset_urls(json: &serde_json::Value) -> Option<(String, String)> {
    let assets = json.get("assets")?.as_array()?;
    let find = |name: &str| {
        assets
            .iter()
            .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))
            .and_then(|a| a.get("browser_download_url"))
            .and_then(|u| u.as_str())
            .map(str::to_string)
    };
    Some((find(ASSET)?, find(&format!("{ASSET}.sig"))?))
}

/// The newer build on offer, if any. Blocking: call it off the window thread.
pub fn check() -> Result<Option<Update>, String> {
    let stable = serde_json::from_slice::<serde_json::Value>(&fetch(RELEASE_API)?)
        .map_err(|e| e.to_string())?;
    let tag = stable
        .get("tag_name")
        .and_then(|t| t.as_str())
        .ok_or("keine Version gefunden")?
        .to_string();
    let version = tag.trim_start_matches('v').to_string();
    if newer(&version, env!("CARGO_PKG_VERSION")) {
        if let Some((url, sig_url)) = asset_urls(&stable) {
            return Ok(Some(Update {
                version,
                url,
                sig_url,
            }));
        }
    }
    if !test_channel() {
        return Ok(None);
    }
    let Ok(test) = fetch(TEST_API)
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).map_err(|e| e.to_string()))
    else {
        return Ok(None);
    };
    let name = test
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or_default()
        .to_string();
    // The name ends with the build id, which this program was built with.
    let same = !own_build().is_empty() && name.ends_with(own_build());
    if name.is_empty() || same {
        return Ok(None);
    }
    match asset_urls(&test) {
        Some((url, sig_url)) => Ok(Some(Update {
            version: name,
            url,
            sig_url,
        })),
        None => Ok(None),
    }
}

/// Downloads, checks and installs the update. The program is replaced in
/// place and must then be started again.
pub fn install(update: &Update) -> Result<PathBuf, String> {
    let archive = fetch(&update.url)?;
    let sig_text = fetch(&update.sig_url)?;
    verify(&archive, &sig_text)?;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no folder for the program")?;
    // Same folder as the program, so the final rename stays on one disk.
    let work = dir.join(".faderust-send-update");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let file = work.join("archive.tar.gz");
    std::fs::write(&file, &archive).map_err(|e| e.to_string())?;
    let status = Command::new("tar")
        .arg("xzf")
        .arg(&file)
        .arg("-C")
        .arg(&work)
        .status()
        .map_err(|e| format!("tar: {e}"))?;
    if !status.success() {
        return Err("Archiv kann nicht entpackt werden".into());
    }
    let new = work.join("faderust-send");
    if !new.is_file() {
        return Err("im Archiv fehlt faderust-send".into());
    }
    make_executable(&new)?;
    let staged = dir.join(".faderust-send.new");
    std::fs::rename(&new, &staged).map_err(|e| e.to_string())?;
    // Renaming over a running program is fine on Linux: the old copy keeps running.
    std::fs::rename(&staged, &exe).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(exe)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())
}

/// The sender is built for Linux; elsewhere there is nothing to set.
#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Checks the signature of `data` against the Faderust key.
fn verify(data: &[u8], sig_file: &[u8]) -> Result<(), String> {
    let key_text = base64::engine::general_purpose::STANDARD
        .decode(PUBKEY)
        .map_err(|e| e.to_string())?;
    let key = minisign_verify::PublicKey::decode(&String::from_utf8_lossy(&key_text))
        .map_err(|e| e.to_string())?;
    let sig_text = base64::engine::general_purpose::STANDARD
        .decode(String::from_utf8_lossy(sig_file).trim())
        .map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(&String::from_utf8_lossy(&sig_text))
        .map_err(|e| e.to_string())?;
    key.verify(data, &sig, true)
        .map_err(|e| format!("Signatur ungültig: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_numbers() {
        assert!(newer("0.8.11", "0.8.10"));
        assert!(!newer("0.8.10", "0.8.10"));
        assert!(!newer("0.8.9", "0.8.10"));
        assert!(newer("v1.0.0", "0.9.9"));
    }

    #[test]
    fn a_changed_archive_does_not_verify() {
        // Pre-hashed test vector of minisign-verify, file "test".
        let key = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let sig = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1633700835\tfile:test\tprehashed\nwLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==";
        let key_pub = minisign_verify::PublicKey::from_base64(key).unwrap();
        let sig_obj = minisign_verify::Signature::decode(sig).unwrap();
        assert!(key_pub.verify(b"test", &sig_obj, true).is_ok());
        assert!(key_pub.verify(b"tampered", &sig_obj, true).is_err());
    }
}
