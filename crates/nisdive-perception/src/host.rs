use crate::change::ChangeDetector;
use crate::desktop::{CaptureTarget, Monitor, Rect, Scene, SceneWindow, UiNode};
use crate::pipeline::{observe, Observation};

/// What the shell needs in order to build a policy context without pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForegroundHint {
    pub process: String,
    pub title: String,
    pub control_name: String,
    pub target_named: bool,
    pub x: i32,
    pub y: i32,
    pub region_x: i32,
    pub region_y: i32,
    pub width: u32,
    pub height: u32,
    pub blocked_rule: Option<String>,
}

pub struct HostDesktop {
    scene: Scene,
    detector: ChangeDetector,
    #[cfg(windows)]
    live: bool,
}

impl HostDesktop {
    pub fn system() -> Self {
        Self {
            scene: fixture_scene(),
            detector: ChangeDetector::new(32),
            #[cfg(windows)]
            live: true,
        }
    }

    pub fn observe(&mut self, target: CaptureTarget) -> Result<Observation, String> {
        #[cfg(windows)]
        if self.live {
            return crate::win::observe_live(target, &mut self.detector);
        }
        observe(&self.scene, target, &[], &mut self.detector).map_err(|err| err.to_string())
    }

    pub fn foreground(&self) -> ForegroundHint {
        #[cfg(windows)]
        if self.live {
            return crate::win::foreground_hint();
        }
        hint_from_scene(&self.scene)
    }
}

pub fn fixture_scene() -> Scene {
    Scene {
        monitors: vec![Monitor {
            id: 1,
            bounds: Rect::new(0, 0, 1280, 720),
            primary: true,
            fill: [16, 32, 41, 255],
        }],
        windows: vec![SceneWindow {
            id: 1,
            process: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
            bounds: Rect::new(80, 60, 900, 560),
            fill: [246, 241, 231, 255],
            elements: vec![UiNode {
                role: "edit".into(),
                name: "Text Editor".into(),
                bounds: Rect::new(120, 140, 420, 48),
                window_id: 1,
            }],
            words: Vec::new(),
        }],
        focused: 1,
    }
}

pub fn hint_from_scene(scene: &Scene) -> ForegroundHint {
    let window = scene
        .windows
        .iter()
        .find(|window| window.id == scene.focused)
        .or_else(|| scene.windows.last());
    let Some(window) = window else {
        return ForegroundHint {
            process: "explorer.exe".into(),
            title: "Desktop".into(),
            control_name: String::new(),
            target_named: false,
            x: 640,
            y: 360,
            region_x: 0,
            region_y: 0,
            width: 1280,
            height: 720,
            blocked_rule: None,
        };
    };
    let blocked = nisdive_schema::match_seed(&window.process, &window.title).map(|hit| hit.rule_id);
    let control = window
        .elements
        .iter()
        .find(|element| !element.name.is_empty())
        .map(|element| element.name.clone())
        .unwrap_or_default();
    ForegroundHint {
        process: window.process.clone(),
        title: window.title.clone(),
        control_name: control.clone(),
        target_named: !control.is_empty(),
        x: window.bounds.x + window.bounds.width as i32 / 2,
        y: window.bounds.y + window.bounds.height as i32 / 2,
        region_x: window.bounds.x,
        region_y: window.bounds.y,
        width: window.bounds.width.max(1),
        height: window.bounds.height.max(1),
        blocked_rule: blocked,
    }
}
