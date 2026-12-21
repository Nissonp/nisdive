use nisdive_schema::PrivacyMatchKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn contains_point(self, px: i32, py: i32) -> bool {
        px >= self.x
            && py >= self.y
            && px < self.x.saturating_add(self.width as i32)
            && py < self.y.saturating_add(self.height as i32)
    }

    pub fn right(self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }

    pub fn intersection(self, other: Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 > x0 && y1 > y0 {
            Some(Rect::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    Desktop,
    Monitor(u32),
    Window(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub id: u32,
    pub bounds: Rect,
    pub primary: bool,
    pub fill: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNode {
    pub role: String,
    pub name: String,
    pub bounds: Rect,
    pub window_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrWord {
    pub text: String,
    pub bounds: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneWindow {
    pub id: u64,
    pub process: String,
    pub title: String,
    pub bounds: Rect,
    pub fill: [u8; 4],
    pub elements: Vec<UiNode>,
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone)]
pub struct Scene {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<SceneWindow>,
    pub focused: u64,
}

#[derive(Debug, Clone)]
pub struct RawImage {
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub rgba: Vec<u8>,
    pub words: Vec<OcrWord>,
}

impl RawImage {
    pub fn bounds(&self) -> Rect {
        Rect::new(self.origin_x, self.origin_y, self.width, self.height)
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = ((y * self.width + x) * 4) as usize;
        self.rgba.get(index..index + 4).map(|p| [p[0], p[1], p[2], p[3]])
    }
}

#[derive(Debug, Clone)]
pub struct WindowShot {
    pub id: u64,
    pub process: String,
    pub title: String,
    pub bounds: Rect,
}

#[derive(Debug, Clone)]
pub struct CapturedDesktop {
    pub image: RawImage,
    pub windows: Vec<WindowShot>,
    pub elements: Vec<UiNode>,
    pub focused_window: Option<u64>,
}

/// Lane-local never-capture rule. Seeded rules are applied even when this is empty.
#[derive(Debug, Clone, Copy)]
pub struct ExtraRule<'a> {
    pub id: &'a str,
    pub kind: PrivacyMatchKind,
    pub pattern: &'a str,
}

impl Scene {
    pub fn capture(&self, target: CaptureTarget) -> Result<CapturedDesktop, &'static str> {
        let frame = match target {
            CaptureTarget::Desktop => union_bounds(&self.monitors).ok_or("no_monitor")?,
            CaptureTarget::Monitor(id) => self
                .monitors
                .iter()
                .find(|monitor| monitor.id == id)
                .map(|monitor| monitor.bounds)
                .ok_or("monitor_missing")?,
            CaptureTarget::Window(id) => self
                .windows
                .iter()
                .find(|window| window.id == id)
                .map(|window| window.bounds)
                .ok_or("window_missing")?,
        };
        if frame.width == 0 || frame.height == 0 || frame.width > 16_000 || frame.height > 16_000 {
            return Err("frame_bounds");
        }
        let mut rgba = vec![0u8; frame.width as usize * frame.height as usize * 4];
        for y in 0..frame.height {
            for x in 0..frame.width {
                let vx = frame.x + x as i32;
                let vy = frame.y + y as i32;
                let color = self.color_at(vx, vy);
                let index = ((y * frame.width + x) * 4) as usize;
                rgba[index..index + 4].copy_from_slice(&color);
            }
        }
        let mut words = Vec::new();
        for window in &self.windows {
            if !window.bounds.intersection(frame).is_some() {
                continue;
            }
            for word in &window.words {
                if let Some(local) = word.bounds.intersection(frame) {
                    paint_stripes(&mut rgba, frame, local);
                    words.push(OcrWord {
                        text: word.text.clone(),
                        bounds: local,
                    });
                }
            }
        }
        let windows = self
            .windows
            .iter()
            .filter(|window| window.bounds.intersection(frame).is_some())
            .map(|window| WindowShot {
                id: window.id,
                process: window.process.clone(),
                title: window.title.clone(),
                bounds: window.bounds,
            })
            .collect();
        let elements = self
            .windows
            .iter()
            .flat_map(|window| window.elements.iter().cloned())
            .filter(|element| element.bounds.intersection(frame).is_some())
            .collect();
        Ok(CapturedDesktop {
            image: RawImage {
                width: frame.width,
                height: frame.height,
                origin_x: frame.x,
                origin_y: frame.y,
                rgba,
                words,
            },
            windows,
            elements,
            focused_window: self.windows.iter().any(|window| window.id == self.focused).then_some(self.focused),
        })
    }

    fn color_at(&self, x: i32, y: i32) -> [u8; 4] {
        if let Some(window) = self
            .windows
            .iter()
            .rev()
            .find(|window| window.bounds.contains_point(x, y))
        {
            return window.fill;
        }
        self.monitors
            .iter()
            .find(|monitor| monitor.bounds.contains_point(x, y))
            .map(|monitor| monitor.fill)
            .unwrap_or([0, 0, 0, 0])
    }
}

fn union_bounds(monitors: &[Monitor]) -> Option<Rect> {
    let mut iter = monitors.iter().map(|monitor| monitor.bounds);
    let first = iter.next()?;
    let mut x0 = first.x;
    let mut y0 = first.y;
    let mut x1 = first.right();
    let mut y1 = first.bottom();
    for bounds in iter {
        x0 = x0.min(bounds.x);
        y0 = y0.min(bounds.y);
        x1 = x1.max(bounds.right());
        y1 = y1.max(bounds.bottom());
    }
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some(Rect::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
    }
}

fn paint_stripes(rgba: &mut [u8], frame: Rect, local: Rect) {
    let x0 = (local.x - frame.x).max(0) as u32;
    let y0 = (local.y - frame.y).max(0) as u32;
    let x1 = x0 + local.width;
    let y1 = y0 + local.height;
    for y in y0..y1.min(frame.height) {
        for x in x0..x1.min(frame.width) {
            let color = if x % 2 == 0 {
                [20, 220, 20, 255]
            } else {
                [220, 20, 20, 255]
            };
            let index = ((y * frame.width + x) * 4) as usize;
            rgba[index..index + 4].copy_from_slice(&color);
        }
    }
}
