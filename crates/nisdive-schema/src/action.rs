use serde::{Deserialize, Serialize};

/// The only desktop actions NisDive will ever accept from a planner.
///
/// Fourteen kinds, fixed. A shell, file-delete tool, or updater cannot be
/// represented. Deleting, paying, and sending are ordinary clicks or keys
/// that the policy engine classifies and gates.
pub const ACTION_KINDS: [&str; 14] = [
    "open",
    "move",
    "click",
    "double_click",
    "right_click",
    "scroll",
    "press",
    "type",
    "label",
    "box",
    "line",
    "copy_region",
    "record",
    "wait",
];

const PRESS_MODIFIERS: &[&str] = &["ctrl", "shift", "alt"];
const PRESS_KEYS: &[&str] = &[
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "space",
    "enter",
    "tab",
    "escape",
    "backspace",
    "delete",
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "pageup",
    "pagedown",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "ctrl",
    "shift",
    "alt",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesktopAction {
    Open {
        target: String,
    },
    Move {
        x: i32,
        y: i32,
    },
    Click {
        x: i32,
        y: i32,
    },
    DoubleClick {
        x: i32,
        y: i32,
    },
    RightClick {
        x: i32,
        y: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Press {
        keys: Vec<String>,
    },
    Type {
        text: String,
    },
    Label {
        x: i32,
        y: i32,
        text: String,
    },
    Box {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Line {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    CopyRegion {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Record {
        seconds: u32,
    },
    Wait {
        millis: u32,
    },
}

impl DesktopAction {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Open { .. } => "open",
            Self::Move { .. } => "move",
            Self::Click { .. } => "click",
            Self::DoubleClick { .. } => "double_click",
            Self::RightClick { .. } => "right_click",
            Self::Scroll { .. } => "scroll",
            Self::Press { .. } => "press",
            Self::Type { .. } => "type",
            Self::Label { .. } => "label",
            Self::Box { .. } => "box",
            Self::Line { .. } => "line",
            Self::CopyRegion { .. } => "copy_region",
            Self::Record { .. } => "record",
            Self::Wait { .. } => "wait",
        }
    }

    pub fn is_capture(&self) -> bool {
        matches!(self, Self::CopyRegion { .. } | Self::Record { .. })
    }

    pub fn is_click_like(&self) -> bool {
        matches!(
            self,
            Self::Click { .. } | Self::DoubleClick { .. } | Self::RightClick { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionError {
    pub reason: &'static str,
}

pub fn validate_action(action: &DesktopAction) -> Result<(), ActionError> {
    match action {
        DesktopAction::Open { target } => validate_open_target(target),
        DesktopAction::Move { x, y } => coord(*x, *y),
        DesktopAction::Click { x, y }
        | DesktopAction::DoubleClick { x, y }
        | DesktopAction::RightClick { x, y } => coord(*x, *y),
        DesktopAction::Scroll { x, y, dx, dy } => {
            coord(*x, *y)?;
            if *dx == 0 && *dy == 0 {
                return Err(ActionError {
                    reason: "invalid_action",
                });
            }
            if *dx < -1000 || *dx > 1000 || *dy < -1000 || *dy > 1000 {
                return Err(ActionError {
                    reason: "invalid_action",
                });
            }
            Ok(())
        }
        DesktopAction::Press { keys } => validate_press(keys),
        DesktopAction::Type { text } => {
            let count = text.chars().count();
            if count == 0 || count > 5000 || text.chars().any(|c| c == '\0') {
                return Err(ActionError {
                    reason: "invalid_action",
                });
            }
            Ok(())
        }
        DesktopAction::Label { x, y, text } => {
            coord(*x, *y)?;
            let count = text.chars().count();
            if count == 0 || count > 80 || text.chars().any(|c| c == '\0' || c == '\n' || c == '\r')
            {
                return Err(ActionError {
                    reason: "invalid_action",
                });
            }
            Ok(())
        }
        DesktopAction::Box {
            x,
            y,
            width,
            height,
        } => {
            coord(*x, *y)?;
            box_size(*width, *height)
        }
        DesktopAction::Line { x1, y1, x2, y2 } => {
            coord(*x1, *y1)?;
            coord(*x2, *y2)
        }
        DesktopAction::CopyRegion {
            x,
            y,
            width,
            height,
        } => {
            coord(*x, *y)?;
            box_size(*width, *height)
        }
        DesktopAction::Record { seconds } => {
            if (1..=15).contains(seconds) {
                Ok(())
            } else {
                Err(ActionError {
                    reason: "invalid_action",
                })
            }
        }
        DesktopAction::Wait { millis } => {
            if *millis <= 10_000 {
                Ok(())
            } else {
                Err(ActionError {
                    reason: "invalid_action",
                })
            }
        }
    }
}

fn validate_open_target(target: &str) -> Result<(), ActionError> {
    if let Some(rest) = target
        .strip_prefix("https://")
        .or_else(|| target.strip_prefix("http://"))
    {
        return validate_http_target(rest);
    }
    if target.is_empty() || target.len() > 80 {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    let Some(first) = target.chars().next() else {
        return Err(ActionError {
            reason: "invalid_action",
        });
    };
    if !first.is_ascii_alphanumeric() {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    if !target
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    if target.contains("..") {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    Ok(())
}

fn validate_http_target(rest: &str) -> Result<(), ActionError> {
    if rest.is_empty() || rest.len() > 180 {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty()
        || host.contains('@')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    if !rest.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '.' | '-' | '_' | ':' | '/' | '?' | '=' | '&' | '%' | '#' | '~')
    }) {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    Ok(())
}

fn validate_press(keys: &[String]) -> Result<(), ActionError> {
    if keys.is_empty() || keys.len() > 3 {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    let mut non_mod = 0;
    for key in keys {
        let lowered = key.to_ascii_lowercase();
        if !PRESS_KEYS.contains(&lowered.as_str()) {
            return Err(ActionError {
                reason: "invalid_action",
            });
        }
        if !PRESS_MODIFIERS.contains(&lowered.as_str()) {
            non_mod += 1;
        }
    }
    if non_mod > 1 {
        return Err(ActionError {
            reason: "invalid_action",
        });
    }
    Ok(())
}

fn coord(x: i32, y: i32) -> Result<(), ActionError> {
    if (-32_000..=32_000).contains(&x) && (-32_000..=32_000).contains(&y) {
        Ok(())
    } else {
        Err(ActionError {
            reason: "invalid_action",
        })
    }
}

fn box_size(width: u32, height: u32) -> Result<(), ActionError> {
    if (1..=16_000).contains(&width) && (1..=16_000).contains(&height) {
        Ok(())
    } else {
        Err(ActionError {
            reason: "invalid_action",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{validate_action, DesktopAction, ACTION_KINDS};

    #[test]
    fn fourteen_kinds_round_trip_and_shell_does_not() {
        let samples = [
            r#"{"kind":"open","target":"notepad.exe"}"#,
            r#"{"kind":"move","x":1,"y":2}"#,
            r#"{"kind":"click","x":3,"y":4}"#,
            r#"{"kind":"double_click","x":5,"y":6}"#,
            r#"{"kind":"right_click","x":7,"y":8}"#,
            r#"{"kind":"scroll","x":1,"y":1,"dx":0,"dy":-2}"#,
            r#"{"kind":"press","keys":["ctrl","c"]}"#,
            r#"{"kind":"type","text":"hello"}"#,
            r#"{"kind":"label","x":1,"y":1,"text":"here"}"#,
            r#"{"kind":"box","x":1,"y":1,"width":8,"height":8}"#,
            r#"{"kind":"line","x1":0,"y1":0,"x2":4,"y2":4}"#,
            r#"{"kind":"copy_region","x":0,"y":0,"width":4,"height":4}"#,
            r#"{"kind":"record","seconds":3}"#,
            r#"{"kind":"wait","millis":100}"#,
        ];
        assert_eq!(samples.len(), ACTION_KINDS.len());
        let mut names = Vec::new();
        for sample in samples {
            let action: DesktopAction = serde_json::from_str(sample).unwrap();
            validate_action(&action).unwrap();
            names.push(action.kind_name());
            let encoded = serde_json::to_string(&action).unwrap();
            let again: DesktopAction = serde_json::from_str(&encoded).unwrap();
            assert_eq!(again, action);
        }
        assert_eq!(names, ACTION_KINDS);
        let shell = serde_json::from_str::<DesktopAction>(r#"{"kind":"shell","command":"calc"}"#);
        assert!(shell.is_err());
        let exec = serde_json::from_str::<DesktopAction>(r#"{"kind":"exec","cmd":"whoami"}"#);
        assert!(exec.is_err());
    }

    #[test]
    fn extra_fields_and_unsafe_shapes_are_rejected() {
        assert!(serde_json::from_str::<DesktopAction>(
            r#"{"kind":"click","x":1,"y":2,"never_ask":true}"#
        )
        .is_err());
        assert!(serde_json::from_str::<DesktopAction>(
            r#"{"kind":"open","target":"notepad.exe","args":["/c","calc"]}"#
        )
        .is_err());
        assert!(serde_json::from_str::<DesktopAction>(
            r#"{"kind":"record","seconds":3,"audio":true}"#
        )
        .is_err());
        assert!(validate_action(&DesktopAction::Open {
            target: "cmd.exe /c calc".into()
        })
        .is_err());
        assert!(validate_action(&DesktopAction::Open {
            target: "javascript:alert(1)".into()
        })
        .is_err());
        assert!(validate_action(&DesktopAction::Open {
            target: "https://user:pass@example.com/".into()
        })
        .is_err());
        validate_action(&DesktopAction::Open {
            target: "https://example.com/docs".into(),
        })
        .unwrap();
        assert!(validate_action(&DesktopAction::Open {
            target: "scripts\\run.bat".into()
        })
        .is_err());
        assert!(validate_action(&DesktopAction::Press {
            keys: vec!["super".into()]
        })
        .is_err());
        assert!(validate_action(&DesktopAction::Press {
            keys: vec!["win".into()]
        })
        .is_err());
        assert!(validate_action(&DesktopAction::Type {
            text: "x".repeat(5001)
        })
        .is_err());
        assert!(validate_action(&DesktopAction::Record { seconds: 16 }).is_err());
        assert!(validate_action(&DesktopAction::Record { seconds: 0 }).is_err());
        assert!(validate_action(&DesktopAction::Wait { millis: 10_001 }).is_err());
        // A bare shell name is still a well-formed open. Policy denies it later.
        validate_action(&DesktopAction::Open {
            target: "cmd.exe".into(),
        })
        .unwrap();
    }
}
