//! Shared types for NisDive.
//!
//! The policy process and the desktop shell both speak this schema.
//! It is a closed set of desktop actions. There is no shell action,
//! no updater message, and no voice-approval origin.

#![forbid(unsafe_code)]

mod action;
mod apps;
mod home;
mod hotkey;
mod lane;
mod privacy;
mod protocol;
mod text;

pub use action::{validate_action, ActionError, DesktopAction, ACTION_KINDS};
pub use apps::{app_target, friendly_name, site_target};
pub use home::{default_home, home_from_env, HostOs};
pub use hotkey::{is_canonical_hotkey, CANONICAL_HOTKEY_KEYS};
pub use lane::LaneId;
pub use privacy::{
    match_seed, seed_rules, seed_views, PrivacyCategory, PrivacyHit, PrivacyMatchKind, PrivacyView,
    SeedRule,
};
pub use protocol::{
    ActionContext, CommandTag, ConfirmationOrigin, DispatchReport, PolicyRequest, PolicyResponse,
    RiskName,
};
pub use text::{bounded_label, contains_bounded};

pub const APP_NAME: &str = "NisDive";
pub const HOME_DIR_NAME: &str = "nisdive";
/// Voice, guide mode, saved skills, and the Windows bundle are in this tree.
/// A policy build without Win32 input still reports `deferred-phase-1`.
pub const PHASE: u32 = 7;
pub const DISPATCH_MODE: &str = "deferred-phase-1";
pub const PROTOCOL_MAX_BYTES: usize = 65_536;
pub const APPROVAL_TTL_MS: u128 = 60_000;
pub const APPROVAL_MAX_ATTEMPTS: u8 = 5;
pub const TOKEN_LEN: usize = 6;
pub const TOKEN_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
