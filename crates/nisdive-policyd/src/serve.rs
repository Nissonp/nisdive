use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;

use nisdive_policy::{
    parts_with_defaults, Engine, Executor, ForegroundProbe, PolicyRequest, SystemClock, SystemTokens,
};
#[cfg(not(windows))]
use nisdive_policy::{DeferredExecutor, NoProbe};
use nisdive_schema::PROTOCOL_MAX_BYTES;

use crate::args::Opts;
use crate::seal::seal_network;

pub fn serve(opts: Opts) -> i32 {
    let mut parts = parts_with_defaults(
        opts.home.clone(),
        opts.lane,
        Arc::new(SystemClock),
        Box::new(SystemTokens),
        production_executor(),
    );
    parts.probe = production_probe();
    let mut engine = match Engine::open(parts) {
        Ok(engine) => engine,
        Err(err) => {
            eprintln!("nisdive-policyd could not open the lane: {err}");
            return 1;
        }
    };
    let seal = seal_network();
    eprintln!("nisdive-policyd network seal: {seal}");
    engine.set_network_seal(seal);

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let reader = BufReader::new(stdin.lock());
    for line in reader.lines() {
        let line = match line {
            Ok(line) => line,
            Err(err) => {
                eprintln!("nisdive-policyd stopped reading: {err}");
                return 1;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let response = if line.len() > PROTOCOL_MAX_BYTES {
            engine.note_oversized()
        } else {
            match serde_json::from_str::<PolicyRequest>(&line) {
                Ok(request) => engine.handle(request),
                Err(_) => engine.note_malformed(),
            }
        };
        match serde_json::to_string(&response) {
            Ok(encoded) => {
                if writeln!(stdout, "{encoded}").is_err() || stdout.flush().is_err() {
                    return 1;
                }
            }
            Err(err) => {
                eprintln!("nisdive-policyd could not encode a response: {err}");
                return 1;
            }
        }
    }
    0
}

fn production_executor() -> Box<dyn Executor> {
    #[cfg(windows)]
    {
        Box::new(crate::win_input::WindowsExecutor)
    }
    #[cfg(not(windows))]
    {
        // This operating system build has no Win32 input path. Authorization
        // stays inside the policy process and is reported as deferred.
        Box::new(DeferredExecutor)
    }
}

fn production_probe() -> Box<dyn ForegroundProbe> {
    #[cfg(windows)]
    {
        Box::new(crate::win_input::WindowsProbe)
    }
    #[cfg(not(windows))]
    {
        Box::new(NoProbe)
    }
}
