use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

#[test]
fn process_enforces_the_gate_and_has_no_listener() {
    let home = temp_home();
    let bin = policyd_bin();
    let mut child = Command::new(&bin)
        .args(["--home", home.to_str().unwrap(), "--lane", "personal"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut reader = BufReader::new(stdout);

    let status = roundtrip(
        &mut stdin,
        &mut reader,
        &json!({"op":"status","id":"s","lane":"personal"}),
    );
    assert_eq!(status["outcome"], "status");
    assert_eq!(status["phase"], 7);
    assert_eq!(status["lane"], "personal");
    // Windows sends real input through SendInput; other builds defer it.
    let expected_mode = if cfg!(windows) {
        "windows-sendinput"
    } else {
        "deferred-phase-1"
    };
    assert_eq!(status["dispatch_mode"], expected_mode);
    let seal = status["network_seal"].as_str().unwrap();
    assert!(seal == "sealed" || seal.starts_with("unsealed:"), "{seal}");

    let shell = roundtrip(
        &mut stdin,
        &mut reader,
        &json!({
            "op":"propose","id":"sh","lane":"personal","epoch":0,
            "action":{"kind":"open","target":"powershell.exe"},
            "context":{"foreground_process":"explorer.exe","window_title":"Desktop","control_name":"","target_named":true}
        }),
    );
    assert_eq!(shell["outcome"], "denied");
    assert_eq!(shell["reasons"][0], "shell_denied");

    let voice = roundtrip(
        &mut stdin,
        &mut reader,
        &json!({
            "op":"confirm","id":"v","lane":"personal","challenge_id":"c","token":"ABCDEF","origin":"voice"
        }),
    );
    assert_eq!(voice["outcome"], "error");
    assert!(!voice["message"].as_str().unwrap_or("").contains("ABCDEF"));

    let pay = roundtrip(
        &mut stdin,
        &mut reader,
        &json!({
            "op":"propose","id":"pay","lane":"personal","epoch":0,
            "action":{"kind":"click","x":1,"y":1},
            "context":{"foreground_process":"msedge.exe","window_title":"Order review","control_name":"Pay now","target_named":true}
        }),
    );
    // On Windows the policy process re-reads the live foreground window. When
    // that window is not the "Order review" window named above (or is a
    // never-capture window), the proposal is denied before any approval, and
    // nothing is clicked. The approval gate itself is covered by the policy
    // unit tests, which use a mock desktop.
    let live_window_denied = cfg!(windows)
        && pay["outcome"] == "denied"
        && matches!(
            pay["reasons"][0].as_str().unwrap_or(""),
            "target_changed" | "target_unverified" | "never_capture"
        );
    let mut token = String::from("no-token-issued");
    if !live_window_denied {
        assert_eq!(pay["outcome"], "approval_required", "{pay}");
        token = pay["display_token"].as_str().unwrap().to_string();
        let challenge = pay["challenge_id"].as_str().unwrap().to_string();

        let bad = roundtrip(
            &mut stdin,
            &mut reader,
            &json!({
                "op":"confirm","id":"bad","lane":"personal","challenge_id":challenge,"token":"QQQQQQ","origin":"physical_keyboard"
            }),
        );
        assert_eq!(bad["reasons"][0], "token_mismatch");

        let good = roundtrip(
            &mut stdin,
            &mut reader,
            &json!({
                "op":"confirm","id":"ok","lane":"personal","challenge_id":challenge,"token":token,"origin":"physical_keyboard"
            }),
        );
        assert_eq!(good["outcome"], "confirmed");
        if cfg!(windows) {
            let state = good["dispatch"]["state"].as_str().unwrap_or("");
            assert!(matches!(state, "performed" | "aborted"), "{good}");
        } else {
            assert_eq!(good["dispatch"]["state"], "deferred");
        }
    }

    let blocked = roundtrip(
        &mut stdin,
        &mut reader,
        &json!({
            "op":"propose","id":"cap","lane":"personal","epoch":0,
            "action":{"kind":"copy_region","x":0,"y":0,"width":8,"height":8},
            "context":{"foreground_process":"MyChart.exe","window_title":"PATIENT-CONFIDENTIAL-ZZZ","control_name":"","target_named":true}
        }),
    );
    assert_eq!(blocked["reasons"][0], "never_capture");

    let bypass = roundtrip(
        &mut stdin,
        &mut reader,
        &json!({"op":"status","id":"s2","lane":"personal","never_ask":true}),
    );
    assert_eq!(bypass["outcome"], "error");

    drop(stdin);
    let _ = child.wait();
    let err_text = std::io::read_to_string(stderr).unwrap();
    assert!(err_text.contains("network seal"));
    let audit = std::fs::read_to_string(home.join("lanes/personal/audit.jsonl")).unwrap();
    assert!(!audit.contains(&token));
    assert!(!audit.contains("PATIENT-CONFIDENTIAL-ZZZ"));
    assert!(!audit.contains("never_ask"));
    let _ = std::fs::remove_dir_all(home);

    let listen = Command::new(&bin)
        .arg("--listen")
        .arg("127.0.0.1:9")
        .output()
        .unwrap();
    assert_eq!(listen.status.code(), Some(2));
}

fn roundtrip(stdin: &mut impl Write, reader: &mut impl BufRead, value: &Value) -> Value {
    writeln!(stdin, "{}", value).unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap_or_else(|err| panic!("bad response {line}: {err}"))
}

fn policyd_bin() -> PathBuf {
    if let Some(path) = option_env!("CARGO_BIN_EXE_nisdive_policyd") {
        return PathBuf::from(path);
    }
    if let Some(path) = option_env!("CARGO_BIN_EXE_nisdive-policyd") {
        return PathBuf::from(path);
    }
    let mut debug_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    debug_bin.pop();
    debug_bin.pop();
    debug_bin.push("target");
    debug_bin.push("debug");
    debug_bin.push(format!("nisdive-policyd{}", std::env::consts::EXE_SUFFIX));
    if debug_bin.exists() {
        return debug_bin;
    }
    let mut alt = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    alt.pop();
    alt.pop();
    alt.push("target");
    alt.push("policyd-for-tests");
    let status = Command::new(env!("CARGO"))
        .current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .env("CARGO_TARGET_DIR", &alt)
        .args([
            "build",
            "-p",
            "nisdive-policyd",
            "--bin",
            "nisdive-policyd",
            "--offline",
        ])
        .status()
        .expect("cargo build for the policy process");
    assert!(
        status.success(),
        "could not build nisdive-policyd for the process test"
    );
    alt.join("debug")
        .join(format!("nisdive-policyd{}", std::env::consts::EXE_SUFFIX))
}

fn temp_home() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("nisdive-ipc-{nanos}-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path
}
