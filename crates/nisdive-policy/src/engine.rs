use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::audit::{AuditSink, FileAudit};
use crate::clock::Clock;
use crate::error::PolicyError;
use crate::executor::{ExecutionGrant, Executor};
use crate::probe::{ForegroundProbe, NoProbe};
use crate::redaction::{CaptureVerdict, CapturedFrame, DefaultRedactionHook, RedactionHook};
use crate::risk::{self, Class};
use crate::store::{self, ExtraRule, LaneProfile};
use nisdive_schema::{
    contains_bounded, is_canonical_hotkey, seed_views, validate_action, ActionContext, CommandTag,
    DesktopAction, DispatchReport, LaneId, PolicyRequest, PolicyResponse, PrivacyMatchKind,
    PrivacyView, RiskName, APPROVAL_MAX_ATTEMPTS, APPROVAL_TTL_MS, PHASE, TOKEN_ALPHABET, TOKEN_LEN,
};

pub struct EngineParts {
    pub home: PathBuf,
    pub lane: LaneId,
    pub clock: Arc<dyn Clock>,
    pub tokens: Box<dyn TokenSource>,
    pub executor: Box<dyn Executor>,
    pub redaction: Box<dyn RedactionHook>,
    pub probe: Box<dyn ForegroundProbe>,
    pub network_seal: String,
}

pub trait TokenSource: Send {
    fn generate(&mut self) -> Option<String>;
}

pub struct SystemTokens;

impl TokenSource for SystemTokens {
    fn generate(&mut self) -> Option<String> {
        let mut out = String::with_capacity(TOKEN_LEN);
        let alphabet = TOKEN_ALPHABET.as_bytes();
        while out.len() < TOKEN_LEN {
            let mut byte = [0u8; 1];
            getrandom::getrandom(&mut byte).ok()?;
            // 256 is divisible by 32, so this index is unbiased.
            let index = (byte[0] as usize) % alphabet.len();
            out.push(alphabet[index] as char);
        }
        Some(out)
    }
}

pub struct ScriptedTokens {
    next: std::collections::VecDeque<String>,
}

impl ScriptedTokens {
    pub fn new(tokens: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            next: tokens.into_iter().map(Into::into).collect(),
        }
    }
}

impl TokenSource for ScriptedTokens {
    fn generate(&mut self) -> Option<String> {
        self.next.pop_front()
    }
}

struct Challenge {
    id: String,
    action: DesktopAction,
    context: ActionContext,
    expires_unix_ms: u64,
    attempts: u8,
    token: String,
}

pub struct Engine {
    home: PathBuf,
    active: LaneId,
    epoch: u64,
    challenge: Option<Challenge>,
    clock: Arc<dyn Clock>,
    tokens: Box<dyn TokenSource>,
    executor: Box<dyn Executor>,
    redaction: Box<dyn RedactionHook>,
    probe: Box<dyn ForegroundProbe>,
    audit: Box<dyn AuditSink>,
    profile: LaneProfile,
    seal: String,
    decisions: u64,
    challenges_issued: u64,
}

impl Engine {
    pub fn open(parts: EngineParts) -> Result<Self, PolicyError> {
        let audit = FileAudit::open(&parts.home, parts.lane, Arc::clone(&parts.clock))?;
        Self::with_audit(parts, Box::new(audit))
    }

    pub fn with_audit(parts: EngineParts, audit: Box<dyn AuditSink>) -> Result<Self, PolicyError> {
        let profile = store::load_profile(&parts.home, parts.lane)?;
        Ok(Self {
            home: parts.home,
            active: parts.lane,
            epoch: 0,
            challenge: None,
            clock: parts.clock,
            tokens: parts.tokens,
            executor: parts.executor,
            redaction: parts.redaction,
            probe: parts.probe,
            audit,
            profile,
            seal: parts.network_seal,
            decisions: 0,
            challenges_issued: 0,
        })
    }

    pub fn set_network_seal(&mut self, seal: String) {
        self.seal = seal;
    }

    pub fn active_lane(&self) -> LaneId {
        self.active
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn audit_location(&self) -> &Path {
        self.audit.location()
    }

    pub fn note_malformed(&mut self) -> PolicyResponse {
        let _ = self.record(
            "malformed",
            "rejected a request that is not in the typed schema",
            BTreeMap::new(),
        );
        error_response(
            "malformed",
            "The request does not match NisDive's typed schema.",
        )
    }

    pub fn note_oversized(&mut self) -> PolicyResponse {
        let _ = self.record(
            "malformed",
            "rejected an oversized request",
            BTreeMap::new(),
        );
        error_response("malformed", "The request is too large.")
    }

    pub fn handle(&mut self, request: PolicyRequest) -> PolicyResponse {
        if let PolicyRequest::Kill { id, .. } = request {
            return self.kill(clean_id(&id));
        }
        let id = clean_id(request.id());
        if request.lane() != self.active {
            let mut fields = BTreeMap::new();
            fields.insert("requested_lane".into(), json!(request.lane().as_str()));
            let _ = self.record("decision", "denied lane_mismatch", fields);
            return denied(id, vec!["lane_mismatch".into()]);
        }
        self.profile.commands_seen = self.profile.commands_seen.saturating_add(1);
        match request {
            PolicyRequest::Status { .. } => self.status(id),
            PolicyRequest::Privacy { .. } => self.privacy(id, ""),
            PolicyRequest::SwitchLane { target, .. } => self.switch(id, target),
            PolicyRequest::Propose {
                epoch,
                action,
                context,
                ..
            } => self.propose(id, epoch, action, context),
            PolicyRequest::Confirm {
                challenge_id,
                token,
                ..
            } => self.confirm(id, &challenge_id, &token),
            PolicyRequest::PrivacyAdd { kind, pattern, .. } => self.privacy_add(id, kind, &pattern),
            PolicyRequest::PrivacyRemove { rule_id, .. } => self.privacy_remove(id, &rule_id),
            PolicyRequest::NoteCommand { tag, chord, .. } => self.note(id, tag, chord),
            PolicyRequest::AuditCheck { .. } => self.audit_check(id),
            PolicyRequest::Kill { .. } => unreachable!("kill is handled above"),
        }
    }

    fn status(&mut self, id: String) -> PolicyResponse {
        if self.record("command", "status", BTreeMap::new()).is_err() {
            return audit_failed(id);
        }
        PolicyResponse::Status {
            id,
            lane: self.active,
            epoch: self.epoch,
            pending: self.challenge.is_some(),
            audit_entries: self.audit.entries(),
            network_seal: self.seal.clone(),
            dispatch_mode: self.executor.mode().to_string(),
            phase: PHASE,
        }
    }

    fn privacy(&mut self, id: String, notice: &str) -> PolicyResponse {
        let mut fields = BTreeMap::new();
        fields.insert("rules".into(), json!(self.views().len()));
        if self.record("command", "privacy", fields).is_err() {
            return audit_failed(id);
        }
        PolicyResponse::Privacy {
            id,
            lane: self.active,
            notice: notice.to_string(),
            rules: self.views(),
        }
    }

    fn switch(&mut self, id: String, target: LaneId) -> PolicyResponse {
        if target == self.active {
            let _ = self.record("lane_switch", "lane already active", BTreeMap::new());
            return PolicyResponse::LaneSwitched {
                id,
                lane: self.active,
            };
        }
        let new_profile = match store::load_profile(&self.home, target) {
            Ok(profile) => profile,
            Err(err) => return error_response(id, &format!("Could not open that lane: {err}")),
        };
        let new_audit = match FileAudit::open(&self.home, target, Arc::clone(&self.clock)) {
            Ok(audit) => audit,
            Err(err) => {
                return error_response(id, &format!("Could not open that lane's audit log: {err}"))
            }
        };
        if store::save_profile(&self.home, &self.profile).is_err() {
            return error_response(&id, "The current lane profile could not be saved.");
        }
        let mut left = BTreeMap::new();
        left.insert("to".into(), json!(target.as_str()));
        if self.record("lane_switch", "left lane", left).is_err() {
            return error_response(&id, "The audit log could not record the lane change.");
        }
        self.challenge = None;
        self.profile = new_profile;
        self.active = target;
        self.audit = Box::new(new_audit);
        let mut entered = BTreeMap::new();
        entered.insert("from_switch".into(), json!(true));
        let _ = self.record("lane_switch", "entered lane", entered);
        PolicyResponse::LaneSwitched { id, lane: target }
    }

    fn propose(
        &mut self,
        id: String,
        epoch: u64,
        action: DesktopAction,
        context: ActionContext,
    ) -> PolicyResponse {
        if epoch != self.epoch {
            let _ = self.record("decision", "denied stale_epoch", kind_fields(&action));
            return denied(id, vec!["stale_epoch".into()]);
        }
        if validate_action(&action).is_err() || context.validate().is_err() {
            let _ = self.record("decision", "denied invalid_action", kind_fields(&action));
            return denied(id, vec!["invalid_action".into()]);
        }
        if let Some(reason) = risk::permanent_block(&action, &context) {
            let _ = self.record(
                "decision",
                "denied permanent block",
                reason_fields(&action, reason),
            );
            return denied(id, vec![reason.into()]);
        }
        if let Some(rule_id) =
            self.match_privacy(&context.foreground_process, &context.window_title)
        {
            return self.withhold(id, &action, &context, &rule_id);
        }
        if action.is_capture() && !self.redact_open_capture(&action, &context) {
            let _ = self.record("decision", "denied capture_withheld", kind_fields(&action));
            return denied(id, vec!["capture_withheld".into()]);
        }
        if let Err(reasons) = self.reverify(&context) {
            return self.deny_reverify(id, &action, reasons);
        }
        let class = risk::classify(&action, &context);
        if class.class == Class::Hard {
            return self.issue(id, action, context, class.reasons);
        }
        self.authorize(id, action, &context, &class)
    }

    fn withhold(
        &mut self,
        id: String,
        action: &DesktopAction,
        context: &ActionContext,
        rule_id: &str,
    ) -> PolicyResponse {
        let frame = frame_for(action, context);
        let verdict = CaptureVerdict::Blocked {
            rule_id: rule_id.to_string(),
        };
        let outcome = self.redaction.redact(&frame, &verdict);
        if matches!(outcome, crate::redaction::RedactionOutcome::Released { .. }) {
            let _ = self.record(
                "hook_override_rejected",
                "redaction hook cannot release a never-capture frame",
                kind_fields(action),
            );
        }
        let mut fields = kind_fields(action);
        fields.insert("rule_id".into(), json!(rule_id));
        let _ = self.record("decision", "denied never_capture", fields);
        denied(id, vec!["never_capture".into(), rule_id.into()])
    }

    fn redact_open_capture(&mut self, action: &DesktopAction, context: &ActionContext) -> bool {
        let frame = frame_for(action, context);
        let outcome = self.redaction.redact(&frame, &CaptureVerdict::Allowed);
        match outcome {
            crate::redaction::RedactionOutcome::Released { .. } => frame.pixels.is_none(),
            crate::redaction::RedactionOutcome::Withheld { .. } => false,
        }
    }

    fn issue(
        &mut self,
        id: String,
        action: DesktopAction,
        context: ActionContext,
        reasons: Vec<String>,
    ) -> PolicyResponse {
        let Some(token) = self.tokens.generate().filter(|token| token_shape_ok(token)) else {
            let _ = self.record("decision", "denied token_source", kind_fields(&action));
            return denied(id, vec!["token_source".into()]);
        };
        self.challenges_issued = self.challenges_issued.saturating_add(1);
        let challenge_id = format!("c-{}", self.challenges_issued);
        let expires = millis_u64(self.clock.now_unix_ms().saturating_add(APPROVAL_TTL_MS));
        let mut fields = kind_fields(&action);
        fields.insert("challenge_id".into(), json!(challenge_id));
        fields.insert("reasons".into(), json!(reasons));
        if self
            .record("approval_issued", "physical confirmation required", fields)
            .is_err()
        {
            return audit_failed(id);
        }
        let display_token = token.clone();
        self.challenge = Some(Challenge {
            id: challenge_id.clone(),
            action,
            context,
            expires_unix_ms: expires,
            attempts: 0,
            token,
        });
        PolicyResponse::ApprovalRequired {
            id,
            challenge_id,
            display_token,
            expires_unix_ms: expires,
            reasons,
        }
    }

    fn authorize(
        &mut self,
        id: String,
        action: DesktopAction,
        context: &ActionContext,
        class: &risk::Classification,
    ) -> PolicyResponse {
        let risk = match class.class {
            Class::Low => RiskName::Low,
            Class::Standard => RiskName::Standard,
            Class::Hard => RiskName::Standard,
        };
        let risk_label = match risk {
            RiskName::Low => "low",
            RiskName::Standard => "standard",
        };
        self.decisions = self.decisions.saturating_add(1);
        let decision_id = format!("d-{}", self.decisions);
        let mut fields = kind_fields(&action);
        fields.insert("decision_id".into(), json!(decision_id));
        fields.insert("risk".into(), json!(risk_label));
        if let DesktopAction::Type { text } = &action {
            fields.insert("chars".into(), json!(text.chars().count()));
        }
        if self.record("action", "authorized", fields).is_err() {
            return audit_failed(id);
        }
        let dispatch = self.executor.execute(
            &action,
            &ExecutionGrant {
                decision_id: decision_id.clone(),
                lane: self.active,
                risk: risk_label.into(),
                expected_process: context.foreground_process.clone(),
                expected_title: context.window_title.clone(),
            },
        );
        if let DispatchReport::Aborted { reason } = &dispatch {
            let _ = self.record("decision", "aborted before input", kind_fields(&action));
            return denied(id, vec![short_reason(reason)]);
        }
        PolicyResponse::Allowed {
            id,
            decision_id,
            risk,
            dispatch,
        }
    }

    fn confirm(&mut self, id: String, challenge_id: &str, token: &str) -> PolicyResponse {
        let Some(mut challenge) = self.challenge.take() else {
            let _ = self.record("decision", "denied challenge_unknown", BTreeMap::new());
            return denied(id, vec!["challenge_unknown".into()]);
        };
        if challenge.id != challenge_id {
            self.challenge = Some(challenge);
            let _ = self.record("decision", "denied challenge_unknown", BTreeMap::new());
            return denied(id, vec!["challenge_unknown".into()]);
        }
        if let Some(reason) = risk::permanent_block(&challenge.action, &challenge.context) {
            let _ = self.record(
                "decision",
                "denied permanent block on confirm",
                BTreeMap::new(),
            );
            return denied(id, vec![reason.into()]);
        }
        if let Some(rule_id) = self.match_privacy(
            &challenge.context.foreground_process,
            &challenge.context.window_title,
        ) {
            let _ = self.record(
                "decision",
                "denied never_capture on confirm",
                BTreeMap::new(),
            );
            return denied(id, vec!["never_capture".into(), rule_id]);
        }
        if millis_u64(self.clock.now_unix_ms()) >= challenge.expires_unix_ms {
            let _ = self.record("decision", "denied token_expired", BTreeMap::new());
            return denied(id, vec!["token_expired".into()]);
        }
        if let Err(reasons) = self.reverify(&challenge.context) {
            return self.deny_reverify(id, &challenge.action, reasons);
        }
        if !tokens_match(&challenge.token, token) {
            challenge.attempts = challenge.attempts.saturating_add(1);
            if challenge.attempts >= APPROVAL_MAX_ATTEMPTS {
                let _ = self.record("decision", "denied challenge_burned", BTreeMap::new());
                return denied(id, vec!["challenge_burned".into()]);
            }
            let left = APPROVAL_MAX_ATTEMPTS - challenge.attempts;
            self.challenge = Some(challenge);
            let _ = self.record("decision", "denied token_mismatch", BTreeMap::new());
            return denied(
                id,
                vec!["token_mismatch".into(), format!("attempts_left:{left}")],
            );
        }
        self.decisions = self.decisions.saturating_add(1);
        let decision_id = format!("d-{}", self.decisions);
        let mut fields = kind_fields(&challenge.action);
        fields.insert("decision_id".into(), json!(decision_id));
        fields.insert("challenge_id".into(), json!(challenge.id));
        if self.record("action", "confirmed", fields).is_err() {
            self.challenge = Some(challenge);
            return audit_failed(id);
        }
        let dispatch = self.executor.execute(
            &challenge.action,
            &ExecutionGrant {
                decision_id: decision_id.clone(),
                lane: self.active,
                risk: "hard".into(),
                expected_process: challenge.context.foreground_process.clone(),
                expected_title: challenge.context.window_title.clone(),
            },
        );
        if let DispatchReport::Aborted { reason } = &dispatch {
            let _ = self.record(
                "decision",
                "aborted before input",
                kind_fields(&challenge.action),
            );
            return denied(id, vec![short_reason(reason)]);
        }
        PolicyResponse::Confirmed {
            id,
            decision_id,
            dispatch,
        }
    }

    fn kill(&mut self, id: String) -> PolicyResponse {
        self.epoch = self.epoch.saturating_add(1);
        self.challenge = None;
        let mut fields = BTreeMap::new();
        fields.insert("epoch".into(), json!(self.epoch));
        if self.record("kill", "kill switch", fields).is_err() {
            return audit_failed(id);
        }
        PolicyResponse::Killed {
            id,
            epoch: self.epoch,
        }
    }

    fn privacy_add(&mut self, id: String, kind: PrivacyMatchKind, pattern: &str) -> PolicyResponse {
        if self.profile.extra_never_capture.len() >= 50 {
            return denied(id, vec!["too_many_rules".into()]);
        }
        let Ok(pattern) = normalize_pattern(pattern) else {
            return denied(id, vec!["invalid_pattern".into()]);
        };
        let rule_id = format!("lane-{}", self.profile.next_extra);
        self.profile.next_extra = self.profile.next_extra.saturating_add(1);
        self.profile.extra_never_capture.push(ExtraRule {
            id: rule_id.clone(),
            kind,
            pattern,
        });
        if store::save_profile(&self.home, &self.profile).is_err() {
            self.profile.extra_never_capture.pop();
            return error_response(&id, "The lane profile could not be saved.");
        }
        let mut fields = BTreeMap::new();
        fields.insert("rule_id".into(), json!(rule_id));
        fields.insert(
            "kind".into(),
            json!(match kind {
                PrivacyMatchKind::Process => "process",
                PrivacyMatchKind::Title => "title",
            }),
        );
        if self.record("privacy", "added a lane rule", fields).is_err() {
            return audit_failed(id);
        }
        self.privacy_response(id, "Added a lane rule. Seeded rules stay locked.")
    }

    fn privacy_remove(&mut self, id: String, rule_id: &str) -> PolicyResponse {
        if !valid_rule_id(rule_id) {
            return denied(id, vec!["invalid_rule_id".into()]);
        }
        if rule_id.starts_with("seed.") {
            let _ = self.record("decision", "denied seed_rule_locked", BTreeMap::new());
            return denied(id, vec!["seed_rule_locked".into()]);
        }
        let Some(index) = self
            .profile
            .extra_never_capture
            .iter()
            .position(|rule| rule.id == rule_id)
        else {
            return denied(id, vec!["rule_not_found".into()]);
        };
        let removed = self.profile.extra_never_capture.remove(index);
        if store::save_profile(&self.home, &self.profile).is_err() {
            self.profile.extra_never_capture.insert(index, removed);
            return error_response(&id, "The lane profile could not be saved.");
        }
        let mut fields = BTreeMap::new();
        fields.insert("rule_id".into(), json!(rule_id));
        if self
            .record("privacy", "removed a lane rule", fields)
            .is_err()
        {
            return audit_failed(id);
        }
        self.privacy_response(id, "Removed a lane rule.")
    }

    fn privacy_response(&mut self, id: String, notice: &str) -> PolicyResponse {
        PolicyResponse::Privacy {
            id,
            lane: self.active,
            notice: notice.to_string(),
            rules: self.views(),
        }
    }

    fn note(&mut self, id: String, tag: CommandTag, chord: Option<String>) -> PolicyResponse {
        if tag != CommandTag::Hotkey && chord.is_some() {
            let _ = self.record("decision", "denied invalid_hotkey", BTreeMap::new());
            return denied(id, vec!["invalid_hotkey".into()]);
        }
        if let Some(chord) = chord.as_deref() {
            if !is_canonical_hotkey(chord) {
                let _ = self.record("decision", "denied invalid_hotkey", BTreeMap::new());
                return denied(id, vec!["invalid_hotkey".into()]);
            }
        }
        let mut fields = BTreeMap::new();
        fields.insert("tag".into(), json!(tag_name(tag)));
        if let Some(chord) = chord.as_deref() {
            fields.insert("chord".into(), json!(chord));
        }
        if self.record("command", "local command", fields).is_err() {
            return audit_failed(id);
        }
        PolicyResponse::Noted { id }
    }

    fn audit_check(&mut self, id: String) -> PolicyResponse {
        if let Err(err) = self.audit.verify_chain() {
            return error_response(id, &err.to_string());
        }
        let entries = self.audit.entries();
        let mut fields = BTreeMap::new();
        fields.insert("entries".into(), json!(entries));
        if self.record("command", "audit check", fields).is_err() {
            return audit_failed(id);
        }
        PolicyResponse::AuditOk { id, entries }
    }

    fn views(&self) -> Vec<PrivacyView> {
        let mut views = seed_views();
        for extra in &self.profile.extra_never_capture {
            views.push(PrivacyView {
                id: extra.id.clone(),
                category: "lane".into(),
                kind: match extra.kind {
                    PrivacyMatchKind::Process => "process".into(),
                    PrivacyMatchKind::Title => "title".into(),
                },
                pattern: extra.pattern.clone(),
                locked: false,
            });
        }
        views
    }

    fn reverify(&mut self, context: &ActionContext) -> Result<(), Vec<String>> {
        match self.probe.read() {
            crate::probe::ProbeRead::Unavailable => Ok(()),
            crate::probe::ProbeRead::Failed => Err(vec!["target_unverified".into()]),
            crate::probe::ProbeRead::Ready(live) => {
                if let Some(rule_id) = self.match_privacy(&live.process, &live.title) {
                    return Err(vec!["never_capture".into(), rule_id]);
                }
                let same = live.process.eq_ignore_ascii_case(context.foreground_process.trim())
                    && live.title.eq_ignore_ascii_case(context.window_title.trim());
                if same {
                    Ok(())
                } else {
                    Err(vec!["target_changed".into()])
                }
            }
        }
    }

    fn deny_reverify(
        &mut self,
        id: String,
        action: &DesktopAction,
        reasons: Vec<String>,
    ) -> PolicyResponse {
        let mut fields = kind_fields(action);
        if let Some(reason) = reasons.first() {
            if reason.chars().count() <= 40 {
                fields.insert("reason".into(), json!(reason));
            }
        }
        if let Some(rule) = reasons
            .iter()
            .find(|item| item.starts_with("seed.") || item.starts_with("lane-"))
        {
            fields.insert("rule_id".into(), json!(rule));
        }
        let _ = self.record("decision", "denied target recheck", fields);
        denied(id, reasons)
    }

    fn match_privacy(&self, process: &str, title: &str) -> Option<String> {
        if let Some(hit) = nisdive_schema::match_seed(process, title) {
            return Some(hit.rule_id);
        }
        for extra in &self.profile.extra_never_capture {
            let field = match extra.kind {
                PrivacyMatchKind::Process => process,
                PrivacyMatchKind::Title => title,
            };
            if contains_bounded(field, &extra.pattern) {
                return Some(extra.id.clone());
            }
        }
        None
    }

    fn record(
        &mut self,
        kind: &str,
        summary: &str,
        fields: BTreeMap<String, Value>,
    ) -> Result<u64, PolicyError> {
        self.audit.record(kind, summary, fields)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = store::save_profile(&self.home, &self.profile);
    }
}

pub fn parts_with_defaults(
    home: PathBuf,
    lane: LaneId,
    clock: Arc<dyn Clock>,
    tokens: Box<dyn TokenSource>,
    executor: Box<dyn Executor>,
) -> EngineParts {
    EngineParts {
        home,
        lane,
        clock,
        tokens,
        executor,
        redaction: Box::new(DefaultRedactionHook),
        probe: Box::new(NoProbe),
        network_seal: "unsealed:not-set".into(),
    }
}

fn short_reason(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 40
        || trimmed.chars().any(|c| !(c.is_ascii_lowercase() || c == '_'))
    {
        "input_failed".into()
    } else {
        trimmed.to_string()
    }
}

fn frame_for(action: &DesktopAction, context: &ActionContext) -> CapturedFrame {
    let (width, height) = match action {
        DesktopAction::CopyRegion { width, height, .. } => (*width, *height),
        _ => (0, 0),
    };
    CapturedFrame {
        process: context.foreground_process.clone(),
        window_title: context.window_title.clone(),
        width,
        height,
        pixels: None,
    }
}

fn kind_fields(action: &DesktopAction) -> BTreeMap<String, Value> {
    let mut fields = BTreeMap::new();
    fields.insert("action_kind".into(), json!(action.kind_name()));
    fields
}

fn reason_fields(action: &DesktopAction, reason: &str) -> BTreeMap<String, Value> {
    let mut fields = kind_fields(action);
    fields.insert("reason".into(), json!(reason));
    fields
}

fn denied(id: String, reasons: Vec<String>) -> PolicyResponse {
    PolicyResponse::Denied { id, reasons }
}

fn error_response(id: impl Into<String>, message: &str) -> PolicyResponse {
    PolicyResponse::Error {
        id: id.into(),
        message: message.to_string(),
    }
}

fn audit_failed(id: String) -> PolicyResponse {
    error_response(
        id,
        "The audit log could not be written, so NisDive did not authorize the action.",
    )
}

fn clean_id(id: &str) -> String {
    let ok = !id.is_empty()
        && id.len() <= 80
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        id.to_string()
    } else {
        "invalid-id".into()
    }
}

fn millis_u64(ms: u128) -> u64 {
    u64::try_from(ms).unwrap_or(u64::MAX)
}

fn token_shape_ok(token: &str) -> bool {
    token.len() == TOKEN_LEN && token.chars().all(|c| TOKEN_ALPHABET.contains(c))
}

fn tokens_match(expected: &str, given: &str) -> bool {
    if given.len() > 16 || expected.len() > 16 {
        return false;
    }
    let a = expected.trim().as_bytes();
    let b = given.trim().as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in a.iter().zip(b.iter()) {
        diff |= left.to_ascii_uppercase() ^ right.to_ascii_uppercase();
    }
    diff == 0
}

fn normalize_pattern(pattern: &str) -> Result<String, ()> {
    let pattern = pattern.trim().to_ascii_lowercase();
    let count = pattern.chars().count();
    if !(3..=80).contains(&count) {
        return Err(());
    }
    if pattern
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '.' || c == '-' || c == '_')
    {
        Ok(pattern)
    } else {
        Err(())
    }
}

fn valid_rule_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' || c == '_'
        })
}

fn tag_name(tag: CommandTag) -> &'static str {
    match tag {
        CommandTag::Help => "help",
        CommandTag::Status => "status",
        CommandTag::Privacy => "privacy",
        CommandTag::Stop => "stop",
        CommandTag::Kill => "kill",
        CommandTag::Lane => "lane",
        CommandTag::Hotkey => "hotkey",
        CommandTag::Drill => "drill",
        CommandTag::Audit => "audit",
        CommandTag::Quit => "quit",
        CommandTag::Unknown => "unknown",
    }
}
