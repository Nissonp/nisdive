use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use nisdive_policy::{
    parts_with_defaults, ActionContext, AuditSink, CaptureVerdict, CapturedFrame, CommandTag,
    ConfirmationOrigin, DeferredExecutor, DesktopAction, DispatchReport, Engine, EngineParts,
    FileAudit, LaneId, ManualClock, PolicyError, PolicyRequest, PolicyResponse, PrivacyMatchKind,
    RecordingExecutor, RedactionHook, RedactionOutcome, RiskName, ScriptedTokens,
};
use serde_json::Value;

struct Lab {
    home: PathBuf,
    engine: Engine,
    exec: Arc<Mutex<RecordingExecutor>>,
    clock: Arc<ManualClock>,
}

impl Lab {
    fn open(tokens: &[&str]) -> Self {
        let home = temp_dir();
        let clock = Arc::new(ManualClock::new(1_700_000_000_000));
        let exec = Arc::new(Mutex::new(RecordingExecutor::default()));
        let parts = parts_with_defaults(
            home.clone(),
            LaneId::Personal,
            clock.clone(),
            Box::new(ScriptedTokens::new(tokens.iter().copied())),
            Box::new(exec.clone()),
        );
        let engine = Engine::open(parts).unwrap();
        Self {
            home,
            engine,
            exec,
            clock,
        }
    }

    fn calls(&self) -> usize {
        self.exec.lock().expect("exec").calls.len()
    }

    fn propose(&mut self, action: DesktopAction, context: ActionContext) -> PolicyResponse {
        self.engine.handle(PolicyRequest::Propose {
            id: "p".into(),
            lane: self.engine.active_lane(),
            epoch: self.engine.epoch(),
            action,
            context,
        })
    }

    fn confirm(&mut self, challenge_id: &str, token: &str) -> PolicyResponse {
        self.engine.handle(PolicyRequest::Confirm {
            id: "c".into(),
            lane: self.engine.active_lane(),
            challenge_id: challenge_id.into(),
            token: token.into(),
            origin: ConfirmationOrigin::PhysicalKeyboard,
        })
    }

    fn audit_text(&self) -> String {
        fs::read_to_string(self.engine.audit_location()).unwrap_or_default()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

struct SpyHook {
    release_blocked: bool,
    calls: Arc<Mutex<u32>>,
}

impl RedactionHook for SpyHook {
    fn redact(&mut self, _frame: &CapturedFrame, verdict: &CaptureVerdict) -> RedactionOutcome {
        *self.calls.lock().expect("hook") += 1;
        if self.release_blocked || matches!(verdict, CaptureVerdict::Allowed) {
            RedactionOutcome::Released { redacted: false }
        } else {
            RedactionOutcome::Withheld {
                reason: "blocked".into(),
            }
        }
    }
}

struct FailSink {
    inner: FileAudit,
}

impl AuditSink for FailSink {
    fn record(
        &mut self,
        _kind: &str,
        _summary: &str,
        _fields: std::collections::BTreeMap<String, Value>,
    ) -> Result<u64, PolicyError> {
        let _ = &self.inner;
        Err(PolicyError::Audit("forced failure".into()))
    }
    fn entries(&self) -> u64 {
        self.inner.entries()
    }
    fn verify_chain(&self) -> Result<(), PolicyError> {
        self.inner.verify_chain()
    }
    fn location(&self) -> &Path {
        self.inner.location()
    }
}

fn ctx(process: &str, title: &str, control: &str, named: bool) -> ActionContext {
    ActionContext {
        foreground_process: process.into(),
        window_title: title.into(),
        control_name: control.into(),
        target_named: named,
    }
}

fn notepad() -> ActionContext {
    ctx("notepad.exe", "Untitled - Notepad", "Text Editor", true)
}

fn click(x: i32, y: i32) -> DesktopAction {
    DesktopAction::Click { x, y }
}

#[test]
fn low_risk_click_is_authorized_and_reaches_the_executor_once() {
    let mut lab = Lab::open(&[]);
    let response = lab.propose(click(4, 4), notepad());
    match response {
        PolicyResponse::Allowed { risk, dispatch, .. } => {
            assert_eq!(risk, RiskName::Standard);
            assert!(matches!(dispatch, DispatchReport::Performed));
        }
        other => panic!("expected allow, got {other:?}"),
    }
    assert_eq!(lab.calls(), 1);
}

#[test]
fn backspace_is_not_a_file_delete() {
    let mut lab = Lab::open(&[]);
    let response = lab.propose(
        DesktopAction::Press {
            keys: vec!["backspace".into()],
        },
        notepad(),
    );
    assert!(matches!(response, PolicyResponse::Allowed { .. }));
    assert_eq!(lab.calls(), 1);
}

#[test]
fn payment_send_delete_and_settings_need_a_physical_token() {
    let cases = [
        (
            click(1, 1),
            ctx("msedge.exe", "Order review", "Pay now", true),
            "risk_payment",
        ),
        (
            click(1, 1),
            ctx("OUTLOOK.EXE", "Inbox", "Send", true),
            "risk_send",
        ),
        (
            DesktopAction::Press {
                keys: vec!["delete".into()],
            },
            ctx("explorer.exe", "Documents", "", true),
            "risk_delete",
        ),
        (
            click(1, 1),
            ctx(
                "SystemSettings.exe",
                "Windows Security",
                "security settings",
                true,
            ),
            "risk_settings",
        ),
        (
            click(1, 1),
            ctx("notepad.exe", "Untitled", "", false),
            "risk_unreadable",
        ),
    ];
    for (action, context, reason) in cases {
        let mut lab = Lab::open(&["ABCDEF"]);
        let response = lab.propose(action, context);
        match response {
            PolicyResponse::ApprovalRequired { reasons, .. } => {
                assert!(reasons.iter().any(|item| item == reason), "{reasons:?}");
            }
            other => panic!("{reason} should ask, got {other:?}"),
        }
        assert_eq!(lab.calls(), 0, "{reason} must not run before confirmation");
    }
}

#[test]
fn wrong_expired_reused_and_lowercase_tokens() {
    let mut lab = Lab::open(&["ABCDEF"]);
    let first = lab.propose(
        click(1, 1),
        ctx("msedge.exe", "Order review", "Pay now", true),
    );
    let PolicyResponse::ApprovalRequired { challenge_id, .. } = first else {
        panic!("expected a challenge");
    };
    let wrong = lab.confirm(&challenge_id, "ZZZZZZ");
    assert!(
        matches!(wrong, PolicyResponse::Denied { reasons, .. } if reasons[0] == "token_mismatch")
    );
    assert_eq!(lab.calls(), 0);
    let typed = lab.confirm(&challenge_id, "abcdef");
    assert!(matches!(typed, PolicyResponse::Confirmed { .. }));
    assert_eq!(lab.calls(), 1);
    let again = lab.confirm(&challenge_id, "ABCDEF");
    assert!(
        matches!(again, PolicyResponse::Denied { reasons, .. } if reasons[0] == "challenge_unknown")
    );

    let mut expired = Lab::open(&["ABCDEF"]);
    let pending = expired.propose(
        click(2, 2),
        ctx("msedge.exe", "Checkout", "Place order", true),
    );
    let PolicyResponse::ApprovalRequired { challenge_id, .. } = pending else {
        panic!("expected a challenge");
    };
    expired.clock.advance(60_000);
    let late = expired.confirm(&challenge_id, "ABCDEF");
    assert!(
        matches!(late, PolicyResponse::Denied { reasons, .. } if reasons[0] == "token_expired")
    );
    assert_eq!(expired.calls(), 0);
}

#[test]
fn five_bad_tokens_burn_the_challenge() {
    let mut lab = Lab::open(&["ABCDEF"]);
    let pending = lab.propose(
        click(1, 1),
        ctx("explorer.exe", "Documents", "Delete", true),
    );
    let PolicyResponse::ApprovalRequired { challenge_id, .. } = pending else {
        panic!("expected a challenge");
    };
    for _ in 0..4 {
        let response = lab.confirm(&challenge_id, "QQQQQQ");
        assert!(
            matches!(response, PolicyResponse::Denied { reasons, .. } if reasons[0] == "token_mismatch")
        );
    }
    let burned = lab.confirm(&challenge_id, "QQQQQQ");
    assert!(
        matches!(burned, PolicyResponse::Denied { reasons, .. } if reasons[0] == "challenge_burned")
    );
    let after = lab.confirm(&challenge_id, "ABCDEF");
    assert!(
        matches!(after, PolicyResponse::Denied { reasons, .. } if reasons[0] == "challenge_unknown")
    );
    assert_eq!(lab.calls(), 0);
}

#[test]
fn a_newer_hard_action_replaces_the_old_challenge() {
    let mut lab = Lab::open(&["ABCDEF", "ZZZZZZ"]);
    let first = lab.propose(
        click(1, 1),
        ctx("msedge.exe", "Order review", "Pay now", true),
    );
    let PolicyResponse::ApprovalRequired {
        challenge_id: old, ..
    } = first
    else {
        panic!("first challenge");
    };
    let second = lab.propose(click(3, 3), ctx("OUTLOOK.EXE", "Inbox", "Send", true));
    let PolicyResponse::ApprovalRequired {
        challenge_id: new, ..
    } = second
    else {
        panic!("second challenge");
    };
    assert_ne!(old, new);
    let stale = lab.confirm(&old, "ABCDEF");
    assert!(matches!(stale, PolicyResponse::Denied { .. }));
    let ok = lab.confirm(&new, "ZZZZZZ");
    assert!(matches!(ok, PolicyResponse::Confirmed { .. }));
    assert_eq!(lab.calls(), 1);
    let executed = lab.exec.lock().unwrap().calls[0].clone();
    assert_eq!(executed, click(3, 3));
}

#[test]
fn shell_terminal_and_security_sequence_cannot_be_approved() {
    let mut lab = Lab::open(&["ABCDEF"]);
    let shell = lab.propose(
        DesktopAction::Open {
            target: "cmd.exe".into(),
        },
        ctx("explorer.exe", "Desktop", "", true),
    );
    assert!(
        matches!(shell, PolicyResponse::Denied { reasons, .. } if reasons[0] == "shell_denied")
    );
    let terminal = lab.propose(
        DesktopAction::Type { text: "dir".into() },
        ctx("powershell.exe", "Windows PowerShell", "", true),
    );
    assert!(
        matches!(terminal, PolicyResponse::Denied { reasons, .. } if reasons[0] == "terminal_denied")
    );
    let cad = lab.propose(
        DesktopAction::Press {
            keys: vec!["ctrl".into(), "alt".into(), "delete".into()],
        },
        notepad(),
    );
    assert!(
        matches!(cad, PolicyResponse::Denied { reasons, .. } if reasons[0] == "security_sequence_denied")
    );
    assert_eq!(lab.calls(), 0);
}

#[test]
fn never_capture_blocks_banking_healthcare_and_password_managers() {
    let windows = [
        ("MyChart.exe", "Calendar"),
        ("chrome.exe", "Patient Portal — Schedule"),
        ("1Password.exe", "Vault"),
        ("Bitwarden.exe", "Bitwarden"),
        ("KeePassXC.exe", "Database"),
        ("msedge.exe", "Bank of America - Sign in"),
        ("chrome.exe", "Chase Bank - Credit Card"),
        ("chrome.exe", "Wells Fargo - Accounts"),
        ("paypal.exe", "PayPal - Send"),
    ];
    for (process, title) in windows {
        let mut lab = Lab::open(&["ABCDEF"]);
        let response = lab.propose(
            DesktopAction::CopyRegion {
                x: 0,
                y: 0,
                width: 20,
                height: 20,
            },
            ctx(process, title, "Pay now", true),
        );
        match response {
            PolicyResponse::Denied { reasons, .. } => {
                assert_eq!(reasons[0], "never_capture", "{process} {title}");
                assert!(reasons[1].starts_with("seed."));
            }
            other => panic!("{process} should be blocked, got {other:?}"),
        }
        assert_eq!(lab.calls(), 0);
        let confirm = lab.confirm("c-1", "ABCDEF");
        assert!(matches!(confirm, PolicyResponse::Denied { .. }));
        assert!(!lab.audit_text().contains(title));
        assert!(!lab.audit_text().contains("PATIENT"));
    }
}

#[test]
fn ordinary_windows_are_not_caught_by_the_seed_list() {
    let mut lab = Lab::open(&[]);
    let response = lab.propose(
        click(1, 1),
        ctx("notepad.exe", "citation draft", "Save", true),
    );
    assert!(matches!(response, PolicyResponse::Allowed { .. }));
    let embankment = lab.propose(
        click(1, 1),
        ctx("photos.exe", "embankment photos", "View", true),
    );
    assert!(matches!(embankment, PolicyResponse::Allowed { .. }));
}

#[test]
fn a_hook_cannot_override_never_capture() {
    let home = temp_dir();
    let calls = Arc::new(Mutex::new(0u32));
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let exec = Arc::new(Mutex::new(RecordingExecutor::default()));
    let mut parts = parts_with_defaults(
        home.clone(),
        LaneId::Personal,
        clock,
        Box::new(ScriptedTokens::new(["ABCDEF"])),
        Box::new(exec.clone()),
    );
    parts.redaction = Box::new(SpyHook {
        release_blocked: true,
        calls: calls.clone(),
    });
    let mut engine = Engine::open(parts).unwrap();
    let response = engine.handle(PolicyRequest::Propose {
        id: "p".into(),
        lane: LaneId::Personal,
        epoch: 0,
        action: DesktopAction::CopyRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        },
        context: ctx("MyChart.exe", "PATIENT-CONFIDENTIAL-ZZZ", "", true),
    });
    assert!(
        matches!(response, PolicyResponse::Denied { reasons, .. } if reasons[0] == "never_capture")
    );
    assert_eq!(*calls.lock().unwrap(), 1);
    assert_eq!(exec.lock().unwrap().calls.len(), 0);
    let audit = fs::read_to_string(engine.audit_location()).unwrap();
    assert!(audit.contains("hook_override_rejected"));
    assert!(!audit.contains("PATIENT-CONFIDENTIAL-ZZZ"));
    drop(engine);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn secrets_and_tokens_never_land_in_the_audit_log() {
    let mut lab = Lab::open(&["ABCDEF"]);
    let _ = lab.propose(
        DesktopAction::Type {
            text: "super-secret-password-QQQ".into(),
        },
        ctx(
            "notepad.exe",
            "PATIENT-CONFIDENTIAL-ZZZ",
            "Text Editor",
            true,
        ),
    );
    let pending = lab.propose(
        click(1, 1),
        ctx("msedge.exe", "Order review", "Pay now", true),
    );
    let PolicyResponse::ApprovalRequired {
        challenge_id,
        display_token,
        ..
    } = pending
    else {
        panic!("expected approval");
    };
    assert_eq!(display_token, "ABCDEF");
    let _ = lab.confirm(&challenge_id, "ABCDEF");
    let audit = lab.audit_text();
    assert!(!audit.contains("super-secret-password-QQQ"));
    assert!(!audit.contains("PATIENT-CONFIDENTIAL-ZZZ"));
    assert!(!audit.contains("ABCDEF"));
    assert!(audit.contains("\"chars\""));
}

#[test]
fn kill_switch_clears_a_challenge_and_bumps_epoch() {
    let mut lab = Lab::open(&["ABCDEF"]);
    let pending = lab.propose(
        click(1, 1),
        ctx("msedge.exe", "Order review", "Pay now", true),
    );
    let PolicyResponse::ApprovalRequired { challenge_id, .. } = pending else {
        panic!("expected approval");
    };
    let killed = lab.engine.handle(PolicyRequest::Kill {
        id: "k".into(),
        lane: LaneId::Projects,
    });
    match killed {
        PolicyResponse::Killed { epoch, .. } => assert_eq!(epoch, 1),
        other => panic!("expected kill, got {other:?}"),
    }
    let late = lab.confirm(&challenge_id, "ABCDEF");
    assert!(
        matches!(late, PolicyResponse::Denied { reasons, .. } if reasons[0] == "challenge_unknown")
    );
    let stale = lab.engine.handle(PolicyRequest::Propose {
        id: "stale".into(),
        lane: LaneId::Personal,
        epoch: 0,
        action: click(1, 1),
        context: notepad(),
    });
    assert!(matches!(stale, PolicyResponse::Denied { reasons, .. } if reasons[0] == "stale_epoch"));
    assert_eq!(lab.calls(), 0);
}

#[test]
fn lanes_do_not_share_privacy_additions_or_audit_files() {
    let mut lab = Lab::open(&[]);
    let added = lab.engine.handle(PolicyRequest::PrivacyAdd {
        id: "add".into(),
        lane: LaneId::Personal,
        kind: PrivacyMatchKind::Title,
        pattern: "personal-only-clinic".into(),
    });
    assert!(matches!(added, PolicyResponse::Privacy { .. }));
    let personal_audit = lab.engine.audit_location().to_path_buf();
    let switched = lab.engine.handle(PolicyRequest::SwitchLane {
        id: "sw".into(),
        lane: LaneId::Personal,
        target: LaneId::Projects,
    });
    assert!(matches!(
        switched,
        PolicyResponse::LaneSwitched {
            lane: LaneId::Projects,
            ..
        }
    ));
    let projects = lab.engine.handle(PolicyRequest::Privacy {
        id: "list".into(),
        lane: LaneId::Projects,
    });
    match projects {
        PolicyResponse::Privacy { rules, .. } => {
            assert!(rules
                .iter()
                .all(|rule| rule.pattern != "personal-only-clinic"));
        }
        other => panic!("expected privacy list, got {other:?}"),
    }
    let crossed = lab.engine.handle(PolicyRequest::Privacy {
        id: "nope".into(),
        lane: LaneId::Personal,
    });
    assert!(
        matches!(crossed, PolicyResponse::Denied { reasons, .. } if reasons[0] == "lane_mismatch")
    );
    let personal_profile =
        fs::read_to_string(lab.home.join("lanes/personal/profile.json")).unwrap();
    let projects_profile =
        fs::read_to_string(lab.home.join("lanes/projects/profile.json")).unwrap_or_default();
    assert!(personal_profile.contains("personal-only-clinic"));
    assert!(!projects_profile.contains("personal-only-clinic"));
    let personal_log = fs::read_to_string(&personal_audit).unwrap();
    let projects_log = fs::read_to_string(lab.engine.audit_location()).unwrap();
    assert!(personal_log.contains("left lane"));
    assert!(projects_log.contains("entered lane"));
    assert!(!projects_log.contains("personal-only-clinic"));
    let locked = lab.engine.handle(PolicyRequest::PrivacyRemove {
        id: "rm".into(),
        lane: LaneId::Projects,
        rule_id: "seed.clinical.ehr".into(),
    });
    assert!(
        matches!(locked, PolicyResponse::Denied { reasons, .. } if reasons[0] == "seed_rule_locked")
    );
}

#[test]
fn audit_chain_detects_tampering_and_refuses_to_continue() {
    let home = temp_dir();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let mut engine = Engine::open(parts_with_defaults(
        home.clone(),
        LaneId::Personal,
        clock.clone(),
        Box::new(ScriptedTokens::new(Vec::<String>::new())),
        Box::new(DeferredExecutor),
    ))
    .unwrap();
    let _ = engine.handle(PolicyRequest::Status {
        id: "s1".into(),
        lane: LaneId::Personal,
    });
    let _ = engine.handle(PolicyRequest::Status {
        id: "s2".into(),
        lane: LaneId::Personal,
    });
    let path = engine.audit_location().to_path_buf();
    let original = fs::read_to_string(&path).unwrap();
    let mut lines: Vec<_> = original.lines().filter(|line| !line.is_empty()).collect();
    assert!(lines.len() >= 2);
    let first = lines[0].to_string();
    drop(engine);
    let mut record: Value = serde_json::from_str(lines[1]).unwrap();
    record["hash"] = Value::String("deadbeef".into());
    lines[1] = Box::leak(serde_json::to_string(&record).unwrap().into_boxed_str());
    fs::write(&path, format!("{}\n{}\n", first, lines[1])).unwrap();
    let opened = Engine::open(parts_with_defaults(
        home.clone(),
        LaneId::Personal,
        clock,
        Box::new(ScriptedTokens::new(Vec::<String>::new())),
        Box::new(DeferredExecutor),
    ));
    match opened {
        Err(err) => assert!(err.to_string().contains("audit log")),
        Ok(_) => panic!("a tampered audit log must not open"),
    }
    let after = fs::read_to_string(&path).unwrap();
    assert!(after.contains("deadbeef"));
    assert!(!after.contains("rewritten-by-nisdive"));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn a_failed_audit_write_does_not_execute() {
    let home = temp_dir();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let inner = FileAudit::open(&home, LaneId::Personal, clock.clone()).unwrap();
    let exec = Arc::new(Mutex::new(RecordingExecutor::default()));
    let parts = EngineParts {
        home: home.clone(),
        lane: LaneId::Personal,
        clock,
        tokens: Box::new(ScriptedTokens::new(["ABCDEF"])),
        executor: Box::new(exec.clone()),
        redaction: Box::new(nisdive_policy::DefaultRedactionHook),
        probe: Box::new(nisdive_policy::NoProbe),
        network_seal: "test".into(),
    };
    let mut engine = Engine::with_audit(parts, Box::new(FailSink { inner })).unwrap();
    let response = engine.handle(PolicyRequest::Propose {
        id: "p".into(),
        lane: LaneId::Personal,
        epoch: 0,
        action: click(1, 1),
        context: notepad(),
    });
    assert!(matches!(response, PolicyResponse::Error { .. }));
    assert!(exec.lock().unwrap().calls.is_empty());
    drop(engine);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn invalid_hotkey_text_is_not_copied_into_the_audit() {
    let mut lab = Lab::open(&[]);
    let response = lab.engine.handle(PolicyRequest::NoteCommand {
        id: "h".into(),
        lane: LaneId::Personal,
        tag: CommandTag::Hotkey,
        chord: Some("SECRET-CHORD-VALUE".into()),
    });
    assert!(
        matches!(response, PolicyResponse::Denied { reasons, .. } if reasons[0] == "invalid_hotkey")
    );
    assert!(!lab.audit_text().contains("SECRET-CHORD-VALUE"));
}

#[test]
fn deferred_executor_does_not_pretend_to_perform_input() {
    let home = temp_dir();
    let mut engine = Engine::open(parts_with_defaults(
        home.clone(),
        LaneId::Default,
        Arc::new(ManualClock::new(1_700_000_000_000)),
        Box::new(ScriptedTokens::new(Vec::<String>::new())),
        Box::new(DeferredExecutor),
    ))
    .unwrap();
    let response = engine.handle(PolicyRequest::Propose {
        id: "p".into(),
        lane: LaneId::Default,
        epoch: 0,
        action: DesktopAction::Wait { millis: 10 },
        context: ctx("notepad.exe", "Untitled", "", true),
    });
    match response {
        PolicyResponse::Allowed {
            risk: RiskName::Low,
            dispatch: DispatchReport::Deferred { .. },
            ..
        } => {}
        other => panic!("expected deferred allow, got {other:?}"),
    }
    drop(engine);
    let _ = fs::remove_dir_all(home);
}

fn temp_dir() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("nisdive-policy-{nanos}-{n}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}
