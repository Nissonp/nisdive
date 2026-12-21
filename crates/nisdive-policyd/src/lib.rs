//! Process boundary for NisDive's policy engine.
//!
//! The binary speaks newline-delimited JSON on stdin and stdout. It does not
//! open a port. On Linux it tries to enter a fresh network namespace before
//! it serves requests.

mod args;
mod seal;
mod serve;
#[cfg(windows)]
#[allow(unsafe_code)]
mod win_input;

pub use args::{parse_args, Args, Opts};
pub use seal::seal_network;
pub use serve::serve;
