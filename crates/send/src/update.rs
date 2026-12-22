//! Updates of faderust-send: looks at the latest release (or, when switched
//! on, the test build in the package `faderust-send-test`, as Faderust does),
//! downloads the Linux archive, checks its minisign signature against the key
//! of Faderust, replaces this program and starts it again.

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;

/// The release signing key, the same one Faderust checks its setup with.
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDg2QkYyMEVDMUZBNjkzNkEKUldScWs2WWY3Q0MvaHBVK25RbzlRMXBaUXN0NTJPVTcvTW5YTWt4aWNtOFRhdU1vT0pCU0N0R20K";
/// The same file the Faderust updater reads; its `sender` entry is ours.
const LATEST: &str = "https://github.com/Niklas970/faderust/releases/latest/download/latest.json";
/// Every build of main is pushed to this package (GitHub container registry)
/// under the tag "main"; a real release deletes the package again.
const REGISTRY: &str = "https://ghcr.io/v2/niklas970/faderust-send-test";
const TOKEN_URL: &str =
    "https://ghcr.io/token?service=ghcr.io&scope=repository:niklas970/faderust-send-test:pull";
const MANIFEST_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
const TEST_TAG: &str = "main";

/// A newer sender that can be installed.
#[derive(Debug, Clone)]
pub struct Update {
    /// "0.8.11", or the test build's name.
    pub version: String,
    files: Files,
}

/// Where the program and its signature come from.
#[derive(Debug, Clone)]
enum Files {
    /// The program of a release; the signature stands in `latest.json`.
    Release { url: String, signature: String },
    /// Blobs (by digest) of the test package.
    Package { archive: String, sig: String },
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
            "300",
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

/// Version, download and signature of the sender in a release's `latest.json`.
fn release_entry(json: &str) -> Result<(String, Option<(String, String)>), String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let version = v["version"].as_str().ok_or("keine Version gefunden")?;
    let entry = v["sender"]["url"]
        .as_str()
        .zip(v["sender"]["signature"].as_str())
        .map(|(u, s)| (u.to_string(), s.to_string()));
    Ok((version.to_string(), entry))
}

/// The newer build on offer, if any. Blocking: call it off the window thread.
pub fn check() -> Result<Option<Update>, String> {
    let (version, entry) = release_entry(&String::from_utf8_lossy(&fetch(LATEST)?))?;
    if newer(&version, env!("CARGO_PKG_VERSION")) {
        if let Some((url, signature)) = entry {
            return Ok(Some(Update {
                version,
                files: Files::Release { url, signature },
            }));
        }
    }
    if !test_channel() {
        return Ok(None);
    }
    // A test build that cannot be read is not an error: the release is the answer.
    Ok(check_package().unwrap_or(None))
}

/// An anonymous pull token of the (public) test package.
fn registry_token() -> Result<String, String> {
    let body = fetch(TOKEN_URL)?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    v["token"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "no registry token".to_string())
}

/// A GET on the registry with the token (blobs redirect, curl follows).
fn registry_get(token: &str, path: &str, manifest: bool) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-fsSL",
        "--max-time",
        "300",
        "-H",
        "User-Agent: faderust-send",
    ])
    .args(["-H", &format!("Authorization: Bearer {token}")]);
    if manifest {
        cmd.args(["-H", &format!("Accept: {MANIFEST_TYPE}")]);
    }
    let out = cmd
        .arg(format!("{REGISTRY}/{path}"))
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err("Abruf von ghcr.io fehlgeschlagen".into())
    }
}

/// What a test build's manifest says: its name, build id and file digests.
#[derive(Debug, PartialEq, Eq)]
struct Manifest {
    name: String,
    build: String,
    archive: String,
    sig: String,
}

fn parse_manifest(json: &str) -> Result<Manifest, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let layer = |suffix: &str| {
        v["layers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|l| {
                l["annotations"]["org.opencontainers.image.title"]
                    .as_str()
                    .is_some_and(|t| t.ends_with(suffix))
            })
            .and_then(|l| l["digest"].as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("test build without {suffix}"))
    };
    let note = |k: &str| v["annotations"][k].as_str().unwrap_or("").to_string();
    Ok(Manifest {
        name: note("name"),
        build: note("build"),
        archive: layer(".tar.gz")?,
        sig: layer(".tar.gz.sig")?,
    })
}

/// The test build of main, if it is not the one running.
fn check_package() -> Result<Option<Update>, String> {
    let token = registry_token()?;
    let json = registry_get(&token, &format!("manifests/{TEST_TAG}"), true)?;
    let m = parse_manifest(&String::from_utf8_lossy(&json))?;
    let same = !own_build().is_empty() && m.build == own_build();
    if m.name.is_empty() || same {
        return Ok(None);
    }
    Ok(Some(Update {
        version: m.name,
        files: Files::Package {
            archive: m.archive,
            sig: m.sig,
        },
    }))
}

/// Downloads, checks and installs the update. The program is replaced in
/// place and must then be started again.
pub fn install(update: &Update) -> Result<PathBuf, String> {
    let (download, sig_text) = match &update.files {
        Files::Release { url, signature } => (fetch(url)?, signature.clone().into_bytes()),
        Files::Package { archive, sig } => {
            let token = registry_token()?;
            (
                registry_get(&token, &format!("blobs/{archive}"), false)?,
                registry_get(&token, &format!("blobs/{sig}"), false)?,
            )
        }
    };
    verify(&download, &sig_text)?;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no folder for the program")?;
    // Same folder as the program, so the final rename stays on one disk.
    let work = dir.join(".faderust-send-update");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let new = work.join("faderust-send");
    // A release is the program itself, a test build a packed archive.
    if download.starts_with(&[0x1f, 0x8b]) {
        let file = work.join("archive.tar.gz");
        std::fs::write(&file, &download).map_err(|e| e.to_string())?;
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
        if !new.is_file() {
            return Err("im Archiv fehlt faderust-send".into());
        }
    } else {
        std::fs::write(&new, &download).map_err(|e| e.to_string())?;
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
    fn latest_json_names_the_sender() {
        let json = r#"{"version":"0.8.11","platforms":{},
            "sender":{"url":"https://x/faderust-send-linux-x86_64","signature":"c2ln"}}"#;
        let (version, entry) = release_entry(json).unwrap();
        assert_eq!(version, "0.8.11");
        assert_eq!(
            entry,
            Some(("https://x/faderust-send-linux-x86_64".into(), "c2ln".into()))
        );
        // An older release has no sender entry: nothing to install.
        assert_eq!(release_entry(r#"{"version":"0.8.10"}"#).unwrap().1, None);
    }

    #[test]
    fn a_test_manifest_names_build_and_files() {
        let json = r#"{"annotations":{"name":"0.8.10.3","build":"12-abc1234"},
            "layers":[
              {"digest":"sha256:aaa","annotations":{"org.opencontainers.image.title":"faderust-send-0.8.10.3-linux-x86_64.tar.gz"}},
              {"digest":"sha256:bbb","annotations":{"org.opencontainers.image.title":"faderust-send-0.8.10.3-linux-x86_64.tar.gz.sig"}}]}"#;
        let m = parse_manifest(json).unwrap();
        assert_eq!(m.name, "0.8.10.3");
        assert_eq!(m.build, "12-abc1234");
        assert_eq!(
            (m.archive.as_str(), m.sig.as_str()),
            ("sha256:aaa", "sha256:bbb")
        );
        assert!(parse_manifest("{}").is_err());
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
