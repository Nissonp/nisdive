use nisdive_schema::{contains_bounded, match_seed, DesktopAction, PrivacyMatchKind};

use crate::change::{ChangeDetector, ChangeReport};
use crate::desktop::{
    CaptureTarget, CapturedDesktop, ExtraRule, OcrWord, Rect, Scene, UiNode, WindowShot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberedElement {
    pub overlay_id: u32,
    pub role: String,
    pub name: String,
    pub bounds: Rect,
}

/// The only screen description a planner is allowed to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannerView {
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub pixels: Vec<u8>,
    pub elements: Vec<NumberedElement>,
    pub words: Vec<OcrWord>,
    pub redacted_rects: Vec<Rect>,
    pub foreground_process: String,
    pub foreground_title: String,
    pub fingerprint: u64,
    pub change: ChangeReport,
}

impl PlannerView {
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = ((y * self.width + x) * 4) as usize;
        self.pixels
            .get(index..index + 4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
    }

    /// Screen text with control characters removed. This is untrusted data.
    pub fn untrusted_text(&self) -> String {
        let mut text = String::new();
        for element in &self.elements {
            push_fact(
                &mut text,
                &format!(
                    "#{} {} {}",
                    element.overlay_id, element.role, element.name
                ),
            );
        }
        for word in &self.words {
            push_fact(&mut text, &word.text);
        }
        if text.chars().count() > 8_000 {
            text = text.chars().take(8_000).collect();
        }
        text
    }
}

fn push_fact(out: &mut String, value: &str) {
    if !out.is_empty() {
        out.push('\n');
    }
    for ch in value.chars() {
        if ch.is_control() || ch == '<' || ch == '>' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Blocked { rule_id: String },
    Ready(PlannerView),
}

impl Observation {
    pub fn pixels(&self) -> Option<&[u8]> {
        match self {
            Self::Blocked { .. } => None,
            Self::Ready(view) => Some(&view.pixels),
        }
    }
}

pub fn observe(
    scene: &Scene,
    target: CaptureTarget,
    extras: &[ExtraRule<'_>],
    detector: &mut ChangeDetector,
) -> Result<Observation, &'static str> {
    if let CaptureTarget::Window(id) = target {
        let window = scene
            .windows
            .iter()
            .find(|window| window.id == id)
            .ok_or("window_missing")?;
        if let Some(rule_id) = never_capture(&window.process, &window.title, extras) {
            return Ok(Observation::Blocked { rule_id });
        }
    }
    let captured = scene.capture(target)?;
    Ok(redact_capture(captured, extras, detector))
}

pub fn redact_capture(
    mut captured: CapturedDesktop,
    extras: &[ExtraRule<'_>],
    detector: &mut ChangeDetector,
) -> Observation {
    let mut redacted_rects = Vec::new();
    let image_bounds = captured.image.bounds();
    let blocked_ids: Vec<u64> = captured
        .windows
        .iter()
        .filter(|window| never_capture(&window.process, &window.title, extras).is_some())
        .map(|window| window.id)
        .collect();
    for window in &captured.windows {
        if !blocked_ids.contains(&window.id) {
            continue;
        }
        if let Some(rect) = window.bounds.intersection(image_bounds) {
            blackout(&mut captured.image.rgba, captured.image.width, captured.image.height, image_bounds, rect);
            redacted_rects.push(rect);
        }
    }
    captured.image.words.retain(|word| {
        !redacted_rects
            .iter()
            .any(|rect| rect.intersection(word.bounds).is_some())
    });
    captured
        .elements
        .retain(|element| !blocked_ids.contains(&element.window_id));

    let mut words = captured.image.words.clone();
    redact_lines(
        &mut captured.image.rgba,
        captured.image.width,
        captured.image.height,
        image_bounds,
        &mut words,
        &mut redacted_rects,
    );
    let elements = number_elements(
        &mut captured.image.rgba,
        captured.image.width,
        captured.image.height,
        image_bounds,
        &captured.elements,
        &mut redacted_rects,
    );
    let (process, title) = foreground(&captured.windows, captured.focused_window, &blocked_ids);
    let change = detector.push(
        &captured.image.rgba,
        captured.image.width,
        captured.image.height,
    );
    Observation::Ready(PlannerView {
        fingerprint: fingerprint(&captured.image.rgba),
        width: captured.image.width,
        height: captured.image.height,
        origin_x: captured.image.origin_x,
        origin_y: captured.image.origin_y,
        pixels: captured.image.rgba,
        elements,
        words,
        redacted_rects,
        foreground_process: process,
        foreground_title: title,
        change,
    })
}

pub fn action_context(view: &PlannerView, action: &DesktopAction) -> (String, String, String, bool) {
    let point = match action {
        DesktopAction::Click { x, y }
        | DesktopAction::DoubleClick { x, y }
        | DesktopAction::RightClick { x, y }
        | DesktopAction::Move { x, y }
        | DesktopAction::Scroll { x, y, .. } => Some((*x, *y)),
        _ => None,
    };
    if let Some((x, y)) = point {
        if let Some(element) = view
            .elements
            .iter()
            .rev()
            .find(|element| element.bounds.contains_point(x, y))
        {
            let named = !element.name.is_empty() && element.name != "[redacted]";
            return (
                view.foreground_process.clone(),
                view.foreground_title.clone(),
                element.name.clone(),
                named,
            );
        }
    }
    (
        view.foreground_process.clone(),
        view.foreground_title.clone(),
        String::new(),
        false,
    )
}

fn foreground(windows: &[WindowShot], focused: Option<u64>, blocked: &[u64]) -> (String, String) {
    let allowed = |window: &&WindowShot| !blocked.contains(&window.id);
    if let Some(id) = focused {
        if let Some(window) = windows.iter().find(|window| window.id == id && allowed(window)) {
            return (window.process.clone(), window.title.clone());
        }
    }
    if let Some(window) = windows.iter().rev().find(|window| allowed(window)) {
        return (window.process.clone(), window.title.clone());
    }
    ("explorer.exe".into(), "Desktop".into())
}

fn never_capture(process: &str, title: &str, extras: &[ExtraRule<'_>]) -> Option<String> {
    if let Some(hit) = match_seed(process, title) {
        return Some(hit.rule_id);
    }
    for extra in extras {
        let field = match extra.kind {
            PrivacyMatchKind::Process => process,
            PrivacyMatchKind::Title => title,
        };
        if contains_bounded(field, extra.pattern) {
            return Some(extra.id.to_string());
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Black,
    Blur,
}

fn line_style(text: &str) -> Option<Style> {
    if match_seed("", text).is_some() {
        return Some(Style::Black);
    }
    const BLACK: &[&str] = &[
        "password",
        "passcode",
        "passphrase",
        "secret",
        "social security",
        "account number",
        "routing number",
        "card number",
        "ssn",
    ];
    if BLACK.iter().any(|phrase| contains_bounded(text, phrase)) {
        return Some(Style::Black);
    }
    if looks_like_ssn(text) || looks_like_pan(text) {
        return Some(Style::Black);
    }
    if looks_like_phone(text) {
        return Some(Style::Blur);
    }
    None
}

fn looks_like_ssn(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.windows(11).any(|window| {
        window[3] == b'-'
            && window[6] == b'-'
            && window[..3].iter().all(u8::is_ascii_digit)
            && window[4..6].iter().all(u8::is_ascii_digit)
            && window[7..11].iter().all(u8::is_ascii_digit)
    })
}

fn looks_like_phone(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.windows(12).any(|window| {
        window[3] == b'-'
            && window[7] == b'-'
            && window[..3].iter().all(u8::is_ascii_digit)
            && window[4..7].iter().all(u8::is_ascii_digit)
            && window[8..12].iter().all(u8::is_ascii_digit)
    })
}

fn looks_like_pan(text: &str) -> bool {
    let digits: String = text.chars().filter(|ch| ch.is_ascii_digit()).collect();
    (13..=19).contains(&digits.len()) && text.chars().any(|ch| ch.is_ascii_digit())
}

fn redact_lines(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    frame: Rect,
    words: &mut Vec<OcrWord>,
    rects: &mut Vec<Rect>,
) {
    let groups = group_lines(words);
    let mut drop_all = vec![false; words.len()];
    for group in groups {
        let line = group
            .iter()
            .map(|index| words[*index].text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let Some(style) = line_style(&line) else {
            continue;
        };
        for index in group {
            let bounds = words[index].bounds;
            match style {
                Style::Black => blackout(rgba, width, height, frame, bounds),
                Style::Blur => blur(rgba, width, height, frame, bounds),
            }
            rects.push(bounds);
            drop_all[index] = true;
        }
    }
    let mut index = 0;
    words.retain(|_| {
        let drop = drop_all[index];
        index += 1;
        !drop
    });
}

fn group_lines(words: &[OcrWord]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by_key(|index| (words[*index].bounds.y, words[*index].bounds.x));
    let mut lines: Vec<Vec<usize>> = Vec::new();
    for index in order {
        let attach = lines.last().and_then(|line| {
            let prev = &words[*line.last()?];
            let word = &words[index];
            let gap = word.bounds.x - prev.bounds.right();
            let overlap = word.bounds.y < prev.bounds.bottom() && prev.bounds.y < word.bounds.bottom();
            (overlap && gap <= 16).then_some(())
        });
        if attach.is_some() {
            lines.last_mut().unwrap().push(index);
        } else {
            lines.push(vec![index]);
        }
    }
    lines
}

fn number_elements(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    frame: Rect,
    elements: &[UiNode],
    rects: &mut Vec<Rect>,
) -> Vec<NumberedElement> {
    let mut ordered: Vec<&UiNode> = elements
        .iter()
        .filter(|element| element.bounds.intersection(frame).is_some())
        .collect();
    ordered.sort_by_key(|element| (element.bounds.y, element.bounds.x, element.window_id));
    let mut numbered = Vec::new();
    for (offset, element) in ordered.into_iter().take(80).enumerate() {
        let sensitive = line_style(&element.name) == Some(Style::Black);
        if sensitive {
            if let Some(rect) = element.bounds.intersection(frame) {
                blackout(rgba, width, height, frame, rect);
                rects.push(rect);
            }
        }
        numbered.push(NumberedElement {
            overlay_id: (offset as u32) + 1,
            role: element.role.clone(),
            name: if sensitive {
                "[redacted]".into()
            } else {
                element.name.clone()
            },
            bounds: element.bounds,
        });
    }
    numbered
}

pub fn blackout(rgba: &mut [u8], width: u32, height: u32, frame: Rect, rect: Rect) {
    fill(rgba, width, height, frame, rect, [0, 0, 0, 255]);
}

fn fill(rgba: &mut [u8], width: u32, height: u32, frame: Rect, rect: Rect, color: [u8; 4]) {
    let Some(local) = rect.intersection(frame) else {
        return;
    };
    let x0 = (local.x - frame.x) as u32;
    let y0 = (local.y - frame.y) as u32;
    for y in y0..(y0 + local.height).min(height) {
        for x in x0..(x0 + local.width).min(width) {
            let index = ((y * width + x) * 4) as usize;
            if index + 4 <= rgba.len() {
                rgba[index..index + 4].copy_from_slice(&color);
            }
        }
    }
}

fn blur(rgba: &mut [u8], width: u32, height: u32, frame: Rect, rect: Rect) {
    let Some(local) = rect.intersection(frame) else {
        return;
    };
    let x0 = (local.x - frame.x) as i32;
    let y0 = (local.y - frame.y) as i32;
    let x1 = x0 + local.width as i32;
    let y1 = y0 + local.height as i32;
    let original = rgba.to_vec();
    for y in y0..y1 {
        for x in x0..x1 {
            if x < 0 || y < 0 || x as u32 >= width || y as u32 >= height {
                continue;
            }
            let mut acc = [0u32; 4];
            let mut count = 0u32;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let xx = x + dx;
                    let yy = y + dy;
                    if xx >= 0 && yy >= 0 && (xx as u32) < width && (yy as u32) < height {
                        let index = ((yy as u32 * width + xx as u32) * 4) as usize;
                        for channel in 0..4 {
                            acc[channel] += u32::from(original[index + channel]);
                        }
                        count += 1;
                    }
                }
            }
            if count == 0 {
                continue;
            }
            let index = ((y as u32 * width + x as u32) * 4) as usize;
            for channel in 0..4 {
                rgba[index + channel] = (acc[channel] / count) as u8;
            }
        }
    }
}

fn fingerprint(rgba: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in rgba {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
