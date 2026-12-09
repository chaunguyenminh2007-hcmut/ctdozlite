//! Lock-free process-wide UI language flag for worker, tray, and OS notification layers.

use std::sync::atomic::{AtomicBool, Ordering};

static GLOBAL_ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(en: bool) {
    GLOBAL_ENGLISH.store(en, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    GLOBAL_ENGLISH.load(Ordering::Relaxed)
}

pub fn tr<'a>(vi: &'a str, en_text: &'a str) -> &'a str {
    tr_flag(is_english(), vi, en_text)
}

pub fn tr_flag<'a>(en: bool, vi: &'a str, en_text: &'a str) -> &'a str {
    if en {
        en_text
    } else {
        vi
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tr_flag_selects_requested_locale_deterministically() {
        assert_eq!(
            tr_flag(false, "Mở ctdozlite", "Open ctdozlite"),
            "Mở ctdozlite"
        );
        assert_eq!(
            tr_flag(true, "Mở ctdozlite", "Open ctdozlite"),
            "Open ctdozlite"
        );
    }
}
