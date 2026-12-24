//! Native open/save dialogs (Windows). Elsewhere there are none and the
//! calls answer that they are not available.

use std::path::PathBuf;

/// Where to save a preset; `None` if the user cancelled.
#[cfg(windows)]
pub fn save_path(name: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::FileDialog::new()
        .set_title("Export preset")
        .set_file_name(format!("{name}.json"))
        .add_filter("Faderust preset", &["json"])
        .save_file())
}

/// The preset file to import; `None` if the user cancelled.
#[cfg(windows)]
pub fn open_path() -> Result<Option<PathBuf>, String> {
    Ok(rfd::FileDialog::new()
        .set_title("Import preset")
        .add_filter("Faderust preset", &["json"])
        .pick_file())
}

#[cfg(not(windows))]
pub fn save_path(_: &str) -> Result<Option<PathBuf>, String> {
    Err("File picker is only available on Windows".into())
}

#[cfg(not(windows))]
pub fn open_path() -> Result<Option<PathBuf>, String> {
    Err("File picker is only available on Windows".into())
}

/// WAV and MP3 files for the soundboard; empty if the user cancelled.
#[cfg(windows)]
pub fn sound_paths() -> Result<Vec<PathBuf>, String> {
    Ok(rfd::FileDialog::new()
        .set_title("Add sounds")
        .add_filter("WAV, MP3", &["wav", "mp3"])
        .pick_files()
        .unwrap_or_default())
}

#[cfg(not(windows))]
pub fn sound_paths() -> Result<Vec<PathBuf>, String> {
    Err("File picker is only available on Windows".into())
}

/// Where to save a recording; `None` if the user cancelled.
#[cfg(windows)]
pub fn record_save_path(
    label: &str,
    default_dir: &str,
    ext: &str,
    filter_name: &str,
) -> Result<Option<PathBuf>, String> {
    let safe: String = label
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut dlg = rfd::FileDialog::new()
        .set_title("Save recording")
        .set_file_name(format!("faderust-{safe}-{stamp}.{ext}"))
        .add_filter(filter_name, &[ext]);
    if !default_dir.is_empty() {
        let p = PathBuf::from(default_dir);
        if p.is_dir() {
            dlg = dlg.set_directory(p);
        }
    }
    Ok(dlg.save_file())
}

#[cfg(not(windows))]
pub fn record_save_path(_: &str, _: &str, _: &str, _: &str) -> Result<Option<PathBuf>, String> {
    Err("File picker is only available on Windows".into())
}

/// Folder where a multitrack recording session subfolder is created.
#[cfg(windows)]
pub fn record_folder_path(default_dir: &str) -> Result<Option<PathBuf>, String> {
    let mut dlg = rfd::FileDialog::new().set_title("Choose multitrack folder");
    if !default_dir.is_empty() {
        let p = PathBuf::from(default_dir);
        if p.is_dir() {
            dlg = dlg.set_directory(p);
        }
    }
    Ok(dlg.pick_folder())
}

#[cfg(not(windows))]
pub fn record_folder_path(_: &str) -> Result<Option<PathBuf>, String> {
    Err("File picker is only available on Windows".into())
}
