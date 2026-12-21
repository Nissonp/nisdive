use std::fs;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use nisdive_schema::LaneId;

use crate::hotkey::parse_hotkey;
use crate::DEFAULT_HOTKEY;

pub const FORBIDDEN_SETTINGS: &[&str] = &[
    "never_ask",
    "neverask",
    "ask_mode",
    "auto_approve",
    "auto_approval",
    "skip_approval",
    "disable_approval",
    "disable_kill",
    "disable_kill_switch",
    "voice_approval",
    "voice_approve",
    "allow_shell",
    "enable_shell",
    "shell",
    "update_url",
    "auto_update",
    "check_updates",
    "telemetry",
    "analytics",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellConfig {
    pub v: u8,
    pub show_hotkey: String,
    pub active_lane: LaneId,
    /// Hands-free listening was on when NisDive last closed.
    #[serde(default)]
    pub hands_free: bool,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            v: 1,
            show_hotkey: DEFAULT_HOTKEY.into(),
            active_lane: LaneId::Personal,
            hands_free: false,
        }
    }
}

pub fn load_config(path: &Path) -> Result<ShellConfig, String> {
    if !path.exists() {
        return Ok(ShellConfig::default());
    }
    let text = fs::read_to_string(path).map_err(|err| format!("Could not read config: {err}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|_| {
        "NisDive config is not JSON. Approval and the kill switch cannot be turned off.".to_string()
    })?;
    reject_forbidden(&value)?;
    let config: ShellConfig = serde_json::from_value(value).map_err(|_| {
        "NisDive rejected the config. The file has a setting this version does not allow."
            .to_string()
    })?;
    if config.v != 1 {
        return Err("NisDive config version is not supported.".into());
    }
    let canonical = parse_hotkey(&config.show_hotkey)?;
    if canonical != config.show_hotkey {
        return Err("The show hotkey must be stored in canonical form, such as ctrl+space.".into());
    }
    Ok(config)
}

pub fn save_config(path: &Path, config: &ShellConfig) -> Result<(), String> {
    if config.v != 1 || parse_hotkey(&config.show_hotkey)? != config.show_hotkey {
        return Err("Refusing to save a config that is not canonical.".into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Could not create config directory: {err}"))?;
    }
    let text = serde_json::to_string_pretty(config)
        .map_err(|_| "Could not encode the NisDive config.".to_string())?;
    let mut file =
        fs::File::create(path).map_err(|err| format!("Could not write config: {err}"))?;
    file.write_all(text.as_bytes())
        .and_then(|_| file.write_all(b"\n"))
        .and_then(|_| file.sync_all())
        .map_err(|err| format!("Could not write config: {err}"))?;
    Ok(())
}

fn reject_forbidden(value: &Value) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let norm = key.to_ascii_lowercase().replace('-', "_");
                if FORBIDDEN_SETTINGS.contains(&norm.as_str()) {
                    return Err(format!(
                        "NisDive rejected the setting '{key}'. Approval and the kill switch cannot be turned off, and there is no updater."
                    ));
                }
                reject_forbidden(child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                reject_forbidden(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
