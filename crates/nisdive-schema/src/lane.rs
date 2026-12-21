use serde::{Deserialize, Serialize};

/// One isolated NisDive profile.
///
/// The string form is the directory name under `lanes/`. It is an enum so a
/// request cannot name `../` or any other folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaneId {
    Default,
    Work,
    Personal,
    Projects,
}

impl LaneId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Work => "work",
            Self::Personal => "personal",
            Self::Projects => "projects",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "default" => Some(Self::Default),
            "work" => Some(Self::Work),
            "personal" => Some(Self::Personal),
            "projects" => Some(Self::Projects),
            _ => None,
        }
    }

    pub fn all() -> [LaneId; 4] {
        [Self::Default, Self::Work, Self::Personal, Self::Projects]
    }
}

impl std::fmt::Display for LaneId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::LaneId;

    #[test]
    fn only_four_lanes_parse() {
        for lane in LaneId::all() {
            assert_eq!(LaneId::parse(lane.as_str()), Some(lane));
            let json = serde_json::to_string(&lane).unwrap();
            assert_eq!(json, format!("\"{}\"", lane.as_str()));
            let back: LaneId = serde_json::from_str(&json).unwrap();
            assert_eq!(back, lane);
        }
        assert_eq!(LaneId::parse("WORK"), Some(LaneId::Work));
        assert_eq!(LaneId::parse("unknown"), None);
        assert_eq!(LaneId::parse("../personal"), None);
        assert_eq!(LaneId::parse("personal/../../etc"), None);
        assert_eq!(LaneId::parse(""), None);
    }
}
