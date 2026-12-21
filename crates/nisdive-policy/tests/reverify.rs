use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use nisdive_policy::{
    parts_with_defaults, ActionContext, ConfirmationOrigin, DesktopAction, Engine, LaneId,
    LiveWindow, ManualClock, MockDesktop, MockEffect, PolicyRequest, PolicyResponse, ProbeRead,
    ScriptedProbe, ScriptedTokens,
};

fn home() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nisdive-reverify-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn notepad() -> ActionContext {
    ActionContext {
        foreground_process: "notepad.exe".into(),
        window_title: "Untitled - Notepad".into(),
        control_name: "Save".into(),
        target_named: true,
    }
}

fn click() -> DesktopAction {
    DesktopAction::Click { x: 12, y: 18 }
}

fn engine(
    dir: &std::path::Path,
    probe: ScriptedProbe,
    desktop: Arc<Mutex<MockDesktop>>,
) -> Engine {
    let mut parts = parts_with_defaults(
        dir.to_path_buf(),
        LaneId::Personal,
        Arc::new(ManualClock::new(1_700_000_000_000)),
        Box::new(ScriptedTokens::new(["ABCDEF"])),
        Box::new(desktop),
    );
    parts.probe = Box::new(probe);
    Engine::open(parts).unwrap()
}

fn propose(engine: &mut Engine, context: ActionContext) -> PolicyResponse {
    engine.handle(PolicyRequest::Propose {
        id: "p".into(),
        lane: engine.active_lane(),
        epoch: engine.epoch(),
        action: click(),
        context,
    })
}

#[test]
fn a_window_switch_aborts_before_the_click() {
    let dir = home();
    let probe = ScriptedProbe::new([ProbeRead::Ready(LiveWindow {
        process: "chrome.exe".into(),
        title: "Other".into(),
    })]);
    let desktop = Arc::new(Mutex::new(MockDesktop::default()));
    let mut engine = engine(&dir, probe, desktop.clone());
    let response = propose(&mut engine, notepad());
    match response {
        PolicyResponse::Denied { reasons, .. } => {
            assert!(reasons.iter().any(|reason| reason == "target_changed"));
        }
        other => panic!("expected denial, got {other:?}"),
    }
    assert!(desktop.lock().unwrap().effects.is_empty());
    let audit = fs::read_to_string(engine.audit_location()).unwrap();
    assert!(!audit.contains("Other"));
    assert!(!audit.contains("Untitled"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_live_never_capture_window_aborts_even_when_the_context_was_safe() {
    let dir = home();
    let probe = ScriptedProbe::new([ProbeRead::Ready(LiveWindow {
        process: "chrome.exe".into(),
        title: "Chase Bank".into(),
    })]);
    let desktop = Arc::new(Mutex::new(MockDesktop::default()));
    let mut engine = engine(&dir, probe, desktop.clone());
    let response = propose(&mut engine, notepad());
    match response {
        PolicyResponse::Denied { reasons, .. } => {
            assert!(reasons.iter().any(|reason| reason == "never_capture"));
            assert!(reasons.iter().any(|reason| reason.starts_with("seed.")));
        }
        other => panic!("expected never-capture, got {other:?}"),
    }
    assert!(desktop.lock().unwrap().effects.is_empty());
    let audit = fs::read_to_string(engine.audit_location()).unwrap();
    assert!(!audit.contains("Chase Bank"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_matching_probe_lets_the_mock_desktop_record_the_click() {
    let dir = home();
    let probe = ScriptedProbe::new([ProbeRead::Ready(LiveWindow {
        process: "notepad.exe".into(),
        title: "Untitled - Notepad".into(),
    })]);
    let desktop = Arc::new(Mutex::new(MockDesktop {
        require_window: Some(("notepad.exe".into(), "Untitled - Notepad".into())),
        ..MockDesktop::default()
    }));
    let mut engine = engine(&dir, probe, desktop.clone());
    let response = propose(&mut engine, notepad());
    assert!(matches!(response, PolicyResponse::Allowed { .. }), "{response:?}");
    assert!(matches!(
        desktop.lock().unwrap().effects.as_slice(),
        [MockEffect::Clicked { x: 12, y: 18, .. }]
    ));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn confirm_rechecks_the_window_before_accepting_the_code() {
    let dir = home();
    let probe = ScriptedProbe::new([
        ProbeRead::Ready(LiveWindow {
            process: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
        }),
        ProbeRead::Ready(LiveWindow {
            process: "notepad.exe".into(),
            title: "A different note".into(),
        }),
    ]);
    let desktop = Arc::new(Mutex::new(MockDesktop::default()));
    let mut engine = engine(&dir, probe, desktop.clone());
    let unnamed = ActionContext {
        target_named: false,
        control_name: String::new(),
        ..notepad()
    };
    let issued = propose(&mut engine, unnamed);
    let PolicyResponse::ApprovalRequired { challenge_id, display_token, .. } = issued else {
        panic!("expected a confirmation, got {issued:?}");
    };
    let confirmed = engine.handle(PolicyRequest::Confirm {
        id: "c".into(),
        lane: engine.active_lane(),
        challenge_id,
        token: display_token,
        origin: ConfirmationOrigin::PhysicalKeyboard,
    });
    match confirmed {
        PolicyResponse::Denied { reasons, .. } => {
            assert!(reasons.iter().any(|reason| reason == "target_changed"));
        }
        other => panic!("expected target_changed, got {other:?}"),
    }
    assert!(desktop.lock().unwrap().effects.is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn the_mock_executor_applies_every_action_kind() {
    let mut desktop = MockDesktop::default();
    let grant = nisdive_policy::ExecutionGrant {
        decision_id: "d".into(),
        lane: LaneId::Personal,
        risk: "standard".into(),
        expected_process: "notepad.exe".into(),
        expected_title: "Untitled - Notepad".into(),
    };
    let actions = [
        DesktopAction::Open { target: "notes.txt".into() },
        DesktopAction::Move { x: 3, y: 4 },
        DesktopAction::Click { x: 3, y: 4 },
        DesktopAction::DoubleClick { x: 5, y: 6 },
        DesktopAction::RightClick { x: 7, y: 8 },
        DesktopAction::Scroll { x: 1, y: 2, dx: 0, dy: 3 },
        DesktopAction::Press { keys: vec!["ctrl".into(), "c".into()] },
        DesktopAction::Type { text: "hello".into() },
        DesktopAction::Label { x: 1, y: 1, text: "here".into() },
        DesktopAction::Box { x: 1, y: 1, width: 4, height: 4 },
        DesktopAction::Line { x1: 0, y1: 0, x2: 2, y2: 2 },
        DesktopAction::CopyRegion { x: 0, y: 0, width: 8, height: 8 },
        DesktopAction::Record { seconds: 1 },
        DesktopAction::Wait { millis: 10 },
    ];
    for action in &actions {
        let report = nisdive_policy::Executor::execute(&mut desktop, action, &grant);
        assert!(matches!(report, nisdive_policy::DispatchReport::Performed));
    }
    assert_eq!(desktop.effects.len(), 14);
    assert_eq!(desktop.pointer_x, 1);
    assert_eq!(desktop.pointer_y, 2);
    assert!(desktop.effects.iter().any(|effect| matches!(
        effect,
        MockEffect::Clicked {
            x: 7,
            y: 8,
            button: "right",
            ..
        }
    )));
    assert_eq!(desktop.typed, vec!["hello".to_string()]);
    assert!(matches!(desktop.effects[0], MockEffect::Opened(_)));
    assert!(matches!(desktop.effects[5], MockEffect::Scrolled { dy: 3, .. }));
}
