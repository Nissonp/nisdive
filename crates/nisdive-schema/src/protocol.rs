use serde::{Deserialize, Serialize};

use crate::action::DesktopAction;
use crate::lane::LaneId;
use crate::text::bounded_label;

/// How a human may confirm a hard action.
///
/// There is one origin on purpose. Voice, a model, and a "never ask" flag
/// are not values this enum can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationOrigin {
    PhysicalKeyboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandTag {
    Help,
    Status,
    Privacy,
    Stop,
    Kill,
    Lane,
    Hotkey,
    Drill,
    Audit,
    Quit,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskName {
    Low,
    Standard,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum DispatchReport {
    Deferred { reason: String },
    Performed,
    /// The executor refused at the last moment, after a live re-check.
    Aborted { reason: String },
}

/// What the policy process is allowed to know about the focused window.
///
/// `target_named` defaults to false. A click with no accessible name is
/// treated as unreadable and needs a physical confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionContext {
    pub foreground_process: String,
    pub window_title: String,
    pub control_name: String,
    #[serde(default)]
    pub target_named: bool,
}

impl ActionContext {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.foreground_process.trim().is_empty() {
            return Err("invalid_action");
        }
        if !bounded_label(&self.foreground_process, 260)
            || !bounded_label(&self.window_title, 300)
            || !bounded_label(&self.control_name, 200)
        {
            return Err("invalid_action");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PolicyRequest {
    Status {
        id: String,
        lane: LaneId,
    },
    Privacy {
        id: String,
        lane: LaneId,
    },
    SwitchLane {
        id: String,
        lane: LaneId,
        target: LaneId,
    },
    Kill {
        id: String,
        lane: LaneId,
    },
    Propose {
        id: String,
        lane: LaneId,
        epoch: u64,
        action: DesktopAction,
        context: ActionContext,
    },
    Confirm {
        id: String,
        lane: LaneId,
        challenge_id: String,
        token: String,
        origin: ConfirmationOrigin,
    },
    PrivacyAdd {
        id: String,
        lane: LaneId,
        kind: crate::PrivacyMatchKind,
        pattern: String,
    },
    PrivacyRemove {
        id: String,
        lane: LaneId,
        rule_id: String,
    },
    NoteCommand {
        id: String,
        lane: LaneId,
        tag: CommandTag,
        #[serde(default)]
        chord: Option<String>,
    },
    AuditCheck {
        id: String,
        lane: LaneId,
    },
}

impl PolicyRequest {
    pub fn id(&self) -> &str {
        match self {
            Self::Status { id, .. }
            | Self::Privacy { id, .. }
            | Self::SwitchLane { id, .. }
            | Self::Kill { id, .. }
            | Self::Propose { id, .. }
            | Self::Confirm { id, .. }
            | Self::PrivacyAdd { id, .. }
            | Self::PrivacyRemove { id, .. }
            | Self::NoteCommand { id, .. }
            | Self::AuditCheck { id, .. } => id,
        }
    }

    pub fn lane(&self) -> LaneId {
        match self {
            Self::Status { lane, .. }
            | Self::Privacy { lane, .. }
            | Self::SwitchLane { lane, .. }
            | Self::Kill { lane, .. }
            | Self::Propose { lane, .. }
            | Self::Confirm { lane, .. }
            | Self::PrivacyAdd { lane, .. }
            | Self::PrivacyRemove { lane, .. }
            | Self::NoteCommand { lane, .. }
            | Self::AuditCheck { lane, .. } => *lane,
        }
    }

    pub fn op_name(&self) -> &'static str {
        match self {
            Self::Status { .. } => "status",
            Self::Privacy { .. } => "privacy",
            Self::SwitchLane { .. } => "switch_lane",
            Self::Kill { .. } => "kill",
            Self::Propose { .. } => "propose",
            Self::Confirm { .. } => "confirm",
            Self::PrivacyAdd { .. } => "privacy_add",
            Self::PrivacyRemove { .. } => "privacy_remove",
            Self::NoteCommand { .. } => "note_command",
            Self::AuditCheck { .. } => "audit_check",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum PolicyResponse {
    Status {
        id: String,
        lane: LaneId,
        epoch: u64,
        pending: bool,
        audit_entries: u64,
        network_seal: String,
        dispatch_mode: String,
        phase: u32,
    },
    Privacy {
        id: String,
        lane: LaneId,
        notice: String,
        rules: Vec<crate::PrivacyView>,
    },
    LaneSwitched {
        id: String,
        lane: LaneId,
    },
    Allowed {
        id: String,
        decision_id: String,
        risk: RiskName,
        dispatch: DispatchReport,
    },
    ApprovalRequired {
        id: String,
        challenge_id: String,
        display_token: String,
        expires_unix_ms: u64,
        reasons: Vec<String>,
    },
    Denied {
        id: String,
        reasons: Vec<String>,
    },
    Confirmed {
        id: String,
        decision_id: String,
        dispatch: DispatchReport,
    },
    Killed {
        id: String,
        epoch: u64,
    },
    Noted {
        id: String,
    },
    AuditOk {
        id: String,
        entries: u64,
    },
    Error {
        id: String,
        message: String,
    },
}

impl PolicyResponse {
    pub fn id(&self) -> &str {
        match self {
            Self::Status { id, .. }
            | Self::Privacy { id, .. }
            | Self::LaneSwitched { id, .. }
            | Self::Allowed { id, .. }
            | Self::ApprovalRequired { id, .. }
            | Self::Denied { id, .. }
            | Self::Confirmed { id, .. }
            | Self::Killed { id, .. }
            | Self::Noted { id }
            | Self::AuditOk { id, .. }
            | Self::Error { id, .. } => id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ActionContext, ConfirmationOrigin, PolicyRequest, PolicyResponse};
    use crate::LaneId;

    #[test]
    fn voice_origin_and_bypass_fields_do_not_deserialize() {
        let voice = r#"{"op":"confirm","id":"1","lane":"personal","challenge_id":"c","token":"ABCDEF","origin":"voice"}"#;
        assert!(serde_json::from_str::<PolicyRequest>(voice).is_err());
        let missing =
            r#"{"op":"confirm","id":"1","lane":"personal","challenge_id":"c","token":"ABCDEF"}"#;
        assert!(serde_json::from_str::<PolicyRequest>(missing).is_err());
        let bypass = r#"{"op":"propose","id":"1","lane":"personal","epoch":0,"never_ask":true,"action":{"kind":"wait","millis":1},"context":{"foreground_process":"notepad.exe","window_title":"n","control_name":"c","target_named":true}}"#;
        assert!(serde_json::from_str::<PolicyRequest>(bypass).is_err());
        let ok = r#"{"op":"confirm","id":"1","lane":"personal","challenge_id":"c","token":"ABCDEF","origin":"physical_keyboard"}"#;
        let parsed: PolicyRequest = serde_json::from_str(ok).unwrap();
        match parsed {
            PolicyRequest::Confirm { origin, .. } => {
                assert_eq!(origin, ConfirmationOrigin::PhysicalKeyboard);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn omitted_target_named_defaults_to_false() {
        let raw =
            r#"{"foreground_process":"notepad.exe","window_title":"Untitled","control_name":""}"#;
        let ctx: ActionContext = serde_json::from_str(raw).unwrap();
        assert!(!ctx.target_named);
        assert_eq!(ctx.validate(), Ok(()));
    }

    #[test]
    fn response_round_trip_keeps_large_timestamps() {
        let response = PolicyResponse::ApprovalRequired {
            id: "1".into(),
            challenge_id: "c-1".into(),
            display_token: "ABCDEF".into(),
            expires_unix_ms: 1_700_000_000_123,
            reasons: vec!["risk_payment".into()],
        };
        let json = serde_json::to_string(&response).unwrap();
        let back: PolicyResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(back, response);
        assert_eq!(LaneId::parse("personal"), Some(LaneId::Personal));
    }
}
