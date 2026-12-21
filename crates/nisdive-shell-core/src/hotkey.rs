use nisdive_schema::{is_canonical_hotkey, CANONICAL_HOTKEY_KEYS};

/// Parse a user-typed chord into the canonical form the policy engine accepts.
pub fn parse_hotkey(input: &str) -> Result<String, String> {
    let mut saw_ctrl = false;
    let mut saw_alt = false;
    let mut saw_shift = false;
    let mut key: Option<String> = None;
    for part in input.trim().to_ascii_lowercase().split('+') {
        let part = part.trim();
        if part.is_empty() {
            return Err("The hotkey has an empty piece.".into());
        }
        match part {
            "ctrl" | "control" => saw_ctrl = true,
            "alt" | "option" => saw_alt = true,
            "shift" => saw_shift = true,
            "esc" | "escape" => {
                return Err("Escape is reserved for the kill switch and cannot be rebound.".into());
            }
            "super" | "meta" | "win" | "windows" => {
                return Err("The Windows key cannot be a NisDive hotkey.".into());
            }
            other => {
                if key.is_some() {
                    return Err("Use one key plus modifiers.".into());
                }
                if !CANONICAL_HOTKEY_KEYS.contains(&other) {
                    return Err(format!("Unsupported key '{other}'."));
                }
                key = Some(other.to_string());
            }
        }
    }
    if !saw_ctrl && !saw_alt && !saw_shift {
        return Err("Add at least one modifier: ctrl, alt, or shift.".into());
    }
    let Some(key) = key else {
        return Err("Missing the non-modifier key.".into());
    };
    let mut parts = Vec::new();
    if saw_ctrl {
        parts.push("ctrl");
    }
    if saw_alt {
        parts.push("alt");
    }
    if saw_shift {
        parts.push("shift");
    }
    parts.push(key.as_str());
    let canonical = parts.join("+");
    if !is_canonical_hotkey(&canonical) {
        return Err("That hotkey is not available.".into());
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::parse_hotkey;

    #[test]
    fn parser_emits_canonical_chords_and_reserves_escape() {
        assert_eq!(parse_hotkey("control+space").unwrap(), "ctrl+space");
        assert_eq!(parse_hotkey("alt+ctrl+K").unwrap(), "ctrl+alt+k");
        assert_eq!(parse_hotkey("shift+space").unwrap(), "shift+space");
        assert!(parse_hotkey("escape").unwrap_err().contains("kill switch"));
        assert!(parse_hotkey("ctrl+escape").is_err());
        assert!(parse_hotkey("space").is_err());
        assert!(parse_hotkey("win+space").is_err());
    }
}
