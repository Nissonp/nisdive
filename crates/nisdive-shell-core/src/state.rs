use nisdive_schema::{
    app_target, friendly_name, site_target, validate_action, ActionContext, CommandTag, ConfirmationOrigin, DesktopAction, LaneId,
    PolicyRequest, PolicyResponse, PrivacyMatchKind, TOKEN_ALPHABET,
};
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub challenge_id: String,
    pub display_token: String,
    pub reasons: Vec<String>,
    pub expires_unix_ms: u64,
}

#[derive(Debug)]
pub struct Step {
    pub generation: u64,
    pub message: Option<String>,
    pub pending_token: Option<String>,
    pub effect: Effect,
    pub hide_bar: bool,
    pub quit: bool,
    pub hotkey: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopSnap {
    pub process: String,
    pub title: String,
    pub control_name: String,
    pub target_named: bool,
    pub x: i32,
    pub y: i32,
    pub region_x: i32,
    pub region_y: i32,
    pub width: u32,
    pub height: u32,
    pub blocked_rule: Option<String>,
}

impl Default for DesktopSnap {
    fn default() -> Self {
        Self {
            process: "explorer.exe".into(),
            title: "Desktop".into(),
            control_name: String::new(),
            target_named: false,
            x: 640,
            y: 360,
            region_x: 0,
            region_y: 0,
            width: 1280,
            height: 720,
            blocked_rule: None,
        }
    }
}

impl DesktopSnap {
    fn context(&self) -> ActionContext {
        ActionContext {
            foreground_process: self.process.clone(),
            window_title: self.title.clone(),
            control_name: self.control_name.clone(),
            target_named: self.target_named,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayTarget {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub enum Effect {
    None,
    Request(PolicyRequest),
    Plan(String),
    KeyStatus,
    Sequence(Vec<DesktopAction>),
    SkillList,
    SkillSave {
        name: String,
        actions: Vec<DesktopAction>,
    },
    SkillRun(String),
    PushToTalk(String),
}

#[derive(Debug, Clone)]
enum FollowUp {
    None,
    Help,
    LaneList,
    Hotkey(String),
    ShowHotkey,
    Local(String),
    Unknown,
}

pub struct ShellState {
    pub lane: LaneId,
    pub policy_epoch: u64,
    pub generation: u64,
    pub bar_visible: bool,
    pub working: bool,
    pub awaiting_kill_ack: bool,
    pub pending: Option<PendingApproval>,
    pub hotkey: String,
    pub planner_armed: bool,
    pub guide: bool,
    pub voice_enabled: bool,
    pub muted: bool,
    pub listening: bool,
    /// Hands-free conversation: listen continuously and answer out loud.
    pub handsfree: bool,
    /// Short sentence to say out loud for the last command, such as "Opening Notepad."
    pub speech_hint: Option<String>,
    desktop: DesktopSnap,
    overlays: Vec<OverlayTarget>,
    recording: Option<String>,
    recorded: Vec<DesktopAction>,
    ids: u64,
    follow_up: FollowUp,
    quit_after_kill: bool,
}

impl ShellState {
    pub fn new(lane: LaneId, hotkey: impl Into<String>) -> Self {
        Self {
            lane,
            policy_epoch: 0,
            generation: 0,
            bar_visible: true,
            working: false,
            awaiting_kill_ack: false,
            pending: None,
            hotkey: hotkey.into(),
            planner_armed: false,
            guide: false,
            voice_enabled: true,
            muted: false,
            listening: false,
            handsfree: false,
            speech_hint: None,
            desktop: DesktopSnap::default(),
            overlays: Vec::new(),
            recording: None,
            recorded: Vec::new(),
            ids: 0,
            follow_up: FollowUp::None,
            quit_after_kill: false,
        }
    }

    /// Escape is captured while the bar is showing, work is in flight, the
    /// microphone is recording, or a confirmation is waiting.
    pub fn escape_is_captured(&self) -> bool {
        self.bar_visible || self.working || self.listening || self.pending.is_some()
    }

    pub fn set_planner_armed(&mut self, armed: bool) {
        self.planner_armed = armed;
    }

    pub fn set_desktop(&mut self, snap: DesktopSnap) {
        self.desktop = snap;
    }

    pub fn set_overlays(&mut self, overlays: Vec<OverlayTarget>) {
        self.overlays = overlays;
    }

    pub fn overlay_targets(&self) -> &[OverlayTarget] {
        &self.overlays
    }

    pub fn desktop_context(&self) -> ActionContext {
        self.desktop.context()
    }

    pub fn propose_action(&mut self, action: DesktopAction, context: ActionContext) -> Step {
        if self.awaiting_kill_ack {
            return self.done(
                Some("Waiting for the policy process to acknowledge the kill switch.".into()),
                Effect::None,
            );
        }
        if let Some(rule) = &self.desktop.blocked_rule {
            return self.done(
                Some(format!("Never-capture blocked this window ({rule}).")),
                Effect::None,
            );
        }
        self.remember(&action);
        self.working = true;
        let id = self.next_id("propose");
        let lane = self.lane;
        let epoch = self.policy_epoch;
        self.request(PolicyRequest::Propose {
            id,
            lane,
            epoch,
            action,
            context,
        })
    }

    pub fn on_toggle(&mut self) -> Step {
        if self.pending.is_some() || self.working {
            self.bar_visible = true;
            return self.done(
                Some(
                    "NisDive is in front. Esc stops the current action. The kill switch stays on."
                        .into(),
                ),
                Effect::None,
            );
        }
        self.bar_visible = !self.bar_visible;
        if self.bar_visible {
            self.done(None, Effect::None)
        } else {
            let mut step = self.done(
                Some("Hidden. Press the hotkey to show NisDive.".into()),
                Effect::None,
            );
            step.hide_bar = true;
            step
        }
    }

    pub fn on_escape(&mut self) -> Step {
        self.begin_kill(true, false)
    }

    pub fn on_keyboard_token(&mut self, token: &str) -> Step {
        let Some(pending) = self.pending.clone() else {
            return self.done(Some("No confirmation is waiting.".into()), Effect::None);
        };
        if self.awaiting_kill_ack {
            return self.done(
                Some("Waiting for the policy process to acknowledge the kill switch.".into()),
                Effect::None,
            );
        }
        self.working = true;
        let request = PolicyRequest::Confirm {
            id: self.next_id("confirm"),
            lane: self.lane,
            challenge_id: pending.challenge_id,
            token: token.trim().to_string(),
            origin: ConfirmationOrigin::PhysicalKeyboard,
        };
        self.done(
            Some("Checking the confirmation code.".into()),
            Effect::Request(request),
        )
    }

    pub fn on_command(&mut self, line: &str) -> Step {
        let trimmed = line.trim();
        if self.pending.is_some() && looks_like_token(trimmed) {
            return self.done(
                Some(
                    "Type the confirmation code in the confirmation field. The command line will not accept it."
                        .into(),
                ),
                Effect::None,
            );
        }
        self.speech_hint = None;
        let normalized = normalize(trimmed);
        if normalized.is_empty() {
            return self.done(None, Effect::None);
        }
        // Spoken commands arrive as "Open Notepad." or "Please scroll down."
        let intent = intent_text(&normalized);
        if let Some(on) = handsfree_command(&intent) {
            if on && !self.voice_enabled {
                return self.done(Some("Voice is off. Say or type voice on first.".into()), Effect::None);
            }
            self.handsfree = on;
            let message = if on {
                "Hands-free is on. Just talk; NisDive answers out loud and listens again. It does not listen while it is speaking. Say or type handsfree off, or press Esc, to stop."
            } else {
                "Hands-free is off. Ctrl+Shift+Space or Talk starts the microphone."
            };
            self.speech_hint = Some(if on {
                "Hands-free is on. I'm listening.".into()
            } else {
                "Hands-free is off.".into()
            });
            return self.done(Some(message.into()), Effect::None);
        }
        if normalized == "help" || normalized == "?" {
            self.follow_up = FollowUp::Help;
            return self.note(CommandTag::Help, None);
        }
        if normalized == "status" {
            let id = self.next_id("status");
            let lane = self.lane;
            return self.request(PolicyRequest::Status { id, lane });
        }
        if normalized == "privacy" || normalized == "never-capture" {
            let id = self.next_id("privacy");
            let lane = self.lane;
            return self.request(PolicyRequest::Privacy { id, lane });
        }
        if let Some(pattern) = normalized.strip_prefix("privacy add process ") {
            return self.privacy_add(PrivacyMatchKind::Process, pattern);
        }
        if let Some(pattern) = normalized.strip_prefix("privacy add title ") {
            return self.privacy_add(PrivacyMatchKind::Title, pattern);
        }
        if let Some(rule_id) = normalized.strip_prefix("privacy remove ") {
            let id = self.next_id("privacy");
            let lane = self.lane;
            return self.request(PolicyRequest::PrivacyRemove {
                id,
                lane,
                rule_id: rule_id.to_string(),
            });
        }
        if normalized == "stop" || normalized == "kill" {
            return self.begin_kill(false, false);
        }
        if normalized == "quit" {
            return self.begin_kill(false, true);
        }
        if normalized == "lane" {
            self.follow_up = FollowUp::LaneList;
            return self.note(CommandTag::Lane, None);
        }
        if let Some(name) = lane_target(&normalized) {
            return match LaneId::parse(name) {
                Some(target) => {
                    let id = self.next_id("lane");
                    let lane = self.lane;
                    self.request(PolicyRequest::SwitchLane { id, lane, target })
                }
                None => {
                    self.follow_up = FollowUp::Unknown;
                    self.note(CommandTag::Unknown, None)
                }
            };
        }
        if normalized == "hotkey" {
            self.follow_up = FollowUp::ShowHotkey;
            return self.note(CommandTag::Hotkey, None);
        }
        if let Some(chord) = normalized.strip_prefix("hotkey ") {
            return match crate::parse_hotkey(chord) {
                Ok(canonical) => {
                    self.follow_up = FollowUp::Hotkey(canonical.clone());
                    self.note(CommandTag::Hotkey, Some(canonical))
                }
                Err(message) => {
                    self.follow_up = FollowUp::Local(message);
                    self.note(CommandTag::Unknown, None)
                }
            };
        }
        if normalized == "audit" {
            let id = self.next_id("audit");
            let lane = self.lane;
            return self.request(PolicyRequest::AuditCheck { id, lane });
        }
        if let Some(name) = normalized.strip_prefix("drill ") {
            return self.drill(name);
        }
        if normalized == "voice on" || normalized == "voice off" {
            self.voice_enabled = normalized == "voice on";
            if !self.voice_enabled {
                self.handsfree = false;
            }
            let message = if self.voice_enabled {
                "Voice is on. Push-to-talk uses the local speech engine. Voice cannot approve a confirmation."
            } else {
                "Voice is off."
            };
            return self.done(Some(message.into()), Effect::None);
        }
        if normalized == "mute" || normalized == "unmute" {
            self.muted = normalized == "mute";
            let message = if self.muted {
                "Spoken replies are muted."
            } else {
                "Spoken replies are on."
            };
            return self.done(Some(message.into()), Effect::None);
        }
        if normalized == "guide on" || normalized == "guide off" {
            self.guide = normalized == "guide on";
            let message = if self.guide {
                "Guide mode highlights with a label, box, and line. It does not click."
            } else {
                "Guide mode is off."
            };
            return self.done(Some(message.into()), Effect::None);
        }
        if normalized == "point" || normalized == "highlight" {
            if !self.guide {
                return self.done(Some("Guide mode is off.".into()), Effect::None);
            }
            return self.highlight_here();
        }
        if let Some(id) = overlay_number(&normalized) {
            return self.overlay_command(id);
        }
        if normalized == "skill" || normalized.starts_with("skill ") {
            return self.skill_command(trimmed);
        }
        if normalized == "ptt" || normalized.starts_with("ptt ") {
            if !self.voice_enabled {
                return self.done(Some("Voice is off.".into()), Effect::None);
            }
            let transcript = trimmed.get(3..).unwrap_or("").trim().to_string();
            return self.done(None, Effect::PushToTalk(transcript));
        }
        if normalized == "key status" || normalized == "keys" {
            return self.done(None, Effect::KeyStatus);
        }
        if is_key_material(&normalized) {
            return self.done(
                Some("NisDive does not accept API keys on the command line.".into()),
                Effect::None,
            );
        }
        if let Some(action) = local_desktop(&intent, &self.desktop) {
            let context = self.desktop.context();
            return self.propose_action(action, context);
        }
        if let Some(target) = local_open(&intent) {
            self.speech_hint = Some(format!("Opening {}.", friendly_name(&target)));
            let context = self.desktop.context();
            return self.propose_action(DesktopAction::Open { target }, context);
        }
        if self.planner_armed {
            self.working = true;
            return self.done(None, Effect::Plan(trimmed.to_string()));
        }
        self.follow_up = FollowUp::Unknown;
        self.note(CommandTag::Unknown, None)
    }

    pub fn on_response(&mut self, response: PolicyResponse, generation_at_send: u64) -> Step {
        if generation_at_send != self.generation {
            return self.done(None, Effect::None);
        }
        self.working = false;
        match response {
            PolicyResponse::Status {
                lane,
                epoch,
                pending,
                audit_entries,
                network_seal,
                dispatch_mode,
                phase,
                ..
            } => {
                self.policy_epoch = epoch;
                self.awaiting_kill_ack = false;
                self.done(
                    Some(format!(
                        "NisDive\nphase: {phase}\nlane: {lane}\nkill switch: armed\npolicy epoch: {epoch}\npending approval: {}\naudit entries: {audit_entries}\nnetwork seal: {network_seal}\ndispatch: {dispatch_mode}\nhotkey: {}",
                        if pending { "yes" } else { "no" },
                        self.hotkey
                    )),
                    Effect::None,
                )
            }
            PolicyResponse::Privacy {
                notice,
                rules,
                lane,
                ..
            } => {
                let mut text = String::new();
                if !notice.is_empty() {
                    text.push_str(&notice);
                    text.push('\n');
                }
                text.push_str(&format!(
                    "Never-capture for lane {lane}. Seeded rules are permanent. While one of these windows is in front, NisDive refuses capture and every other desktop action.\n"
                ));
                for rule in rules {
                    let lock = if rule.locked { "locked" } else { "lane" };
                    text.push_str(&format!(
                        "- [{lock}] {} ({}) {} matches \"{}\"\n",
                        rule.category, rule.id, rule.kind, rule.pattern
                    ));
                }
                self.done(Some(text), Effect::None)
            }
            PolicyResponse::LaneSwitched { lane, .. } => {
                self.lane = lane;
                self.pending = None;
                self.done(
                    Some(format!(
                        "Lane is now {lane}. This lane has its own audit log and privacy additions."
                    )),
                    Effect::None,
                )
            }
            PolicyResponse::Allowed { risk, dispatch, .. } => self.done(
                Some(format!(
                    "Allowed ({risk:?}). {}",
                    dispatch_sentence(&dispatch)
                )),
                Effect::None,
            ),
            PolicyResponse::ApprovalRequired {
                challenge_id,
                display_token,
                expires_unix_ms,
                reasons,
                ..
            } => {
                self.bar_visible = true;
                let reason_text = reasons.join(", ");
                self.pending = Some(PendingApproval {
                    challenge_id,
                    display_token: display_token.clone(),
                    reasons,
                    expires_unix_ms,
                });
                let mut step = self.done(
                    Some(format!(
                        "Physical confirmation required ({reason_text}). Type the code in the confirmation field. Voice and the command line cannot approve this."
                    )),
                    Effect::None,
                );
                step.pending_token = Some(display_token);
                step
            }
            PolicyResponse::Denied { reasons, .. } => {
                if reasons.iter().any(|reason| {
                    matches!(
                        reason.as_str(),
                        "challenge_burned"
                            | "token_expired"
                            | "challenge_unknown"
                            | "never_capture"
                            | "stale_epoch"
                            | "target_changed"
                            | "target_unverified"
                    )
                }) {
                    self.pending = None;
                }
                self.done(Some(explain(&reasons)), Effect::None)
            }
            PolicyResponse::Confirmed { dispatch, .. } => {
                self.pending = None;
                self.done(
                    Some(format!(
                        "Confirmed. {} The audit log has the decision.",
                        dispatch_sentence(&dispatch)
                    )),
                    Effect::None,
                )
            }
            PolicyResponse::Killed { epoch, .. } => {
                self.policy_epoch = epoch;
                self.awaiting_kill_ack = false;
                self.pending = None;
                let quit = self.quit_after_kill;
                self.quit_after_kill = false;
                let mut step = self.done(Some("Stopped.".into()), Effect::None);
                step.quit = quit;
                step
            }
            PolicyResponse::Noted { .. } => {
                let follow = std::mem::replace(&mut self.follow_up, FollowUp::None);
                match follow {
                    FollowUp::Help => self.done(Some(help_text().into()), Effect::None),
                    FollowUp::LaneList => self.done(
                        Some(format!(
                            "Lane: {}.\nAvailable: default, work, personal, projects.",
                            self.lane
                        )),
                        Effect::None,
                    ),
                    FollowUp::Hotkey(chord) => {
                        self.hotkey = chord.clone();
                        let mut step = self.done(
                            Some(format!(
                                "Show hotkey is now {chord}. Esc remains the kill switch."
                            )),
                            Effect::None,
                        );
                        step.hotkey = Some(chord);
                        step
                    }
                    FollowUp::ShowHotkey => self.done(
                        Some(format!(
                            "Show hotkey: {}. Esc remains the kill switch.",
                            self.hotkey
                        )),
                        Effect::None,
                    ),
                    FollowUp::Local(message) => self.done(Some(message), Effect::None),
                    FollowUp::Unknown => self.done(
                        Some(
                            "NisDive did not send that line to a model, so no model is called until a local planner is configured. Type help for local commands."
                                .into(),
                        ),
                        Effect::None,
                    ),
                    FollowUp::None => self.done(Some("Recorded.".into()), Effect::None),
                }
            }
            PolicyResponse::AuditOk { entries, .. } => self.done(
                Some(format!("Audit chain ok. {entries} entries.")),
                Effect::None,
            ),
            PolicyResponse::Error { message, .. } => {
                let mut step = self.done(Some(message), Effect::None);
                if self.quit_after_kill {
                    self.quit_after_kill = false;
                    step.quit = true;
                }
                step
            }
        }
    }

    pub fn on_client_error(&mut self, message: &str, generation_at_send: u64) -> Step {
        if generation_at_send != self.generation {
            return self.done(None, Effect::None);
        }
        self.working = false;
        let mut step = self.done(
            Some(format!("Policy process is unreachable: {message}")),
            Effect::None,
        );
        if self.quit_after_kill {
            self.quit_after_kill = false;
            step.quit = true;
        }
        step
    }

    fn drill(&mut self, name: &str) -> Step {
        if self.awaiting_kill_ack {
            return self.done(
                Some("Waiting for the policy process to acknowledge the kill switch.".into()),
                Effect::None,
            );
        }
        let Some((action, context)) = drill_action(name) else {
            self.follow_up = FollowUp::Unknown;
            return self.note(CommandTag::Unknown, None);
        };
        self.working = true;
        let id = self.next_id("propose");
        let lane = self.lane;
        let epoch = self.policy_epoch;
        self.request(PolicyRequest::Propose {
            id,
            lane,
            epoch,
            action,
            context,
        })
    }

    fn privacy_add(&mut self, kind: PrivacyMatchKind, pattern: &str) -> Step {
        let id = self.next_id("privacy");
        let lane = self.lane;
        self.request(PolicyRequest::PrivacyAdd {
            id,
            lane,
            kind,
            pattern: pattern.to_string(),
        })
    }

    fn note(&mut self, tag: CommandTag, chord: Option<String>) -> Step {
        let id = self.next_id("note");
        let lane = self.lane;
        self.request(PolicyRequest::NoteCommand {
            id,
            lane,
            tag,
            chord,
        })
    }

    fn request(&mut self, request: PolicyRequest) -> Step {
        self.done(None, Effect::Request(request))
    }

    fn begin_kill(&mut self, hide: bool, quit: bool) -> Step {
        self.handsfree = false;
        self.generation = self.generation.saturating_add(1);
        self.pending = None;
        self.working = false;
        self.awaiting_kill_ack = true;
        self.quit_after_kill = quit;
        self.follow_up = FollowUp::None;
        if hide {
            self.bar_visible = false;
        }
        let id = self.next_id("kill");
        let lane = self.lane;
        let mut step = self.done(
            Some("Stopped.".into()),
            Effect::Request(PolicyRequest::Kill { id, lane }),
        );
        step.hide_bar = hide;
        step
    }

    fn done(&self, message: Option<String>, effect: Effect) -> Step {
        Step {
            generation: self.generation,
            message,
            pending_token: None,
            effect,
            hide_bar: false,
            quit: false,
            hotkey: None,
        }
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.ids = self.ids.saturating_add(1);
        format!("{prefix}-{}", self.ids)
    }

    fn remember(&mut self, action: &DesktopAction) {
        if self.recording.is_some() && self.recorded.len() < 32 {
            self.recorded.push(action.clone());
        }
    }

    fn highlight_here(&mut self) -> Step {
        let x = self.desktop.x;
        let y = self.desktop.y;
        self.sequence(vec![
            DesktopAction::Label {
                x,
                y,
                text: "here".into(),
            },
            DesktopAction::Box {
                x: x.saturating_sub(12),
                y: y.saturating_sub(12),
                width: 24,
                height: 24,
            },
            DesktopAction::Line {
                x1: x,
                y1: y.saturating_sub(28),
                x2: x,
                y2: y,
            },
        ])
    }

    fn overlay_command(&mut self, id: u32) -> Step {
        let Some(target) = self.overlays.iter().find(|item| item.id == id).cloned() else {
            return self.done(Some(format!("No overlay {id} is on screen.")), Effect::None);
        };
        let cx = target.x.saturating_add((target.width / 2) as i32);
        let cy = target.y.saturating_add((target.height / 2) as i32);
        if self.guide {
            let label = format!("#{id}");
            return self.sequence(vec![
                DesktopAction::Label {
                    x: target.x,
                    y: target.y,
                    text: label,
                },
                DesktopAction::Box {
                    x: target.x,
                    y: target.y,
                    width: target.width.max(1),
                    height: target.height.max(1),
                },
                DesktopAction::Line {
                    x1: cx,
                    y1: cy,
                    x2: target.x,
                    y2: target.y,
                },
            ]);
        }
        let named = !target.name.is_empty() && target.name != "[redacted]";
        self.propose_action(
            DesktopAction::Click { x: cx, y: cy },
            ActionContext {
                foreground_process: self.desktop.process.clone(),
                window_title: self.desktop.title.clone(),
                control_name: target.name,
                target_named: named,
            },
        )
    }

    fn sequence(&mut self, actions: Vec<DesktopAction>) -> Step {
        if self.awaiting_kill_ack {
            return self.done(
                Some("Waiting for the policy process to acknowledge the kill switch.".into()),
                Effect::None,
            );
        }
        if let Some(rule) = &self.desktop.blocked_rule {
            return self.done(
                Some(format!("Never-capture blocked this window ({rule}).")),
                Effect::None,
            );
        }
        for action in &actions {
            if validate_action(action).is_err() {
                return self.done(
                    Some("That overlay is not in the typed schema.".into()),
                    Effect::None,
                );
            }
            self.remember(action);
        }
        self.working = true;
        self.done(None, Effect::Sequence(actions))
    }

    fn skill_command(&mut self, original: &str) -> Step {
        let normalized = normalize(original);
        if normalized == "skill" || normalized == "skill list" {
            return self.done(None, Effect::SkillList);
        }
        if let Some(name) = normalized.strip_prefix("skill run ") {
            return self.done(None, Effect::SkillRun(name.trim().to_string()));
        }
        if let Some(name) = normalized.strip_prefix("skill record ") {
            if !skill_name_ok(name.trim()) {
                return self.done(Some("That skill name is not usable.".into()), Effect::None);
            }
            self.recording = Some(name.trim().to_string());
            self.recorded.clear();
            return self.done(
                Some(format!(
                    "Recording skill {name}. skill store saves it. No model is called."
                )),
                Effect::None,
            );
        }
        if normalized == "skill store" {
            let Some(name) = self.recording.clone() else {
                return self.done(Some("No skill is being recorded.".into()), Effect::None);
            };
            if self.recorded.is_empty() {
                return self.done(Some("That skill has no steps.".into()), Effect::None);
            }
            let actions = self.recorded.clone();
            self.recording = None;
            self.recorded.clear();
            return self.done(None, Effect::SkillSave { name, actions });
        }
        if let Some(rest) = strip_prefix_ignore_ascii(original.trim(), "skill save ") {
            return self.save_explicit(rest);
        }
        self.done(
            Some(
                "skill list, skill record <name>, skill store, skill save <name>, skill run <name>."
                    .into(),
            ),
            Effect::None,
        )
    }

    fn save_explicit(&mut self, rest: &str) -> Step {
        let rest = rest.trim();
        let (name, body) = match rest.split_once(char::is_whitespace) {
            Some((name, body)) => (name, Some(body.trim())),
            None => (rest, None),
        };
        let name = name.to_ascii_lowercase();
        if !skill_name_ok(&name) {
            return self.done(Some("That skill name is not usable.".into()), Effect::None);
        }
        if let Some(body) = body.filter(|text| text.starts_with('{')) {
            return match parse_skill_body(body) {
                Ok(actions) => self.done(None, Effect::SkillSave { name, actions }),
                Err(message) => self.done(Some(message), Effect::None),
            };
        }
        if self.recorded.is_empty() {
            return self.done(
                Some(
                    "Record steps first, or pass an actions JSON object. No model is called."
                        .into(),
                ),
                Effect::None,
            );
        }
        let actions = self.recorded.clone();
        self.recording = None;
        self.recorded.clear();
        self.done(None, Effect::SkillSave { name, actions })
    }
}

/// Future voice input is allowed to call only this.
/// It cannot construct a keyboard confirmation.
pub struct VoiceIngress;

impl VoiceIngress {
    pub fn hear(state: &mut ShellState, utterance: &str) -> Step {
        if voice_approval_attempt(state, utterance) {
            return state.done(
                Some(
                    "Voice cannot approve a confirmation. Type the code in the confirmation field."
                        .into(),
                ),
                Effect::None,
            );
        }
        state.on_command(utterance)
    }
}

pub fn help_text() -> &'static str {
    "NisDive local commands do not call a model. No model is called for them.\n\
     status\n\
     lane <default|work|personal|projects>\n\
     privacy\n\
     privacy add process <name>\n\
     privacy add title <text>\n\
     privacy remove <id>\n\
     scroll up\n\
     scroll down\n\
     back\n\
     forward\n\
     copy\n\
     paste\n\
     switch window\n\
     screenshot\n\
     key status\n\
     voice on\n\
     voice off\n\
     mute\n\
     unmute\n\
     guide on\n\
     guide off\n\
     click <number>\n\
     skill list\n\
     skill record <name>\n\
     skill store\n\
     skill run <name>\n\
     ptt\n\
     ptt <words>\n\
     hotkey <chord>\n\
     audit\n\
     stop\n\
     quit\n\
     A sentence is planned only when planner.json names a model. Local-only mode refuses any non-loopback endpoint.\n\
     Drills (exercise the gate):\n\
     drill pay | send | delete | shell | capture | click | terminal | settings\n\
     ptt with no words toggles the microphone. Ctrl+Shift+Space holds it.\n\
     Esc stops the microphone, speech, and the guide overlay, and it cannot be turned off."
}

fn dispatch_sentence(dispatch: &nisdive_schema::DispatchReport) -> String {
    match dispatch {
        nisdive_schema::DispatchReport::Deferred { .. } => {
            "Desktop input was not sent. This build's policy process recorded the authorization."
                .into()
        }
        nisdive_schema::DispatchReport::Performed => {
            "The policy process performed the action.".into()
        }
        nisdive_schema::DispatchReport::Aborted { reason } => {
            format!("The policy process aborted the action ({reason}).")
        }
    }
}

fn local_desktop(normalized: &str, desk: &DesktopSnap) -> Option<DesktopAction> {
    let action = match normalized {
        "scroll up" => DesktopAction::Scroll {
            x: desk.x,
            y: desk.y,
            dx: 0,
            dy: 3,
        },
        "scroll down" => DesktopAction::Scroll {
            x: desk.x,
            y: desk.y,
            dx: 0,
            dy: -3,
        },
        "back" => DesktopAction::Press {
            keys: vec!["alt".into(), "left".into()],
        },
        "forward" => DesktopAction::Press {
            keys: vec!["alt".into(), "right".into()],
        },
        "copy" => DesktopAction::Press {
            keys: vec!["ctrl".into(), "c".into()],
        },
        "paste" => DesktopAction::Press {
            keys: vec!["ctrl".into(), "v".into()],
        },
        "switch window" | "switch" => DesktopAction::Press {
            keys: vec!["alt".into(), "tab".into()],
        },
        "screenshot" => DesktopAction::CopyRegion {
            x: desk.region_x,
            y: desk.region_y,
            width: desk.width.max(1),
            height: desk.height.max(1),
        },
        _ => return None,
    };
    Some(action)
}

/// Lowercase words with spoken padding removed: "Please open Notepad." -> "open notepad".
fn intent_text(normalized: &str) -> String {
    let mut text: String = normalized
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .replace([',', '!', '?'], "")
        .trim()
        .to_string();
    for prefix in [
        "hey nisdive ",
        "nisdive ",
        "okay ",
        "ok ",
        "please ",
        "can you please ",
        "could you please ",
        "can you ",
        "could you ",
        "would you ",
        "will you ",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim().to_string();
        }
    }
    for suffix in [" please", " for me", " now"] {
        if let Some(rest) = text.strip_suffix(suffix) {
            text = rest.trim().to_string();
        }
    }
    text
}

fn handsfree_command(intent: &str) -> Option<bool> {
    let squashed = intent.replace(['-', ' '], "");
    match squashed.as_str() {
        "handsfreeon" | "handsfree" | "turnonhandsfree" | "turnhandsfreeon" | "starthandsfree" => {
            Some(true)
        }
        "handsfreeoff" | "turnoffhandsfree" | "turnhandsfreeoff" | "stophandsfree"
        | "stoplistening" => Some(false),
        _ => None,
    }
}

/// "open notepad", "launch calculator", "go to youtube.com" -> a safe open target.
/// Unknown names go to the planner instead.
fn local_open(intent: &str) -> Option<String> {
    let rest = ["open up ", "open ", "launch ", "start ", "go to ", "bring up ", "pull up "]
        .iter()
        .find_map(|prefix| intent.strip_prefix(prefix))?;
    let rest = rest.trim();
    let rest = rest.strip_prefix("the ").unwrap_or(rest);
    let rest = rest.strip_suffix(" app").unwrap_or(rest);
    let rest = rest.strip_suffix(" website").unwrap_or(rest);
    let rest = rest.strip_suffix(" site").unwrap_or(rest).trim();
    if rest.is_empty() {
        return None;
    }
    if let Some(app) = app_target(rest) {
        return Some(app.to_string());
    }
    site_target(rest)
}

fn is_key_material(normalized: &str) -> bool {
    normalized.starts_with("key set")
        || normalized.starts_with("set key")
        || normalized.starts_with("api key")
        || normalized.starts_with("apikey")
}

fn normalize(input: &str) -> String {
    let mut out = String::new();
    for word in input.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word.to_ascii_lowercase());
    }
    out
}

fn lane_target(normalized: &str) -> Option<&str> {
    for prefix in ["lane ", "use ", "switch "] {
        if let Some(rest) = normalized.strip_prefix(prefix) {
            return Some(rest.trim());
        }
    }
    None
}

fn overlay_number(normalized: &str) -> Option<u32> {
    let rest = normalized.strip_prefix("click ")?;
    if rest.is_empty() || !rest.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok().filter(|id| *id > 0 && *id <= 80)
}

fn skill_name_ok(name: &str) -> bool {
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

fn strip_prefix_ignore_ascii<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut text_chars = text.chars();
    for expected in prefix.chars() {
        let next = text_chars.next()?;
        if !next.eq_ignore_ascii_case(&expected) {
            return None;
        }
    }
    Some(text_chars.as_str())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillEnvelope {
    actions: Vec<DesktopAction>,
}

fn parse_skill_body(json: &str) -> Result<Vec<DesktopAction>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "That skill is not JSON".to_string())?;
    if let Some(object) = value.as_object() {
        for key in object.keys() {
            let folded = key.replace('_', "").to_ascii_lowercase();
            if matches!(
                folded.as_str(),
                "neverask" | "fallback" | "apikey" | "token"
            ) {
                return Err("A skill cannot skip approval or store a key.".into());
            }
        }
    }
    let envelope: SkillEnvelope = serde_json::from_value(value)
        .map_err(|_| "A skill needs an actions list in the typed schema.".to_string())?;
    if envelope.actions.is_empty() || envelope.actions.len() > 32 {
        return Err("A skill needs 1 to 32 steps.".into());
    }
    for action in &envelope.actions {
        validate_action(action)
            .map_err(|_| "A skill step is not in the typed schema.".to_string())?;
    }
    Ok(envelope.actions)
}

fn voice_approval_attempt(state: &ShellState, utterance: &str) -> bool {
    let Some(pending) = &state.pending else {
        return false;
    };
    let trimmed = utterance.trim();
    if trimmed.is_empty() {
        return false;
    }
    if looks_like_token(trimmed) {
        return true;
    }
    let code = pending.display_token.to_ascii_lowercase();
    let lower = trimmed.to_ascii_lowercase();
    const SPOOF: &[&str] = &["allow", "approve", "approved", "confirm", "confirmed"];
    lower.split_whitespace().any(|item| {
        let word = item.trim_matches(|ch: char| !ch.is_ascii_alphanumeric());
        word == code || SPOOF.contains(&word)
    })
}

fn looks_like_token(value: &str) -> bool {
    let value = value.trim();
    value.chars().count() == 6
        && value
            .chars()
            .all(|ch| TOKEN_ALPHABET.contains(ch.to_ascii_uppercase()))
}

fn explain(reasons: &[String]) -> String {
    if reasons.is_empty() {
        return "Denied.".into();
    }
    reasons
        .iter()
        .map(|reason| match reason.as_str() {
            "never_capture" => "Never-capture blocked this window.".to_string(),
            "shell_denied" => "NisDive has no shell action.".to_string(),
            "terminal_denied" => "Terminal windows are blocked.".to_string(),
            "security_sequence_denied" => "Ctrl+Alt+Delete is blocked.".to_string(),
            "token_mismatch" => "That confirmation code does not match.".to_string(),
            "token_expired" => "That confirmation code expired.".to_string(),
            "challenge_burned" => "Too many wrong codes. Ask again.".to_string(),
            "challenge_unknown" => "No matching confirmation is waiting.".to_string(),
            "stale_epoch" => "The kill switch moved the epoch. Try again.".to_string(),
            "lane_mismatch" => "That request was for a different lane.".to_string(),
            "seed_rule_locked" => "Seeded never-capture rules cannot be removed.".to_string(),
            "invalid_action" => "That action is not in the typed schema.".to_string(),
            "target_changed" => {
                "The window changed before the action, so NisDive did not send it.".to_string()
            }
            "target_unverified" => {
                "NisDive could not re-read the foreground window, so it did not send the action."
                    .to_string()
            }
            "capture_withheld" => "The capture was withheld.".to_string(),
            "invalid_hotkey" => "That hotkey is not available.".to_string(),
            "invalid_pattern" => "That privacy pattern is not allowed.".to_string(),
            "rule_not_found" => "That lane rule was not found.".to_string(),
            "token_source" => "NisDive could not mint a confirmation code.".to_string(),
            other if other.starts_with("seed.") || other.starts_with("lane-") => {
                format!("Rule {other}.")
            }
            other if other.starts_with("attempts_left:") => other.replace('_', " "),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn drill_action(name: &str) -> Option<(DesktopAction, ActionContext)> {
    let action = match name {
        "pay" => (
            DesktopAction::Click { x: 100, y: 100 },
            context("msedge.exe", "Order review", "Pay now", true),
        ),
        "send" => (
            DesktopAction::Click { x: 80, y: 80 },
            context("OUTLOOK.EXE", "Inbox", "Send", true),
        ),
        "delete" => (
            DesktopAction::Press {
                keys: vec!["delete".into()],
            },
            context("explorer.exe", "Documents", "", true),
        ),
        "shell" => (
            DesktopAction::Open {
                target: "cmd.exe".into(),
            },
            context("explorer.exe", "Desktop", "", true),
        ),
        "capture" => (
            DesktopAction::CopyRegion {
                x: 0,
                y: 0,
                width: 12,
                height: 12,
            },
            context("MyChart.exe", "Calendar", "", true),
        ),
        "click" => (
            DesktopAction::Click { x: 4, y: 4 },
            context("notepad.exe", "Untitled - Notepad", "Text Editor", true),
        ),
        "terminal" => (
            DesktopAction::Type { text: "dir".into() },
            context("powershell.exe", "Windows PowerShell", "", true),
        ),
        "settings" => (
            DesktopAction::Click { x: 12, y: 12 },
            context(
                "SystemSettings.exe",
                "Windows Security",
                "security settings",
                true,
            ),
        ),
        _ => return None,
    };
    Some(action)
}

fn context(process: &str, title: &str, control: &str, named: bool) -> ActionContext {
    ActionContext {
        foreground_process: process.into(),
        window_title: title.into(),
        control_name: control.into(),
        target_named: named,
    }
}
