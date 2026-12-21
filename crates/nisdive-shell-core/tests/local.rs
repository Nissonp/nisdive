use std::fs;
use std::sync::Arc;

use nisdive_policy::{
    parts_with_defaults, DeferredExecutor, Engine, LaneId, ManualClock, ScriptedTokens,
};
use nisdive_schema::{DesktopAction, PolicyRequest};
use nisdive_shell_core::{
    load_config, parse_hotkey, policy_spawn_plan, save_config, DesktopSnap, Effect, OverlayTarget,
    ShellConfig, ShellState, VoiceIngress, DEFAULT_HOTKEY,
};

fn lab() -> (ShellState, Engine, std::path::PathBuf) {
    let home = std::env::temp_dir().join(format!(
        "nisdive-shell-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&home).unwrap();
    let engine = Engine::open(parts_with_defaults(
        home.clone(),
        LaneId::Personal,
        Arc::new(ManualClock::new(1_700_000_000_000)),
        Box::new(ScriptedTokens::new(["ABCDEF", "ZZZZZZ"])),
        Box::new(DeferredExecutor),
    ))
    .unwrap();
    let state = ShellState::new(LaneId::Personal, DEFAULT_HOTKEY);
    (state, engine, home)
}

fn apply(
    state: &mut ShellState,
    engine: &mut Engine,
    step: nisdive_shell_core::Step,
) -> nisdive_shell_core::Step {
    let generation = step.generation;
    match step.effect {
        Effect::None
        | Effect::Plan(_)
        | Effect::KeyStatus
        | Effect::Sequence(_)
        | Effect::SkillList
        | Effect::SkillSave { .. }
        | Effect::SkillRun(_)
        | Effect::PushToTalk(_) => step,
        Effect::Request(request) => {
            let response = engine.handle(request);
            state.on_response(response, generation)
        }
    }
}

fn say(state: &mut ShellState, engine: &mut Engine, line: &str) -> nisdive_shell_core::Step {
    let step = state.on_command(line);
    apply(state, engine, step)
}

#[test]
fn local_commands_do_not_need_a_model() {
    let (mut state, mut engine, home) = lab();
    let status = say(&mut state, &mut engine, "status");
    let text = status.message.unwrap();
    assert!(text.contains("NisDive"));
    assert!(text.contains("lane: personal"));
    assert!(text.contains("kill switch: armed"));
    assert!(text.contains("ctrl+space"));
    assert!(text.contains("deferred-phase-1"));

    let privacy = say(&mut state, &mut engine, "privacy");
    let list = privacy.message.unwrap();
    assert!(list.to_ascii_lowercase().contains("mychart"));
    assert!(list.to_ascii_lowercase().contains("1password"));
    assert!(list.to_ascii_lowercase().contains("bank of america"));
    assert!(list.contains("locked"));

    let projects = say(&mut state, &mut engine, "lane projects");
    assert!(projects.message.unwrap().contains("projects"));
    assert_eq!(state.lane, LaneId::Projects);
    say(&mut state, &mut engine, "switch default");
    assert_eq!(state.lane, LaneId::Default);
    say(&mut state, &mut engine, "use work");
    assert_eq!(state.lane, LaneId::Work);
    say(&mut state, &mut engine, "lane personal");
    assert_eq!(state.lane, LaneId::Personal);

    let help = say(&mut state, &mut engine, "help");
    assert!(help.message.unwrap().contains("No model is called"));

    let unknown = say(
        &mut state,
        &mut engine,
        "please open the spreadsheet SECRET-LINE-QQQ",
    );
    assert!(unknown.message.unwrap().contains("no model"));
    let audit = fs::read_to_string(engine.audit_location()).unwrap();
    assert!(!audit.contains("SECRET-LINE-QQQ"));
    assert!(!audit.contains("spreadsheet"));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn voice_cannot_approve_and_the_command_line_cannot_either() {
    let (mut state, mut engine, home) = lab();
    let asked = say(&mut state, &mut engine, "drill pay");
    let token = asked
        .pending_token
        .expect("token shown for the physical field");
    assert!(asked
        .message
        .unwrap()
        .contains("command line cannot approve"));
    assert!(state.pending.is_some());

    let heard = VoiceIngress::hear(&mut state, &token);
    assert!(matches!(heard.effect, Effect::None));
    assert!(state.pending.is_some());
    let spoken = VoiceIngress::hear(&mut state, &format!("confirm {token}"));
    match spoken.effect {
        Effect::Request(request) => assert!(!matches!(
            request,
            nisdive_policy::PolicyRequest::Confirm { .. }
        )),
        Effect::None
        | Effect::Plan(_)
        | Effect::KeyStatus
        | Effect::Sequence(_)
        | Effect::SkillList
        | Effect::SkillSave { .. }
        | Effect::SkillRun(_)
        | Effect::PushToTalk(_) => {}
    }
    assert!(state.pending.is_some());

    let typed = state.on_keyboard_token(&token.to_ascii_lowercase());
    let confirmed = apply(&mut state, &mut engine, typed);
    assert!(confirmed.message.unwrap().contains("Confirmed"));
    assert!(state.pending.is_none());
    let audit = fs::read_to_string(engine.audit_location()).unwrap();
    assert!(!audit.contains(&token));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn escape_kills_immediately_and_cannot_be_disabled() {
    let (mut state, mut engine, home) = lab();
    state.bar_visible = false;
    state.working = false;
    state.pending = None;
    state.listening = false;
    assert!(!state.escape_is_captured());
    state.listening = true;
    assert!(state.escape_is_captured());
    state.listening = false;
    state.bar_visible = true;
    assert!(state.escape_is_captured());

    let _ = say(&mut state, &mut engine, "drill delete");
    assert!(state.pending.is_some());
    assert!(state.escape_is_captured());
    let killed = state.on_escape();
    assert!(state.pending.is_none());
    assert!(!state.bar_visible);
    assert!(state.awaiting_kill_ack);
    assert!(matches!(killed.effect, Effect::Request(_)));
    assert!(state.generation >= 1);
    let _ = apply(&mut state, &mut engine, killed);
    assert!(!state.awaiting_kill_ack);

    let blocked = state.on_command("drill click");
    // kill ack already applied, so a new drill is allowed
    assert!(matches!(blocked.effect, Effect::Request(_)));

    let config_dir = home.join("cfg");
    fs::create_dir_all(&config_dir).unwrap();
    let path = config_dir.join("config.json");
    fs::write(
        &path,
        r#"{"v":1,"show_hotkey":"ctrl+space","active_lane":"personal","never_ask":true}"#,
    )
    .unwrap();
    let err = load_config(&path).unwrap_err();
    assert!(err.contains("never_ask") || err.contains("rejected"));
    fs::write(
        &path,
        r#"{"v":1,"show_hotkey":"ctrl+space","active_lane":"personal","disable_kill_switch":true}"#,
    )
    .unwrap();
    assert!(load_config(&path).is_err());
    fs::write(
        &path,
        r#"{"v":1,"show_hotkey":"ctrl+escape","active_lane":"personal"}"#,
    )
    .unwrap();
    assert!(load_config(&path).unwrap_err().contains("kill switch"));

    let fresh = ShellState::new(LaneId::Personal, DEFAULT_HOTKEY);
    assert!(fresh.escape_is_captured());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn drills_cover_shell_capture_and_hotkey_changes() {
    let (mut state, mut engine, home) = lab();
    let shell = say(&mut state, &mut engine, "drill shell");
    assert!(shell.message.unwrap().contains("no shell"));
    let capture = say(&mut state, &mut engine, "drill capture");
    assert!(capture
        .message
        .unwrap()
        .to_ascii_lowercase()
        .contains("never-capture"));
    let click = say(&mut state, &mut engine, "drill click");
    let click_message = click.message.unwrap();
    assert!(click_message.contains("Allowed"));
    assert!(click_message.contains("not sent") || click_message.contains("Phase 1"));

    let hotkey = say(&mut state, &mut engine, "hotkey ctrl+alt+space");
    assert_eq!(hotkey.hotkey.as_deref(), Some("ctrl+alt+space"));
    assert_eq!(state.hotkey, "ctrl+alt+space");
    let rejected = say(&mut state, &mut engine, "hotkey escape");
    assert!(rejected.message.unwrap().contains("kill switch"));
    assert_eq!(state.hotkey, "ctrl+alt+space");

    let quit = say(&mut state, &mut engine, "quit");
    assert!(quit.quit);
    assert!(quit.message.unwrap().contains("Stopped"));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn config_round_trip_does_not_rewrite_an_audit_file() {
    let dir = std::env::temp_dir().join(format!("nisdive-cfg-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("lanes/personal")).unwrap();
    let audit = dir.join("lanes/personal/audit.jsonl");
    fs::write(&audit, "keep-this-line\n").unwrap();
    let before = fs::read(&audit).unwrap();
    let config = ShellConfig {
        v: 1,
        show_hotkey: parse_hotkey("alt+shift+k").unwrap(),
        active_lane: LaneId::Projects,
        hands_free: false,
    };
    let path = dir.join("config.json");
    save_config(&path, &config).unwrap();
    let loaded = load_config(&path).unwrap();
    assert_eq!(loaded, config);
    assert_eq!(fs::read(&audit).unwrap(), before);
    let missing = load_config(&dir.join("missing.json")).unwrap();
    assert_eq!(missing.show_hotkey, DEFAULT_HOTKEY);
    assert_eq!(missing.active_lane, LaneId::Personal);
    let plan = policy_spawn_plan(
        std::path::PathBuf::from("nisdive-policyd"),
        &dir,
        LaneId::Personal,
    );
    assert!(plan.args.iter().any(|arg| arg == "--home"));
    assert!(plan.args.iter().any(|arg| arg == "personal"));
    assert!(plan.args.iter().all(|arg| !arg.contains("listen")));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn escape_during_an_unacked_kill_blocks_new_actions() {
    let (mut state, mut engine, home) = lab();
    let _ = say(&mut state, &mut engine, "drill pay");
    let killed = state.on_escape();
    assert!(state.pending.is_none());
    let blocked = state.on_command("drill click");
    assert!(matches!(blocked.effect, Effect::None));
    assert!(blocked.message.unwrap().contains("kill switch"));
    let _ = apply(&mut state, &mut engine, killed);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn instant_commands_scroll_and_do_not_echo_keys() {
    let (mut state, mut engine, home) = lab();
    let step = state.on_command("scroll up");
    match step.effect {
        Effect::Request(PolicyRequest::Propose { ref action, .. }) => match action {
            DesktopAction::Scroll { dy, .. } => assert!(*dy > 0),
            other => panic!("unexpected action {other:?}"),
        },
        other => panic!("scroll up did not propose: {other:?}"),
    }
    let _ = apply(&mut state, &mut engine, step);

    state.set_desktop(DesktopSnap {
        blocked_rule: Some("seed.bank.chase".into()),
        ..DesktopSnap::default()
    });
    let paste = say(&mut state, &mut engine, "paste");
    assert!(matches!(paste.effect, Effect::None));
    assert!(paste
        .message
        .unwrap()
        .to_ascii_lowercase()
        .contains("never-capture"));

    let secret = say(&mut state, &mut engine, "key set openai SUPERSECRET");
    let message = secret.message.unwrap();
    assert!(!message.contains("SUPERSECRET"));
    assert!(message.to_ascii_lowercase().contains("does not accept"));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn voice_and_the_command_bar_cannot_submit_a_confirmation() {
    let (mut state, mut engine, home) = lab();
    let asked = say(&mut state, &mut engine, "drill pay");
    let token = asked.pending_token.expect("physical code");
    assert!(state.pending.is_some());

    for utterance in ["allow", "approve", "confirmed", token.as_str()] {
        let heard = VoiceIngress::hear(&mut state, utterance);
        assert!(matches!(heard.effect, Effect::None), "{utterance}");
        assert!(state.pending.is_some());
    }
    let pasted = state.on_command(&token);
    assert!(matches!(pasted.effect, Effect::None));
    assert!(pasted
        .message
        .unwrap()
        .contains("command line will not accept"));
    assert!(state.pending.is_some());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn guide_mode_numbers_an_overlay_without_clicking() {
    let (mut state, _engine, home) = lab();
    state.set_overlays(vec![OverlayTarget {
        id: 7,
        name: "Pay now".into(),
        x: 10,
        y: 20,
        width: 30,
        height: 16,
    }]);
    let missing = state.on_command("click 7");
    match missing.effect {
        Effect::Request(PolicyRequest::Propose { action, .. }) => {
            assert!(matches!(action, DesktopAction::Click { .. }));
        }
        other => panic!("numbered click should propose: {other:?}"),
    }
    state.working = false;
    let on = state.on_command("guide on");
    assert!(state.guide);
    assert!(on.message.unwrap().contains("does not click"));
    let pointed = state.on_command("click 7");
    match pointed.effect {
        Effect::Sequence(actions) => {
            assert!(actions
                .iter()
                .any(|action| matches!(action, DesktopAction::Label { .. })));
            assert!(actions
                .iter()
                .any(|action| matches!(action, DesktopAction::Box { .. })));
            assert!(actions
                .iter()
                .any(|action| matches!(action, DesktopAction::Line { .. })));
            assert!(actions
                .iter()
                .all(|action| !matches!(action, DesktopAction::Click { .. })));
        }
        other => panic!("guide mode should highlight: {other:?}"),
    }
    let _ = fs::remove_dir_all(home);
}

#[test]
fn skill_save_does_not_call_a_model() {
    let (mut state, _engine, home) = lab();
    let step = state.on_command(r#"skill save pause {"actions":[{"kind":"wait","millis":10}]}"#);
    match step.effect {
        Effect::SkillSave { name, actions } => {
            assert_eq!(name, "pause");
            assert!(matches!(actions[0], DesktopAction::Wait { millis: 10 }));
        }
        other => panic!("skill save should stay local: {other:?}"),
    }
    let _ = fs::remove_dir_all(home);
}

#[test]
fn spoken_open_and_handsfree_commands_are_local() {
    use nisdive_schema::DesktopAction;
    use nisdive_shell_core::{Effect, ShellState};
    let mut state = ShellState::new(LaneId::Personal, "ctrl+space");
    let step = state.on_command("Please open Notepad.");
    match step.effect {
        Effect::Request(nisdive_schema::PolicyRequest::Propose { action, .. }) => {
            assert_eq!(action, DesktopAction::Open { target: "notepad.exe".into() });
        }
        other => panic!("expected a proposal, got {other:?}"),
    }
    assert_eq!(state.speech_hint.as_deref(), Some("Opening Notepad."));
    let step = state.on_command("open youtube.com");
    match step.effect {
        Effect::Request(nisdive_schema::PolicyRequest::Propose { action, .. }) => {
            assert_eq!(action, DesktopAction::Open { target: "https://www.youtube.com".into() });
        }
        other => panic!("expected a proposal, got {other:?}"),
    }
    let step = state.on_command("Scroll down.");
    assert!(matches!(step.effect, Effect::Request(_)));
    // Unknown names are not opened locally.
    let step = state.on_command("open the quarterly report");
    assert!(!matches!(step.effect, Effect::Request(nisdive_schema::PolicyRequest::Propose { .. })));
    // A shell is never a local open.
    let step = state.on_command("open powershell");
    assert!(!matches!(step.effect, Effect::Request(nisdive_schema::PolicyRequest::Propose { .. })));

    assert!(!state.handsfree);
    state.on_command("handsfree on");
    assert!(state.handsfree);
    state.on_command("Hands-free off.");
    assert!(!state.handsfree);
    state.on_command("voice off");
    state.on_command("handsfree on");
    assert!(!state.handsfree);
}
