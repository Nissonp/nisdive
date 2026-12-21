use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[test]
fn policy_process_sources_do_not_touch_network_or_a_shell() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = [
        root.join("src/lib.rs"),
        root.join("src/main.rs"),
        root.join("src/args.rs"),
        root.join("src/serve.rs"),
        root.join("src/seal.rs"),
        root.join("src/win_input.rs"),
        root.join("../nisdive-policy/src"),
        root.join("../nisdive-schema/src"),
    ];
    for path in files {
        if path.is_dir() {
            for entry in fs::read_dir(&path).unwrap() {
                let entry = entry.unwrap();
                if entry.path().extension().and_then(|ext| ext.to_str()) == Some("rs") {
                    assert_clean(&entry.path(), false);
                }
            }
        } else if path.exists() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let allow_unsafe = name == "seal.rs" || name == "win_input.rs";
            assert_clean(&path, allow_unsafe);
        }
    }
    let seal = fs::read_to_string(root.join("src/seal.rs")).unwrap();
    assert!(
        seal.contains("unshare")
            || seal.contains("no-socket-api-linked")
            || seal.contains("CLONE_NEWNET")
            || seal.contains("seal_linux")
    );
    assert!(!seal.contains("TcpStream"));
    let serve = fs::read_to_string(root.join("src/serve.rs")).unwrap();
    assert!(serve.contains("DeferredExecutor"));
    assert!(!serve.contains("RecordingExecutor"));
    assert!(!serve.contains("std::process::Command"));
}

fn assert_clean(path: &Path, allow_unsafe: bool) {
    let text = fs::read_to_string(path).unwrap();
    let banned = [
        "std::net",
        "TcpStream",
        "TcpListener",
        "UdpSocket",
        "reqwest",
        "hyper::",
        "tokio::",
        "std::process::Command",
        "Command::new",
    ];
    for needle in banned {
        assert!(
            !text.contains(needle),
            "{} contains {needle}",
            path.display()
        );
    }
    if !allow_unsafe {
        assert!(
            !contains_unsafe_block(&text),
            "{} uses unsafe",
            path.display()
        );
    }
}

fn contains_unsafe_block(text: &str) -> bool {
    for line in text.lines() {
        let code = match line.split_once("//") {
            Some((code, _)) => code,
            None => line,
        };
        if code.contains("unsafe {")
            || code.contains("unsafe{")
            || code.contains("unsafe fn")
            || code.contains("unsafe impl")
            || code.contains("unsafe trait")
            || code.contains("unsafe extern")
        {
            return true;
        }
    }
    false
}

#[test]
fn policy_dependency_tree_has_no_network_crates() {
    let lock = fs::read_to_string(workspace_lock()).unwrap();
    let packages = parse_lock(&lock);
    let mut seen = BTreeSet::new();
    let mut stack = vec!["nisdive-policyd".to_string()];
    while let Some(name) = stack.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(deps) = packages.get(&name) {
            stack.extend(deps.iter().cloned());
        }
    }
    let forbidden = [
        "reqwest",
        "hyper",
        "hyper-util",
        "tokio",
        "socket2",
        "mio",
        "quinn",
        "rustls",
        "native-tls",
        "openssl",
        "ureq",
        "tungstenite",
        "axum",
        "h2",
        "curl",
        "self_update",
        "self-update",
    ];
    let mut bad = Vec::new();
    for name in &seen {
        if forbidden
            .iter()
            .any(|item| name == item || name.starts_with(&format!("{item}-")))
        {
            bad.push(name.clone());
        }
    }
    assert!(
        bad.is_empty(),
        "policy process dependency tree includes {bad:?}\nfull tree: {seen:?}"
    );
    assert!(seen.contains("nisdive-policy"));
    assert!(seen.contains("nisdive-schema"));
    assert!(!seen.iter().any(|name| name.contains("eframe")));
    assert!(!seen.contains("nisdive-perception"));
    assert!(!seen.contains("nisdive-planner"));
    assert!(!seen.contains("nisdive-voice"));
    assert!(!seen.contains("nisdive-overlay"));
    assert!(!seen.contains("nisdive-skills"));
    assert!(!seen.contains("rustls"));
}

fn workspace_lock() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../Cargo.lock")
        .canonicalize()
        .unwrap()
}

fn parse_lock(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut packages = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut deps = Vec::new();
    let mut in_deps = false;
    for line in text.lines() {
        if line.starts_with("[[package]]") {
            if let Some(name) = current.take() {
                packages.insert(name, std::mem::take(&mut deps));
            }
            in_deps = false;
            continue;
        }
        if let Some(rest) = line.strip_prefix("name = ") {
            current = Some(rest.trim().trim_matches('"').to_string());
            continue;
        }
        if line.trim() == "dependencies = [" {
            in_deps = true;
            continue;
        }
        if in_deps {
            if line.trim() == "]" {
                in_deps = false;
                continue;
            }
            let item = line.trim().trim_end_matches(',').trim().trim_matches('"');
            let name = item.split_whitespace().next().unwrap_or(item);
            if !name.is_empty() {
                deps.push(name.to_string());
            }
        }
    }
    if let Some(name) = current {
        packages.insert(name, deps);
    }
    packages
}
