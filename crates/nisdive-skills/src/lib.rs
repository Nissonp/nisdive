//! Saved multi-step workflows for one lane.
//!
//! A skill is a list of typed actions. Saving and running it does not call a
//! model. The policy process still gates every step.

#![forbid(unsafe_code)]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use nisdive_schema::{validate_action, DesktopAction, LaneId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub v: u8,
    pub name: String,
    pub steps: Vec<DesktopAction>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    actions: Vec<DesktopAction>,
}

pub fn parse_actions(json: &str) -> Result<Vec<DesktopAction>, String> {
    let value: Value =
        serde_json::from_str(json).map_err(|_| "That skill is not JSON".to_string())?;
    if let Some(object) = value.as_object() {
        for key in object.keys() {
            let folded = key.replace('_', "").to_ascii_lowercase();
            if matches!(
                folded.as_str(),
                "neverask" | "fallback" | "apikey" | "token"
            ) {
                return Err("A skill cannot skip approval or store a key".into());
            }
        }
    }
    let envelope: Envelope = serde_json::from_value(value)
        .map_err(|_| "A skill needs an actions list in the typed schema".to_string())?;
    validate_steps(&envelope.actions)?;
    Ok(envelope.actions)
}

pub fn validate_steps(steps: &[DesktopAction]) -> Result<(), String> {
    if steps.is_empty() || steps.len() > 32 {
        return Err("A skill needs 1 to 32 steps".into());
    }
    for step in steps {
        validate_action(step).map_err(|_| "A skill step is not in the typed schema".to_string())?;
        if is_shell(step) {
            return Err("NisDive has no shell action".into());
        }
    }
    Ok(())
}

pub fn name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    (1..=40).contains(&name.chars().count())
        && name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

pub fn list_skills(home: &Path, lane: LaneId) -> Result<Vec<String>, String> {
    let dir = skills_dir(home, lane);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|_| "Could not read skills".to_string())? {
        let entry = entry.map_err(|_| "Could not read skills".to_string())?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) {
            if name_ok(name) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    Ok(names)
}

pub fn save_skill(
    home: &Path,
    lane: LaneId,
    name: &str,
    steps: &[DesktopAction],
) -> Result<(), String> {
    if !name_ok(name) {
        return Err("That skill name is not usable".into());
    }
    validate_steps(steps)?;
    let dir = skills_dir(home, lane);
    fs::create_dir_all(&dir).map_err(|_| "Could not create the skill directory".to_string())?;
    let skill = Skill {
        v: 1,
        name: name.to_string(),
        steps: steps.to_vec(),
    };
    let text = serde_json::to_string_pretty(&skill)
        .map_err(|_| "Could not encode the skill".to_string())?;
    let path = dir.join(format!("{name}.json"));
    write_private(&path, text.as_bytes())
}

pub fn load_skill(home: &Path, lane: LaneId, name: &str) -> Result<Skill, String> {
    if !name_ok(name) {
        return Err("That skill name is not usable".into());
    }
    let path = skills_dir(home, lane).join(format!("{name}.json"));
    let text = fs::read_to_string(&path).map_err(|_| format!("No skill named {name}"))?;
    let skill: Skill =
        serde_json::from_str(&text).map_err(|_| "That skill file is not usable".to_string())?;
    if skill.v != 1 || skill.name != name {
        return Err("That skill file does not match its name".into());
    }
    validate_steps(&skill.steps)?;
    Ok(skill)
}

fn skills_dir(home: &Path, lane: LaneId) -> PathBuf {
    home.join("lanes").join(lane.as_str()).join("skills")
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Could not write the skill".to_string())?;
    file.write_all(bytes)
        .map_err(|_| "Could not write the skill".to_string())?;
    file.write_all(b"\n")
        .map_err(|_| "Could not write the skill".to_string())?;
    file.sync_all()
        .map_err(|_| "Could not write the skill".to_string())?;
    Ok(())
}

fn is_shell(action: &DesktopAction) -> bool {
    let DesktopAction::Open { target } = action else {
        return false;
    };
    let lowered = target.to_ascii_lowercase();
    let base = lowered.rsplit(['/', '\\']).next().unwrap_or(&lowered);
    let bare = base.strip_suffix(".exe").unwrap_or(base);
    matches!(
        bare,
        "cmd"
            | "powershell"
            | "pwsh"
            | "wt"
            | "windowsterminal"
            | "bash"
            | "wsl"
            | "conhost"
            | "mintty"
            | "wscript"
            | "cscript"
            | "mshta"
            | "regsvr32"
            | "rundll32"
            | "sh"
    ) || matches!(
        bare.rsplit('.').next().unwrap_or(""),
        "bat" | "cmd" | "ps1" | "vbs" | "scr" | "js" | "jse" | "wsf"
    )
}

#[cfg(test)]
mod tests {
    use super::{list_skills, load_skill, parse_actions, save_skill};
    use nisdive_schema::{DesktopAction, LaneId};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn home() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nisdive-skill-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn skills_stay_in_their_lane_and_reject_a_shell() {
        let dir = home();
        let steps = parse_actions(r#"{"actions":[{"kind":"wait","millis":10}]}"#).unwrap();
        save_skill(&dir, LaneId::Personal, "pause", &steps).unwrap();
        assert_eq!(
            list_skills(&dir, LaneId::Personal).unwrap(),
            vec!["pause".to_string()]
        );
        assert!(list_skills(&dir, LaneId::Work).unwrap().is_empty());
        assert_eq!(
            load_skill(&dir, LaneId::Personal, "pause")
                .unwrap()
                .steps
                .len(),
            1
        );
        let err = parse_actions(r#"{"actions":[{"kind":"open","target":"cmd.exe"}]}"#).unwrap_err();
        assert!(err.contains("shell"));
        let err = parse_actions(r#"{"actions":[{"kind":"wait","millis":10}],"never_ask":true}"#)
            .unwrap_err();
        assert!(err.contains("approval") || err.contains("schema") || err.contains("JSON"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_saved_wait_is_a_typed_action() {
        let steps = parse_actions(r#"{"actions":[{"kind":"wait","millis":10}]}"#).unwrap();
        assert!(matches!(steps[0], DesktopAction::Wait { millis: 10 }));
    }
}
