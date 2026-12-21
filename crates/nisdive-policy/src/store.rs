use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::PolicyError;
use nisdive_schema::{LaneId, PrivacyMatchKind};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExtraRule {
    pub id: String,
    pub kind: PrivacyMatchKind,
    pub pattern: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneProfile {
    pub v: u8,
    pub lane: LaneId,
    pub extra_never_capture: Vec<ExtraRule>,
    pub commands_seen: u64,
    pub next_extra: u64,
}

pub fn ensure_lane_dir(home: &Path, lane: LaneId) -> Result<PathBuf, PolicyError> {
    let dir = home.join("lanes").join(lane.as_str());
    create_dir(&dir)?;
    Ok(dir)
}

pub fn load_profile(home: &Path, lane: LaneId) -> Result<LaneProfile, PolicyError> {
    let path = profile_path(home, lane);
    ensure_lane_dir(home, lane)?;
    if !path.exists() {
        return Ok(LaneProfile {
            v: 1,
            lane,
            extra_never_capture: Vec::new(),
            commands_seen: 0,
            next_extra: 1,
        });
    }
    let text = fs::read_to_string(&path)?;
    let profile: LaneProfile = serde_json::from_str(&text)
        .map_err(|_| PolicyError::Profile("the lane profile is not a NisDive profile".into()))?;
    if profile.v != 1 || profile.lane != lane {
        return Err(PolicyError::Profile(
            "the lane profile does not match its directory".into(),
        ));
    }
    Ok(profile)
}

pub fn save_profile(home: &Path, profile: &LaneProfile) -> Result<(), PolicyError> {
    let path = profile_path(home, profile.lane);
    ensure_lane_dir(home, profile.lane)?;
    let text = serde_json::to_string_pretty(profile)
        .map_err(|_| PolicyError::Profile("could not encode the lane profile".into()))?;
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

pub fn profile_path(home: &Path, lane: LaneId) -> PathBuf {
    home.join("lanes").join(lane.as_str()).join("profile.json")
}

fn create_dir(path: &Path) -> Result<(), PolicyError> {
    if path.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700).recursive(true);
        builder.create(path)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)?;
        Ok(())
    }
}
