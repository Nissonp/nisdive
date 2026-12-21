use std::sync::{Arc, Mutex};

use nisdive_schema::{DesktopAction, DispatchReport};

use crate::executor::{ExecutionGrant, Executor};

/// Deterministic stand-in for Win32 input. Tests inspect `effects`.
/// Typed text stays in memory here and is not written to the audit log.
#[derive(Debug)]
pub struct MockDesktop {
    pub pointer_x: i32,
    pub pointer_y: i32,
    pub focused: String,
    pub effects: Vec<MockEffect>,
    pub typed: Vec<String>,
    /// When set, `execute` aborts unless the grant still names this window.
    pub require_window: Option<(String, String)>,
}

impl Default for MockDesktop {
    fn default() -> Self {
        Self {
            pointer_x: 0,
            pointer_y: 0,
            focused: String::new(),
            effects: Vec::new(),
            typed: Vec::new(),
            require_window: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockEffect {
    Opened(String),
    Moved { x: i32, y: i32 },
    Clicked { x: i32, y: i32, button: &'static str, times: u8 },
    Scrolled { x: i32, y: i32, dx: i32, dy: i32 },
    Pressed(Vec<String>),
    Typed { chars: usize },
    Labeled { x: i32, y: i32, chars: usize },
    Boxed { x: i32, y: i32, width: u32, height: u32 },
    Lined { x1: i32, y1: i32, x2: i32, y2: i32 },
    Copied { x: i32, y: i32, width: u32, height: u32 },
    Recorded { seconds: u32 },
    Waited { millis: u32 },
}

impl MockDesktop {
    fn apply(&mut self, action: &DesktopAction) {
        match action {
            DesktopAction::Open { target } => {
                self.focused = target.clone();
                self.effects.push(MockEffect::Opened(target.clone()));
            }
            DesktopAction::Move { x, y } => {
                self.pointer_x = *x;
                self.pointer_y = *y;
                self.effects.push(MockEffect::Moved { x: *x, y: *y });
            }
            DesktopAction::Click { x, y } => {
                self.pointer_x = *x;
                self.pointer_y = *y;
                self.effects.push(MockEffect::Clicked {
                    x: *x,
                    y: *y,
                    button: "left",
                    times: 1,
                });
            }
            DesktopAction::DoubleClick { x, y } => {
                self.pointer_x = *x;
                self.pointer_y = *y;
                self.effects.push(MockEffect::Clicked {
                    x: *x,
                    y: *y,
                    button: "left",
                    times: 2,
                });
            }
            DesktopAction::RightClick { x, y } => {
                self.pointer_x = *x;
                self.pointer_y = *y;
                self.effects.push(MockEffect::Clicked {
                    x: *x,
                    y: *y,
                    button: "right",
                    times: 1,
                });
            }
            DesktopAction::Scroll { x, y, dx, dy } => {
                self.pointer_x = *x;
                self.pointer_y = *y;
                self.effects.push(MockEffect::Scrolled {
                    x: *x,
                    y: *y,
                    dx: *dx,
                    dy: *dy,
                });
            }
            DesktopAction::Press { keys } => {
                self.effects.push(MockEffect::Pressed(keys.clone()));
            }
            DesktopAction::Type { text } => {
                self.typed.push(text.clone());
                self.effects.push(MockEffect::Typed {
                    chars: text.chars().count(),
                });
            }
            DesktopAction::Label { x, y, text } => {
                self.effects.push(MockEffect::Labeled {
                    x: *x,
                    y: *y,
                    chars: text.chars().count(),
                });
            }
            DesktopAction::Box {
                x,
                y,
                width,
                height,
            } => {
                self.effects.push(MockEffect::Boxed {
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                });
            }
            DesktopAction::Line { x1, y1, x2, y2 } => {
                self.effects.push(MockEffect::Lined {
                    x1: *x1,
                    y1: *y1,
                    x2: *x2,
                    y2: *y2,
                });
            }
            DesktopAction::CopyRegion {
                x,
                y,
                width,
                height,
            } => {
                self.effects.push(MockEffect::Copied {
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                });
            }
            DesktopAction::Record { seconds } => {
                self.effects.push(MockEffect::Recorded { seconds: *seconds });
            }
            DesktopAction::Wait { millis } => {
                self.effects.push(MockEffect::Waited { millis: *millis });
            }
        }
    }
}

impl Executor for MockDesktop {
    fn mode(&self) -> &'static str {
        "mock-desktop"
    }

    fn execute(&mut self, action: &DesktopAction, grant: &ExecutionGrant) -> DispatchReport {
        if let Some((process, title)) = &self.require_window {
            let same = process.eq_ignore_ascii_case(&grant.expected_process)
                && title.eq_ignore_ascii_case(&grant.expected_title);
            if !same {
                return DispatchReport::Aborted {
                    reason: "target_changed".into(),
                };
            }
        }
        self.apply(action);
        DispatchReport::Performed
    }
}

impl Executor for Arc<Mutex<MockDesktop>> {
    fn mode(&self) -> &'static str {
        "mock-desktop"
    }

    fn execute(&mut self, action: &DesktopAction, grant: &ExecutionGrant) -> DispatchReport {
        self.lock().expect("mock desktop").execute(action, grant)
    }
}
