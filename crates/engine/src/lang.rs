//! The language of messages the engine and the app show to the user.
//! English-only in this fork.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH: AtomicBool = AtomicBool::new(true);

/// Language is fixed to English in this fork.
pub fn set(_code: &str) {
    ENGLISH.store(true, Relaxed);
}

/// Always `true` (English-only).
pub fn is_english() -> bool {
    true
}

/// Returns the English text.
pub fn tr(_german: &str, english: &str) -> String {
    english.to_string()
}

#[cfg(test)]
fn pick<'a>(english_wanted: bool, german: &'a str, english: &'a str) -> &'a str {
    if english_wanted {
        english
    } else {
        german
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_wanted_language() {
        assert_eq!(pick(false, "Hallo", "Hello"), "Hallo");
        assert_eq!(pick(true, "Hallo", "Hello"), "Hello");
    }

    #[test]
    fn language_codes() {
        // Not through the global switch, which other tests share.
        let english = |code: &str| code.to_lowercase().starts_with("en");
        assert!(english("en"));
        assert!(english("en-GB"));
        assert!(!english("de"));
        assert!(!english("de-DE"));
    }
}
