use std::path::{Path, PathBuf};

use nisdive_schema::LaneId;

pub struct PolicySpawn {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Arguments used to start the policy process. There is no listen address.
pub fn policy_spawn_plan(policyd: PathBuf, home: &Path, lane: LaneId) -> PolicySpawn {
    PolicySpawn {
        program: policyd,
        args: vec![
            "--home".into(),
            home.to_string_lossy().into_owned(),
            "--lane".into(),
            lane.as_str().into(),
        ],
    }
}

pub fn policyd_next_to(current_exe: &Path) -> PathBuf {
    let mut path = current_exe.to_path_buf();
    path.set_file_name(format!("nisdive-policyd{}", std::env::consts::EXE_SUFFIX));
    path
}
