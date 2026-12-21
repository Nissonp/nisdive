use std::io::{self, BufRead, Write};

use crate::session::{Outcome, Session};

/// Line protocol for a terminal. `/approve CODE` is the physical confirmation
/// path. The command line itself cannot submit a bare confirmation code.
pub fn run(session: &mut Session) -> Result<(), String> {
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        let line = match lines.next() {
            Some(Ok(line)) => line,
            Some(Err(err)) => return Err(format!("Could not read a command: {err}")),
            None => {
                let outcome = session.command("quit");
                emit(&outcome)?;
                break;
            }
        };
        let trimmed = line.trim();
        let outcome = if let Some(token) = trimmed.strip_prefix("/approve ") {
            session.token(token)
        } else if trimmed == "/approve" {
            session.token("")
        } else {
            session.command(&line)
        };
        let quit = outcome.quit;
        emit(&outcome)?;
        if quit {
            break;
        }
    }
    Ok(())
}

fn emit(outcome: &Outcome) -> Result<(), String> {
    let mut stdout = io::stdout();
    if !outcome.text.is_empty() {
        writeln!(stdout, "{}", outcome.text).map_err(|err| format!("Could not print: {err}"))?;
    }
    if !outcome.spoken.is_empty() {
        writeln!(stdout, "spoken: {}", outcome.spoken)
            .map_err(|err| format!("Could not print: {err}"))?;
    }
    if let Some(code) = &outcome.confirmation_code {
        writeln!(stdout, "confirmation-code: {code}")
            .map_err(|err| format!("Could not print: {err}"))?;
    }
    writeln!(stdout, "---").map_err(|err| format!("Could not print: {err}"))?;
    stdout
        .flush()
        .map_err(|err| format!("Could not print: {err}"))?;
    Ok(())
}
