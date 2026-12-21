//! Screen reading for NisDive.
//!
//! A planner is only given a [`PlannerView`]. Window-scoped capture of a
//! never-capture window returns [`Observation::Blocked`] and does not carry
//! pixels. A desktop capture blacks out those windows, and sensitive OCR
//! lines, before the view is built.

#![deny(unsafe_code)]

mod change;
mod desktop;
mod host;
mod pipeline;

#[cfg(windows)]
mod win;

pub use change::{ChangeDetector, ChangeReport};
pub use desktop::{
    CaptureTarget, ExtraRule, Monitor, OcrWord, RawImage, Rect, Scene, SceneWindow, UiNode,
};
pub use host::{fixture_scene, hint_from_scene, ForegroundHint, HostDesktop};
pub use pipeline::{action_context, observe, NumberedElement, Observation, PlannerView};

pub const APP_NAME: &str = nisdive_schema::APP_NAME;
