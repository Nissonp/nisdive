//! Windows capture and UI Automation. Compiled only for Windows.
//! Never-capture windows are refused before a window-scoped BitBlt.

#![allow(unsafe_code)]

use std::ffi::c_void;

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetDIBits, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, HDC,
    MONITORINFO, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Children,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use crate::change::ChangeDetector;
use crate::desktop::{
    CaptureTarget, CapturedDesktop, OcrWord, RawImage, Rect as ShotRect, UiNode, WindowShot,
};
use crate::host::ForegroundHint;
use crate::pipeline::{redact_capture, Observation};

struct LiveWindow {
    hwnd: HWND,
    process: String,
    title: String,
    bounds: ShotRect,
}

pub fn foreground_hint() -> ForegroundHint {
    let Some(window) = read_foreground() else {
        return ForegroundHint {
            process: "unread".into(),
            title: "unread".into(),
            control_name: String::new(),
            target_named: false,
            x: 0,
            y: 0,
            region_x: 0,
            region_y: 0,
            width: 1,
            height: 1,
            blocked_rule: None,
        };
    };
    let blocked = nisdive_schema::match_seed(&window.process, &window.title).map(|hit| hit.rule_id);
    let control = read_tree(window.hwnd)
        .into_iter()
        .find(|element| !element.name.is_empty())
        .map(|element| element.name)
        .unwrap_or_default();
    ForegroundHint {
        process: window.process,
        title: window.title,
        target_named: !control.is_empty(),
        x: window.bounds.x + window.bounds.width as i32 / 2,
        y: window.bounds.y + window.bounds.height as i32 / 2,
        region_x: window.bounds.x,
        region_y: window.bounds.y,
        width: window.bounds.width.max(1),
        height: window.bounds.height.max(1),
        control_name: control,
        blocked_rule: blocked,
    }
}

pub fn observe_live(target: CaptureTarget, detector: &mut ChangeDetector) -> Result<Observation, String> {
    if let CaptureTarget::Window(id) = target {
        let hwnd = HWND(id as isize);
        let Some(window) = describe(hwnd) else {
            return Err("window_missing".into());
        };
        if let Some(rule_id) = nisdive_schema::match_seed(&window.process, &window.title) {
            return Ok(Observation::Blocked { rule_id: rule_id.rule_id });
        }
    }
    let captured = capture(target)?;
    Ok(redact_capture(captured, &[], detector))
}

fn capture(target: CaptureTarget) -> Result<CapturedDesktop, String> {
    let (origin_x, origin_y, width, height) = match target {
        CaptureTarget::Window(id) => {
            let hwnd = HWND(id as isize);
            let window = describe(hwnd).ok_or("window_missing")?;
            (window.bounds.x, window.bounds.y, window.bounds.width, window.bounds.height)
        }
        CaptureTarget::Monitor(id) => {
            let monitors = monitors();
            let monitor = monitors
                .into_iter()
                .find(|item| item.0 == id)
                .ok_or("monitor_missing")?;
            (monitor.1.x, monitor.1.y, monitor.1.width, monitor.1.height)
        }
        CaptureTarget::Desktop => virtual_bounds()?,
    };
    if width == 0 || height == 0 || width > 8_000 || height > 8_000 {
        return Err("frame_bounds".into());
    }
    let rgba = blit(origin_x, origin_y, width, height)?;
    let mut windows = top_windows();
    let focused = unsafe { GetForegroundWindow() };
    // Some foreground windows (for example a Windows notification toast) are not
    // returned by EnumWindows. Without this, the focused window is missing from the
    // list, the foreground falls back to an unrelated window, and the policy check
    // refuses every action with target_changed.
    if focused.0 != 0 && !windows.iter().any(|window| window.id == focused.0 as usize as u64) {
        if let Some(window) = describe(focused) {
            windows.insert(
                0,
                WindowShot {
                    id: focused.0 as usize as u64,
                    process: window.process,
                    title: window.title,
                    bounds: window.bounds,
                },
            );
        }
    }
    let mut elements = Vec::new();
    if let Some(window) = windows.iter().find(|window| Some(window.id) == focused_id(focused)) {
        elements = read_tree(HWND(window.id as isize));
    }
    Ok(CapturedDesktop {
        image: RawImage {
            width,
            height,
            origin_x,
            origin_y,
            rgba,
            words: Vec::<OcrWord>::new(),
        },
        windows,
        elements,
        focused_window: focused_id(focused),
    })
}

fn focused_id(hwnd: HWND) -> Option<u64> {
    if hwnd.0 == 0 {
        None
    } else {
        Some(hwnd.0 as usize as u64)
    }
}

fn virtual_bounds() -> Result<(i32, i32, u32, u32), String> {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if width <= 0 || height <= 0 {
            return Err("no_monitor".into());
        }
        Ok((x, y, width as u32, height as u32))
    }
}

fn monitors() -> Vec<(u32, ShotRect)> {
    let mut found = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(monitor_cb),
            LPARAM(&mut found as *mut Vec<(u32, ShotRect)> as isize),
        );
    }
    if found.is_empty() {
        if let Ok((x, y, width, height)) = virtual_bounds() {
            found.push((1, ShotRect::new(x, y, width, height)));
        }
    }
    found
}

unsafe extern "system" fn monitor_cb(
    monitor: windows::Win32::Graphics::Gdi::HMONITOR,
    _dc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let list = &mut *(data.0 as *mut Vec<(u32, ShotRect)>);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        let rect = info.rcMonitor;
        let id = (list.len() as u32) + 1;
        list.push((
            id,
            ShotRect::new(
                rect.left,
                rect.top,
                (rect.right - rect.left).max(0) as u32,
                (rect.bottom - rect.top).max(0) as u32,
            ),
        ));
    }
    BOOL(1)
}

fn blit(origin_x: i32, origin_y: i32, width: u32, height: u32) -> Result<Vec<u8>, String> {
    unsafe {
        let screen = GetDC(HWND::default());
        if screen.is_invalid() {
            return Err("capture_failed".into());
        }
        let memory = CreateCompatibleDC(screen);
        if memory.is_invalid() {
            let _ = ReleaseDC(HWND::default(), screen);
            return Err("capture_failed".into());
        }
        let bitmap = CreateCompatibleBitmap(screen, width as i32, height as i32);
        if bitmap.is_invalid() {
            let _ = DeleteDC(memory);
            let _ = ReleaseDC(HWND::default(), screen);
            return Err("capture_failed".into());
        }
        let previous = SelectObject(memory, bitmap);
        let copied = BitBlt(
            memory,
            0,
            0,
            width as i32,
            height as i32,
            screen,
            origin_x,
            origin_y,
            SRCCOPY,
        );
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height,
            Some(bgra.as_mut_ptr() as *mut c_void),
            &mut header,
            DIB_RGB_COLORS,
        );
        SelectObject(memory, previous);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(HWND::default(), screen);
        if copied.is_err() || rows == 0 {
            return Err("capture_failed".into());
        }
        let mut rgba = vec![0u8; bgra.len()];
        for pixel in 0..(width as usize * height as usize) {
            let index = pixel * 4;
            rgba[index] = bgra[index + 2];
            rgba[index + 1] = bgra[index + 1];
            rgba[index + 2] = bgra[index];
            rgba[index + 3] = 255;
        }
        Ok(rgba)
    }
}

fn top_windows() -> Vec<WindowShot> {
    let mut found = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(window_cb),
            LPARAM(&mut found as *mut Vec<WindowShot> as isize),
        );
    }
    found
}

unsafe extern "system" fn window_cb(hwnd: HWND, data: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd).as_bool() {
        if let Some(window) = describe(hwnd) {
            let list = &mut *(data.0 as *mut Vec<WindowShot>);
            if list.len() < 40 {
                list.push(WindowShot {
                    id: hwnd.0 as usize as u64,
                    process: window.process,
                    title: window.title,
                    bounds: window.bounds,
                });
            }
        }
    }
    BOOL(1)
}

fn read_foreground() -> Option<LiveWindow> {
    let hwnd = unsafe { GetForegroundWindow() };
    describe(hwnd)
}

fn describe(hwnd: HWND) -> Option<LiveWindow> {
    if hwnd.0 == 0 {
        return None;
    }
    let title = window_text(hwnd);
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return None;
    }
    let bounds = ShotRect::new(
        rect.left,
        rect.top,
        (rect.right - rect.left).max(0) as u32,
        (rect.bottom - rect.top).max(0) as u32,
    );
    Some(LiveWindow {
        hwnd,
        process: process_name(hwnd).unwrap_or_else(|| "unknown.exe".into()),
        title,
        bounds,
    })
}

fn window_text(hwnd: HWND) -> String {
    let mut buffer = [0u16; 300];
    let count = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if count <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..count as usize])
}

fn process_name(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut buffer = [0u16; 260];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if ok.is_err() || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buffer[..len as usize]);
        Some(full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string())
    }
}

fn read_tree(hwnd: HWND) -> Vec<UiNode> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let auto: IUIAutomation = match CoCreateInstance(
            &CUIAutomation,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        ) {
            Ok(auto) => auto,
            Err(_) => return Vec::new(),
        };
        let root: IUIAutomationElement = match auto.ElementFromHandle(hwnd) {
            Ok(root) => root,
            Err(_) => return Vec::new(),
        };
        let condition = match auto.CreateTrueCondition() {
            Ok(condition) => condition,
            Err(_) => return Vec::new(),
        };
        let array = match root.FindAll(TreeScope_Children, &condition) {
            Ok(array) => array,
            Err(_) => return node_from(&root, hwnd).into_iter().collect(),
        };
        let len = array.Length().unwrap_or(0).clamp(0, 80);
        let mut nodes = Vec::new();
        for index in 0..len {
            if let Ok(element) = array.GetElement(index) {
                if let Some(node) = node_from(&element, hwnd) {
                    nodes.push(node);
                }
            }
        }
        nodes
    }
}

fn node_from(element: &IUIAutomationElement, hwnd: HWND) -> Option<UiNode> {
    unsafe {
        let role = element
            .CurrentLocalizedControlType()
            .ok()
            .map(|value| value.to_string())
            .unwrap_or_default();
        if !interactive(&role) {
            return None;
        }
        let name = element
            .CurrentName()
            .ok()
            .map(|value| value.to_string())
            .unwrap_or_default();
        let rect = element.CurrentBoundingRectangle().ok()?;
        Some(UiNode {
            role,
            name,
            bounds: ShotRect::new(
                rect.left,
                rect.top,
                (rect.right - rect.left).max(0) as u32,
                (rect.bottom - rect.top).max(0) as u32,
            ),
            window_id: hwnd.0 as u64,
        })
    }
}

fn interactive(role: &str) -> bool {
    let role = role.to_ascii_lowercase();
    [
        "button", "edit", "link", "check", "radio", "combo", "list item", "menu item", "tab",
        "slider", "tree item", "document", "text", "split", "hyperlink",
    ]
    .iter()
    .any(|needle| role.contains(needle))
}
