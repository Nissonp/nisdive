use global_hotkey::hotkey::{Code, HotKey, Modifiers};

/// Turn a canonical NisDive chord (`ctrl+alt+shift+k`) into an OS hotkey.
pub fn chord_to_hotkey(canonical: &str) -> Result<HotKey, String> {
    let mut modifiers = Modifiers::empty();
    let mut key = None;
    for part in canonical.split('+') {
        match part {
            "ctrl" => modifiers |= Modifiers::CONTROL,
            "alt" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            other => {
                if key.is_some() {
                    return Err(format!("NisDive cannot bind {canonical}."));
                }
                key = Some(code_for(other)?);
            }
        }
    }
    let Some(key) = key else {
        return Err(format!("NisDive cannot bind {canonical}."));
    };
    let mods = if modifiers.is_empty() {
        None
    } else {
        Some(modifiers)
    };
    Ok(HotKey::new(mods, key))
}

pub fn escape_hotkey() -> HotKey {
    HotKey::new(None, Code::Escape)
}

fn code_for(key: &str) -> Result<Code, String> {
    let code = match key {
        "a" => Code::KeyA,
        "b" => Code::KeyB,
        "c" => Code::KeyC,
        "d" => Code::KeyD,
        "e" => Code::KeyE,
        "f" => Code::KeyF,
        "g" => Code::KeyG,
        "h" => Code::KeyH,
        "i" => Code::KeyI,
        "j" => Code::KeyJ,
        "k" => Code::KeyK,
        "l" => Code::KeyL,
        "m" => Code::KeyM,
        "n" => Code::KeyN,
        "o" => Code::KeyO,
        "p" => Code::KeyP,
        "q" => Code::KeyQ,
        "r" => Code::KeyR,
        "s" => Code::KeyS,
        "t" => Code::KeyT,
        "u" => Code::KeyU,
        "v" => Code::KeyV,
        "w" => Code::KeyW,
        "x" => Code::KeyX,
        "y" => Code::KeyY,
        "z" => Code::KeyZ,
        "0" => Code::Digit0,
        "1" => Code::Digit1,
        "2" => Code::Digit2,
        "3" => Code::Digit3,
        "4" => Code::Digit4,
        "5" => Code::Digit5,
        "6" => Code::Digit6,
        "7" => Code::Digit7,
        "8" => Code::Digit8,
        "9" => Code::Digit9,
        "f1" => Code::F1,
        "f2" => Code::F2,
        "f3" => Code::F3,
        "f4" => Code::F4,
        "f5" => Code::F5,
        "f6" => Code::F6,
        "f7" => Code::F7,
        "f8" => Code::F8,
        "f9" => Code::F9,
        "f10" => Code::F10,
        "f11" => Code::F11,
        "f12" => Code::F12,
        "space" => Code::Space,
        "tab" => Code::Tab,
        "enter" => Code::Enter,
        _ => return Err(format!("NisDive cannot bind the key {key}.")),
    };
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::chord_to_hotkey;
    use global_hotkey::hotkey::{Code, Modifiers};

    #[test]
    fn default_chord_is_ctrl_space() {
        let hotkey = chord_to_hotkey("ctrl+space").unwrap();
        assert_eq!(hotkey.key, Code::Space);
        assert!(hotkey.mods.contains(Modifiers::CONTROL));
        assert!(!hotkey.mods.contains(Modifiers::ALT));
    }

    #[test]
    fn escape_is_not_a_show_chord() {
        assert!(chord_to_hotkey("escape").is_err());
        assert!(chord_to_hotkey("ctrl+escape").is_err());
    }
}
