//! Guide chrome drawn above other windows.
//!
//! Marks use screen coordinates. A mark that intersects a never-capture
//! rectangle is omitted, so the overlay does not paint on those windows and
//! does not copy their pixels. Windows creates one click-through layered
//! window. Tests use [`MockOverlay`].

#![deny(unsafe_code)]

#[cfg(windows)]
#[allow(unsafe_code)]
mod win;

#[cfg(windows)]
pub use win::WindowsOverlay;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl ScreenRect {
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }

    pub fn intersects(self, other: ScreenRect) -> bool {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        self.right().min(other.right()) > x0 && self.bottom().min(other.bottom()) > y0
    }

    pub fn contains_point(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    Tag { id: u32, bounds: ScreenRect },
    Label { x: i32, y: i32, text: String },
    Box { bounds: ScreenRect },
    Line { x1: i32, y1: i32, x2: i32, y2: i32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub monitors: Vec<ScreenRect>,
    pub blocked: Vec<ScreenRect>,
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrawOp {
    StrokeRect {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Line {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    Text {
        x: i32,
        y: i32,
        text: String,
    },
}

#[derive(Debug, Clone)]
pub struct GuideInput {
    pub guide: bool,
    pub show_numbers: bool,
    pub capture_blocked: bool,
    pub elements: Vec<Mark>,
    pub chrome: Vec<Mark>,
    pub blocked: Vec<ScreenRect>,
    pub monitors: Vec<ScreenRect>,
}

pub trait GuideOverlay: Send {
    fn present(&mut self, frame: &Frame);
    fn clear(&mut self);
    fn is_shown(&self) -> bool;
}

/// What to paint. `None` means the overlay must be cleared.
pub fn plan_overlay(input: &GuideInput) -> Option<Frame> {
    if input.capture_blocked || (!input.guide && !input.show_numbers && input.chrome.is_empty()) {
        return None;
    }
    let mut marks = Vec::new();
    if input.guide || input.show_numbers {
        marks.extend(input.elements.iter().cloned());
    }
    marks.extend(input.chrome.iter().cloned());
    let frame = Frame {
        monitors: input.monitors.clone(),
        blocked: input.blocked.clone(),
        marks,
    };
    if compose(&frame).is_empty() {
        None
    } else {
        Some(frame)
    }
}

pub fn compose(frame: &Frame) -> Vec<DrawOp> {
    let mut ops = Vec::new();
    for mark in &frame.marks {
        if covered(mark, &frame.blocked) {
            continue;
        }
        match mark {
            Mark::Tag { id, bounds } => {
                ops.push(DrawOp::StrokeRect {
                    x: bounds.x,
                    y: bounds.y,
                    width: bounds.width.max(1),
                    height: bounds.height.max(1),
                });
                ops.push(DrawOp::Text {
                    x: bounds.x,
                    y: bounds.y,
                    text: id.to_string(),
                });
            }
            Mark::Label { x, y, text } => ops.push(DrawOp::Text {
                x: *x,
                y: *y,
                text: text.clone(),
            }),
            Mark::Box { bounds } => ops.push(DrawOp::StrokeRect {
                x: bounds.x,
                y: bounds.y,
                width: bounds.width.max(1),
                height: bounds.height.max(1),
            }),
            Mark::Line { x1, y1, x2, y2 } => ops.push(DrawOp::Line {
                x1: *x1,
                y1: *y1,
                x2: *x2,
                y2: *y2,
            }),
        }
    }
    ops
}

pub fn to_local(x: i32, y: i32, origin_x: i32, origin_y: i32) -> (i32, i32) {
    (x.saturating_sub(origin_x), y.saturating_sub(origin_y))
}

fn covered(mark: &Mark, blocked: &[ScreenRect]) -> bool {
    let bounds = match mark {
        Mark::Tag { bounds, .. } | Mark::Box { bounds } => *bounds,
        Mark::Label { x, y, text } => ScreenRect::new(*x, *y, text.chars().count() as u32 * 8, 18),
        Mark::Line { x1, y1, x2, y2 } => {
            let x = (*x1).min(*x2);
            let y = (*y1).min(*y2);
            ScreenRect::new(x, y, (*x1).abs_diff(*x2).max(1), (*y1).abs_diff(*y2).max(1))
        }
    };
    blocked
        .iter()
        .any(|area| area.intersects(bounds) || area.contains_point(bounds.x, bounds.y))
}

#[derive(Debug, Default)]
pub struct MockOverlay {
    pub shown: bool,
    pub clear_count: u32,
    pub ops: Vec<DrawOp>,
}

impl GuideOverlay for MockOverlay {
    fn present(&mut self, frame: &Frame) {
        let ops = compose(frame);
        if ops.is_empty() {
            self.clear();
            return;
        }
        self.shown = true;
        self.ops = ops;
    }

    fn clear(&mut self) {
        self.shown = false;
        self.ops.clear();
        self.clear_count = self.clear_count.saturating_add(1);
    }

    fn is_shown(&self) -> bool {
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compose, plan_overlay, to_local, DrawOp, Frame, GuideInput, GuideOverlay, Mark,
        MockOverlay, ScreenRect,
    };

    fn monitors() -> Vec<ScreenRect> {
        vec![
            ScreenRect::new(0, 0, 1920, 1080),
            ScreenRect::new(1920, 0, 1920, 1080),
        ]
    }

    #[test]
    fn numbers_boxes_and_lines_keep_screen_coordinates_and_skip_private_windows() {
        let frame = Frame {
            monitors: monitors(),
            blocked: vec![ScreenRect::new(0, 0, 400, 300)],
            marks: vec![
                Mark::Tag {
                    id: 1,
                    bounds: ScreenRect::new(20, 20, 80, 24),
                },
                Mark::Tag {
                    id: 2,
                    bounds: ScreenRect::new(2000, 40, 90, 28),
                },
                Mark::Label {
                    x: 2010,
                    y: 80,
                    text: "Save".into(),
                },
                Mark::Box {
                    bounds: ScreenRect::new(2000, 40, 90, 28),
                },
                Mark::Line {
                    x1: 2040,
                    y1: 20,
                    x2: 2040,
                    y2: 40,
                },
                Mark::Label {
                    x: 30,
                    y: 40,
                    text: "account".into(),
                },
            ],
        };
        let ops = compose(&frame);
        assert!(ops.iter().all(|op| match op {
            DrawOp::Text { text, .. } => text != "1" && text != "account",
            DrawOp::StrokeRect { x, .. } => *x >= 1920,
            DrawOp::Line { x1, x2, .. } => *x1 >= 1920 && *x2 >= 1920,
        }));
        assert!(ops.iter().any(|op| matches!(
            op,
            DrawOp::Text { x: 2000, y: 40, text } if text == "2"
        )));
        assert!(ops.iter().any(|op| matches!(
            op,
            DrawOp::Text { text, .. } if text == "Save"
        )));
        assert!(ops
            .iter()
            .any(|op| matches!(op, DrawOp::StrokeRect { x: 2000, .. })));
        assert!(ops.iter().any(|op| matches!(
            op,
            DrawOp::Line {
                x1: 2040,
                y1: 20,
                x2: 2040,
                y2: 40
            }
        )));
        assert_eq!(to_local(2000, 40, -1920, 0), (3920, 40));
        assert!(frame.monitors[1].contains_point(2000, 40));
    }

    #[test]
    fn escape_and_guide_off_clear_and_a_blocked_capture_draws_nothing() {
        let elements = vec![Mark::Tag {
            id: 7,
            bounds: ScreenRect::new(8, 8, 40, 16),
        }];
        let shown = compose(
            &plan_overlay(&GuideInput {
                guide: true,
                show_numbers: true,
                capture_blocked: false,
                elements: elements.clone(),
                chrome: vec![Mark::Box {
                    bounds: ScreenRect::new(8, 8, 40, 16),
                }],
                blocked: Vec::new(),
                monitors: monitors(),
            })
            .expect("guide mode paints"),
        );
        assert!(shown
            .iter()
            .any(|op| matches!(op, DrawOp::Text { text, .. } if text == "7")));

        assert!(plan_overlay(&GuideInput {
            guide: false,
            show_numbers: false,
            capture_blocked: false,
            elements,
            chrome: Vec::new(),
            blocked: Vec::new(),
            monitors: monitors(),
        })
        .is_none());

        let mut overlay = MockOverlay::default();
        overlay.present(&Frame {
            monitors: monitors(),
            blocked: Vec::new(),
            marks: vec![Mark::Tag {
                id: 3,
                bounds: ScreenRect::new(4, 4, 10, 10),
            }],
        });
        assert!(overlay.is_shown());
        overlay.clear();
        assert!(!overlay.is_shown());
        assert!(overlay.ops.is_empty());
        assert_eq!(overlay.clear_count, 1);

        assert!(plan_overlay(&GuideInput {
            guide: true,
            show_numbers: true,
            capture_blocked: true,
            elements: vec![Mark::Tag {
                id: 4,
                bounds: ScreenRect::new(1, 1, 8, 8),
            }],
            chrome: Vec::new(),
            blocked: Vec::new(),
            monitors: monitors(),
        })
        .is_none());
    }
}
