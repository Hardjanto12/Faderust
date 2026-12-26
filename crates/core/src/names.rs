//! Names of Faderust's own virtual cables ("Speakers (Faderust Music)",
//! "Speakers (Faderust Cable 2)") and how to pair the two ends of a cable.
//! Mirrors the matching in the GUI.

/// Which Faderust USB cable a device name belongs to ("faderust music",
/// "faderust cable 2", …), lowercase, if any.
pub fn own_cable(name: &str) -> Option<String> {
    let n = name.to_lowercase();
    let start = n.rfind("(faderust ")?;
    let end = n[start..].find(')')? + start;
    Some(n[start + 1..end].to_string())
}

/// Original-case product name inside `(...)` for a Faderust virtual cable.
pub fn own_cable_original(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    let pat = b"(faderust ";
    let start = (0..bytes.len().checked_sub(pat.len())? + 1)
        .rev()
        .find(|&i| bytes[i..i + pat.len()].eq_ignore_ascii_case(pat))?;
    let end = name[start..].find(')')? + start;
    name.get(start + 1..end)
}

/// One of Faderust's own virtual cables, by name.
pub fn is_cable(name: &str) -> bool {
    own_cable(name).is_some()
}

/// The recording end of the cable that `output` plays into, searched in
/// `recordings` (empty when there is none).
pub fn cable_counterpart(output: &str, recordings: &[String]) -> String {
    if let Some(own) = own_cable(output) {
        return recordings
            .iter()
            .find(|d| own_cable(d).as_deref() == Some(own.as_str()))
            .cloned()
            .unwrap_or_default();
    }
    // Search the original text: an index into a lowercased copy may not fit it.
    let found = output.char_indices().find(|&(i, _)| {
        output
            .get(i..i + 5)
            .is_some_and(|w| w.eq_ignore_ascii_case("input"))
    });
    match found {
        Some((i, _)) => {
            let word = if output[i..].starts_with('I') {
                "Output"
            } else {
                "output"
            };
            format!("{}{}{}", &output[..i], word, &output[i + 5..])
        }
        None => output.to_string(),
    }
}

/// "Speakers (Faderust Music)" reads as "Faderust Music (Playback)":
/// the cable's name first, then which end it is. Other devices keep their name.
pub fn device_label(name: &str) -> String {
    let Some(cable_name) = own_cable_original(name) else {
        return name.to_string();
    };
    // Lowercasing can change the byte length: index the lowercased copy.
    let lower = name.to_lowercase();
    let head = lower[..lower.rfind("(faderust ").unwrap_or(0)]
        .trim()
        .to_string();
    let starts = |words: &[&str]| words.iter().any(|w| head.starts_with(w));
    if starts(&[
        "speakers",
        "lautsprecher",
        "headphones",
        "kopfhörer",
        "line",
        "digital",
        "playback",
    ]) {
        format!("{cable_name} (Playback)")
    } else if starts(&["microphone", "mikrofon", "recording"]) {
        format!("{cable_name} (Recording)")
    } else {
        cable_name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_unicode_names_do_not_panic() {
        // "İ" grows by a byte when lowercased.
        assert!(!device_label("İİ Speakers (Faderust Cable 2)").is_empty());
        assert_eq!(
            cable_counterpart("İ Cable Input", &[]),
            "İ Cable Output".to_string()
        );
    }

    #[test]
    fn cable_names_pair_up() {
        assert_eq!(
            own_cable("Speakers (Faderust Cable 2)").as_deref(),
            Some("faderust cable 2")
        );
        assert_eq!(
            own_cable("Speakers (Faderust Music)").as_deref(),
            Some("faderust music")
        );
        assert!(!is_cable("Realtek Audio"));
        let rec = vec![
            "Microphone (Faderust Cable 2)".to_string(),
            "Microphone (Faderust Music)".to_string(),
        ];
        assert_eq!(
            cable_counterpart("Lautsprecher (Faderust Cable 2)", &rec),
            rec[0]
        );
        assert_eq!(
            cable_counterpart("Speakers (Faderust Music)", &rec),
            rec[1]
        );
        assert_eq!(
            cable_counterpart("CABLE Input (VB-Audio)", &[]),
            "CABLE Output (VB-Audio)"
        );
    }

    #[test]
    fn labels_name_the_cable_and_its_end() {
        assert_eq!(
            device_label("Speakers (Faderust Cable)"),
            "Faderust Cable (Playback)"
        );
        assert_eq!(
            device_label("Microphone (Faderust Cable 3)"),
            "Faderust Cable 3 (Recording)"
        );
        assert_eq!(
            device_label("Speakers (Faderust Music)"),
            "Faderust Music (Playback)"
        );
        assert_eq!(
            device_label("Microphone (Faderust Game)"),
            "Faderust Game (Recording)"
        );
        assert_eq!(device_label("Realtek"), "Realtek");
    }
}
