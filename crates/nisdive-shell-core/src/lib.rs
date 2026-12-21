//! Local command handling for the NisDive desktop shell.
//!
//! This crate does not call a model and does not send OS input. It turns
//! keystrokes into typed policy requests. Voice can only reach `on_command`.
//! Physical confirmation uses `on_keyboard_token`, which voice code cannot name.

#![forbid(unsafe_code)]

mod config;
mod hotkey;
mod spawn;
mod state;

pub use config::{load_config, save_config, ShellConfig, FORBIDDEN_SETTINGS};
pub use hotkey::parse_hotkey;
pub use spawn::{policy_spawn_plan, policyd_next_to, PolicySpawn};
pub use state::{
    DesktopSnap, Effect, OverlayTarget, PendingApproval, ShellState, Step, VoiceIngress,
};

pub const DEFAULT_HOTKEY: &str = "ctrl+space";
