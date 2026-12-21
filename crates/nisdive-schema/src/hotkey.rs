/// Keys allowed as the non-modifier half of the show-bar hotkey.
/// Escape is intentionally absent: it is the kill switch.
pub const CANONICAL_HOTKEY_KEYS: &[&str] = &[
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "f1",
    "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "space", "tab", "enter",
];

/// Accept only the canonical chord produced by the shell parser.
///
/// Order is `ctrl`, then `alt`, then `shift`, then one key. At least one
/// modifier is required. Escape and the Windows key never pass.
pub fn is_canonical_hotkey(value: &str) -> bool {
    let parts: Vec<&str> = value.split('+').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return false;
    }
    if parts.iter().any(|part| part.is_empty()) {
        return false;
    }
    let key = parts[parts.len() - 1];
    if !CANONICAL_HOTKEY_KEYS.contains(&key) {
        return false;
    }
    let mods = &parts[..parts.len() - 1];
    const ORDER: &[&str] = &["ctrl", "alt", "shift"];
    // Next modifier must sit strictly later in ctrl, alt, shift.
    let mut cursor = 0usize;
    for modifier in mods {
        let Some(idx) = ORDER.iter().position(|name| name == modifier) else {
            return false;
        };
        if idx < cursor {
            return false;
        }
        cursor = idx + 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::is_canonical_hotkey;

    #[test]
    fn canonical_hotkey_grammar() {
        assert!(is_canonical_hotkey("ctrl+space"));
        assert!(is_canonical_hotkey("ctrl+alt+space"));
        assert!(is_canonical_hotkey("alt+shift+k"));
        assert!(is_canonical_hotkey("ctrl+alt+shift+f5"));
        assert!(!is_canonical_hotkey("control+space"));
        assert!(!is_canonical_hotkey("alt+ctrl+space"));
        assert!(!is_canonical_hotkey("space"));
        assert!(!is_canonical_hotkey("ctrl+escape"));
        assert!(!is_canonical_hotkey("ctrl+esc"));
        assert!(!is_canonical_hotkey("ctrl+super"));
        assert!(!is_canonical_hotkey("ctrl+win"));
        assert!(!is_canonical_hotkey("shift+ctrl+space"));
        assert!(!is_canonical_hotkey("ctrl+ctrl+space"));
        assert!(!is_canonical_hotkey("ctrl+password"));
    }
}
