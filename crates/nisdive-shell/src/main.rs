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
}

fn parse(values: impl Iterator<Item = String>) -> Result<Args, Exit> {
    let mut args = Args {
        home: None,
        headless: false,
    };
    let mut values = values.peekable();
    while let Some(arg) = values.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{}", help_text());
                std::process::exit(0);
            }
            "--headless" => args.headless = true,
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

fn help_text() -> &'static str {
    "NisDive — local desktop command bar\n\
     \n\
     nisdive [--home DIR] [--headless]\n\
     \n\
     Ctrl+Space shows the bar. Ctrl+Shift+Space holds the microphone.\n\
     Esc stops recording, speech, and the guide overlay, and it cannot be turned off.\n\
     Local commands, saved skills, and voice never call a model by themselves. A sentence is planned only when planner.json names one, and local-only mode refuses every non-loopback endpoint.\n\
     Voice cannot approve a confirmation code. Config and audit logs live in the nisdive directory (Windows: %APPDATA%\\nisdive)."
}
