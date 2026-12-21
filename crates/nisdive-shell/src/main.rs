//! NisDive desktop shell.
//!
//! The window, tray, and hotkey live here. Every action is a typed request
//! to `nisdive-policyd`. This process does not send OS input and does not
//! call a model.

#![forbid(unsafe_code)]
// Release builds open no console window on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod chords;
mod gui;
mod headless;
mod icon;
mod session;

use std::path::PathBuf;

use nisdive_schema::default_home;

fn main() {
    match dispatch() {
        Ok(()) => {}
        Err(Exit::Usage(message)) => {
            eprintln!("NisDive: {message}");
            std::process::exit(2);
        }
        Err(Exit::Run(message)) => {
            eprintln!("NisDive: {message}");
            std::process::exit(1);
        }
    }
}

enum Exit {
    Usage(String),
    Run(String),
}

fn dispatch() -> Result<(), Exit> {
    let args = parse(std::env::args().skip(1))?;
    if args.mic_check {
        return mic_check().map_err(Exit::Run);
    }
    let home = args.home.unwrap_or_else(default_home);
    let mut session = session::Session::open(home).map_err(Exit::Run)?;
    if args.headless {
        headless::run(&mut session).map_err(Exit::Run)
    } else {
        gui::run(session).map_err(Exit::Run)
    }
}

struct Args {
    home: Option<PathBuf>,
    headless: bool,
    mic_check: bool,
}

fn parse(values: impl Iterator<Item = String>) -> Result<Args, Exit> {
    let mut args = Args {
        home: None,
        headless: false,
        mic_check: false,
    };
    let mut values = values.peekable();
    while let Some(arg) = values.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{}", help_text());
                std::process::exit(0);
            }
            "--headless" => args.headless = true,
            "--mic-check" => args.mic_check = true,
            "--home" => {
                let path = values.next().ok_or_else(|| {
                    Exit::Usage("--home needs the NisDive config directory.".into())
                })?;
                args.home = Some(PathBuf::from(path));
            }
            "--listen" | "--port" | "--bind" | "--update" => {
                return Err(Exit::Usage(
                    "NisDive has no network listener and no updater.".into(),
                ));
            }
            other
                if other.starts_with("--listen")
                    || other.starts_with("--port")
                    || other.starts_with("--bind")
                    || other.starts_with("--update") =>
            {
                return Err(Exit::Usage(
                    "NisDive has no network listener and no updater.".into(),
                ));
            }
            other => {
                return Err(Exit::Usage(format!(
                    "Unknown argument {other}.\n{}",
                    help_text()
                )));
            }
        }
    }
    Ok(args)
}

/// Listen on the current default microphone for three seconds and print its
/// name and levels. Nothing is transcribed, saved, or sent anywhere.
fn mic_check() -> Result<(), String> {
    use nisdive_voice::{pcm_level, Microphone, Vad, VadEvent, SILENCE_FLOOR};
    #[cfg(windows)]
    let mut mic = nisdive_voice::WaveMicrophone::new();
    #[cfg(not(windows))]
    let mut mic = nisdive_voice::MockMicrophone::default();
    let name = mic.device_name().unwrap_or_else(|| "unknown".into());
    println!("default microphone: {name}");
    mic.start().map_err(|_| "The microphone did not start.".to_string())?;
    let mut vad = Vad::default();
    let mut all = Vec::new();
    let mut speech = false;
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(3) {
        std::thread::sleep(std::time::Duration::from_millis(40));
        let chunk = mic.take_live();
        if matches!(vad.push(&chunk), VadEvent::SpeechStarted | VadEvent::Utterance(_)) {
            speech = true;
        }
        all.extend_from_slice(&chunk);
    }
    mic.cancel();
    let level = pcm_level(&all, SILENCE_FLOOR);
    println!(
        "captured: {:.2}s live audio, room noise {:.0}, loudest {:.0}, adaptive speech threshold {:.0}, speech detected: {}",
        level.seconds,
        level.noise,
        level.loud,
        vad.threshold(),
        if speech { "yes" } else { "no" }
    );
    Ok(())
}

fn help_text() -> &'static str {
    "NisDive — local desktop command bar\n\
     \n\
     nisdive [--home DIR] [--headless] [--mic-check]\n\
     \n\
     Ctrl+Space shows the bar. Ctrl+Shift+Space holds the microphone.\n\
     Esc stops recording, speech, and the guide overlay, and it cannot be turned off.\n\
     Local commands, saved skills, and voice never call a model by themselves. A sentence is planned only when planner.json names one, and local-only mode refuses every non-loopback endpoint.\n\
     Voice cannot approve a confirmation code. Config and audit logs live in the nisdive directory (Windows: %APPDATA%\\nisdive)."
}
