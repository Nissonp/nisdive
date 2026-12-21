use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP: AtomicU64 = AtomicU64::new(0);

#[test]
fn headless_shell_talks_to_the_policy_process() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_nisdive"));
    let policyd = bin.with_file_name(format!("nisdive-policyd{}", std::env::consts::EXE_SUFFIX));
    assert!(
        policyd.exists(),
        "expected the policy process beside the shell at {}",
        policyd.display()
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = TEMP.fetch_add(1, Ordering::Relaxed);
    let home = std::env::temp_dir().join(format!("nisdive-shell-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&home);
    let child = Command::new(&bin)
        .arg("--headless")
        .arg("--home")
        .arg(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn nisdive");
    let mut guard = ChildGuard { child: Some(child) };
    let mut stdin = guard.child.as_mut().unwrap().stdin.take().unwrap();
    let mut reader = BufReader::new(guard.child.as_mut().unwrap().stdout.take().unwrap());

    let status = round(&mut stdin, &mut reader, "status");
    assert!(status.contains("NisDive"), "{status}");
    assert!(status.contains("kill switch: armed"), "{status}");
    assert!(status.contains("phase: 7"), "{status}");

    let pay = round(&mut stdin, &mut reader, "drill pay");
    // On Windows the policy process re-reads the live foreground window, so the
    // drill is refused before a code is issued unless the "Order review"
    // window is actually in front. The approval gate is covered by the policy
    // unit tests, which use a mock desktop.
    let live_window_denied =
        cfg!(windows) && pay.contains("The window changed before the action");
    let mut code = String::from("no-code-issued");
    if !live_window_denied {
        code = pay
            .lines()
            .find_map(|line| line.strip_prefix("confirmation-code: "))
            .unwrap_or_else(|| panic!("missing code in {pay}"))
            .trim()
            .to_string();
        assert_eq!(code.len(), 6, "{pay}");
        assert!(!pay.contains("Allowed"), "{pay}");

        let confirmed = round(&mut stdin, &mut reader, &format!("/approve {code}"));
        assert!(confirmed.contains("Confirmed"), "{confirmed}");
    }

    let shell = round(&mut stdin, &mut reader, "drill shell");
    assert!(shell.contains("no shell"), "{shell}");

    let audit = std::fs::read_to_string(home.join("lanes/personal/audit.jsonl")).unwrap();
    assert!(!audit.contains(&code), "{audit}");
    assert!(!audit.contains("Pay now"), "{audit}");

    let stopped = round(&mut stdin, &mut reader, "quit");
    assert!(stopped.contains("Stopped"), "{stopped}");
    drop(stdin);
    let status = guard.wait();
    assert!(status.success(), "{status}");
    let _ = std::fs::remove_dir_all(&home);
}

fn round(stdin: &mut impl Write, reader: &mut impl BufRead, line: &str) -> String {
    writeln!(stdin, "{line}").unwrap();
    stdin.flush().unwrap();
    let mut out = String::new();
    loop {
        let mut next = String::new();
        let n = reader.read_line(&mut next).unwrap();
        assert!(n > 0, "shell closed before finishing: {out}");
        if next.trim() == "---" {
            return out;
        }
        out.push_str(&next);
    }
}

struct ChildGuard {
    child: Option<Child>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl ChildGuard {
    fn wait(&mut self) -> std::process::ExitStatus {
        self.child.take().unwrap().wait().unwrap()
    }
}
