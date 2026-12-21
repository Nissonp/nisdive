use std::fs;
use std::sync::{Arc, Mutex};

use nisdive_perception::{
    action_context, observe, CaptureTarget, ChangeDetector, Monitor, Observation, Rect, Scene,
    SceneWindow, UiNode,
};
use nisdive_planner::{Planner, PlannerConfig, Provider, SpyTransport};
use nisdive_policy::{
    parts_with_defaults, ActionContext, Engine, LaneId, LiveWindow, ManualClock, MockDesktop,
    MockEffect, PolicyRequest, PolicyResponse, ProbeRead, ScriptedProbe, ScriptedTokens,
};
use nisdive_schema::DesktopAction;
use nisdive_shell_core::ShellState;

fn notepad_scene() -> Scene {
    Scene {
        monitors: vec![Monitor {
            id: 1,
            bounds: Rect::new(0, 0, 80, 40),
            primary: true,
            fill: [16, 32, 41, 255],
        }],
        windows: vec![SceneWindow {
            id: 1,
            process: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
            bounds: Rect::new(0, 0, 80, 40),
            fill: [246, 241, 231, 255],
            elements: vec![UiNode {
                role: "button".into(),
                name: "Save".into(),
                bounds: Rect::new(8, 8, 20, 12),
                window_id: 1,
            }],
            words: Vec::new(),
        }],
        focused: 1,
    }
}

#[test]
fn observe_redact_plan_gate_and_verify() {
    let scene = notepad_scene();
    let mut detector = ChangeDetector::new(16);
    let first = observe(&scene, CaptureTarget::Desktop, &[], &mut detector).unwrap();
    let Observation::Ready(view) = first else {
        panic!("notepad should be observable");
    };
    assert!(view.untrusted_text().contains("Save"));

    let config = PlannerConfig {
        v: 1,
        provider: Provider::Ollama,
        base_url: "http://127.0.0.1:11434/v1".into(),
        model: "test".into(),
        local_only: true,
        key_ref: None,
    };
    let spy = SpyTransport {
        response: r#"{"choices":[{"message":{"content":"{\"actions\":[{\"kind\":\"click\",\"x\":12,\"y\":12}]}"}}]}"#.into(),
        ..SpyTransport::default()
    };
    let mut planner = Planner::new(config, None, spy).unwrap();
    let actions = planner.plan("save the note", &view).unwrap();
    assert!(matches!(actions[0], DesktopAction::Click { x: 12, y: 12 }));
    assert_eq!(planner.transport.calls.len(), 1);
    assert!(planner.transport.calls[0].starts_with("http://127.0.0.1:"));
    assert!(planner.transport.bodies[0].contains("<untrusted-screen>"));

    let (process, title, control, named) = action_context(&view, &actions[0]);
    assert_eq!(control, "Save");
    assert!(named);
    let mut state = ShellState::new(LaneId::Personal, "ctrl+space");
    let step = state.propose_action(
        actions[0].clone(),
        ActionContext {
            foreground_process: process,
            window_title: title,
            control_name: control,
            target_named: named,
        },
    );
    let nisdive_shell_core::Effect::Request(request) = step.effect else {
        panic!("the shell should hand the click to the policy process");
    };
    let PolicyRequest::Propose { action, context, .. } = request else {
        panic!("expected a proposal");
    };

    let home = std::env::temp_dir().join(format!(
        "nisdive-loop-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&home).unwrap();
    let desktop = Arc::new(Mutex::new(MockDesktop::default()));
    let mut parts = parts_with_defaults(
        home.clone(),
        LaneId::Personal,
        Arc::new(ManualClock::new(1_700_000_000_000)),
        Box::new(ScriptedTokens::new(["ABCDEF"])),
        Box::new(desktop.clone()),
    );
    parts.probe = Box::new(ScriptedProbe::new([ProbeRead::Ready(LiveWindow {
        process: "notepad.exe".into(),
        title: "Untitled - Notepad".into(),
    })]));
    let mut engine = Engine::open(parts).unwrap();
    let response = engine.handle(PolicyRequest::Propose {
        id: "loop".into(),
        lane: engine.active_lane(),
        epoch: engine.epoch(),
        action,
        context,
    });
    assert!(matches!(response, PolicyResponse::Allowed { .. }), "{response:?}");
    assert!(matches!(
        desktop.lock().unwrap().effects.as_slice(),
        [MockEffect::Clicked { x: 12, y: 12, .. }]
    ));

    let second = observe(&scene, CaptureTarget::Desktop, &[], &mut detector).unwrap();
    let Observation::Ready(after) = second else {
        panic!("verification capture");
    };
    assert_eq!(after.fingerprint, view.fingerprint);
    assert!(!after.change.changed);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn local_only_blocks_a_cloud_endpoint_without_calling_it() {
    let config = PlannerConfig {
        v: 1,
        provider: Provider::OpenAi,
        base_url: "https://api.openai.com/v1".into(),
        model: "gpt-test".into(),
        local_only: true,
        key_ref: Some("openai".into()),
    };
    let scene = notepad_scene();
    let Observation::Ready(view) = observe(
        &scene,
        CaptureTarget::Desktop,
        &[],
        &mut ChangeDetector::new(16),
    )
    .unwrap() else {
        panic!("view");
    };
    let spy = SpyTransport::default();
    let mut planner = Planner::new(config, Some("sk-SUPERSECRETKEY".into()), spy).unwrap();
    let err = planner.plan("do something", &view).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("local-only"));
    assert!(!text.contains("sk-SUPERSECRETKEY"));
    assert!(planner.transport.calls.is_empty());
}
