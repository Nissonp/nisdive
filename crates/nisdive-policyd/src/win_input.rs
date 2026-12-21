//! Win32 input for the policy process. There is no shell tool here.
//! Clicks and typing re-read the foreground window immediately before SendInput.

#![allow(unsafe_code)]

use std::thread;
use std::time::Duration;

use nisdive_policy::{DesktopAction, DispatchReport, ExecutionGrant, Executor};
use nisdive_schema::match_seed;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_F1, VK_F10, VK_F11, VK_F12, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8,
    VK_F9, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowTextW, GetWindowThreadProcessId,
    SetForegroundWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_SHOWNORMAL,
};

use nisdive_policy::ForegroundProbe;
use nisdive_policy::{LiveWindow, ProbeRead};

pub struct WindowsProbe;

impl ForegroundProbe for WindowsProbe {
    fn read(&mut self) -> ProbeRead {
        match live_window() {
            Some((process, title)) => ProbeRead::Ready(LiveWindow { process, title }),
            None => ProbeRead::Failed,
        }
    }
}

pub struct WindowsExecutor;

impl Executor for WindowsExecutor {
    fn mode(&self) -> &'static str {
        "windows-sendinput"
    }

    fn execute(&mut self, action: &DesktopAction, grant: &ExecutionGrant) -> DispatchReport {
        match action {
            DesktopAction::Label { .. }
            | DesktopAction::Box { .. }
            | DesktopAction::Line { .. } => DispatchReport::Performed,
            DesktopAction::Wait { millis } => {
                thread::sleep(Duration::from_millis(u64::from(*millis)));
                DispatchReport::Performed
            }
            DesktopAction::Record { seconds } => {
                // The interval is honored. No microphone is opened.
                thread::sleep(Duration::from_secs(u64::from(*seconds)));
                DispatchReport::Performed
            }
            other => {
                if let Err(report) = recheck(grant) {
                    return report;
                }
                perform(other)
            }
        }
    }
}

fn recheck(grant: &ExecutionGrant) -> Result<(), DispatchReport> {
    let Some((process, title)) = live_window() else {
        return Err(aborted("target_unverified"));
    };
    if match_seed(&process, &title).is_some() {
        return Err(aborted("never_capture"));
    }
    if !process.eq_ignore_ascii_case(grant.expected_process.trim())
        || !title.eq_ignore_ascii_case(grant.expected_title.trim())
    {
        return Err(aborted("target_changed"));
    }
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0 != 0 {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    Ok(())
}

fn perform(action: &DesktopAction) -> DispatchReport {
    let ok = unsafe {
        match action {
            DesktopAction::Open { target } => open_target(target),
            DesktopAction::Move { x, y } => move_to(*x, *y),
            DesktopAction::Click { x, y } => click_at(*x, *y, false, false),
            DesktopAction::DoubleClick { x, y } => click_at(*x, *y, false, true),
            DesktopAction::RightClick { x, y } => click_at(*x, *y, true, false),
            DesktopAction::Scroll { x, y, dy, .. } => scroll_at(*x, *y, *dy),
            DesktopAction::Press { keys } => press_keys(keys),
            DesktopAction::Type { text } => type_text(text),
            DesktopAction::CopyRegion {
                x,
                y,
                width,
                height,
            } => copy_region(*x, *y, *width, *height),
            DesktopAction::Label { .. }
            | DesktopAction::Box { .. }
            | DesktopAction::Line { .. }
            | DesktopAction::Record { .. }
            | DesktopAction::Wait { .. } => true,
        }
    };
    if ok {
        DispatchReport::Performed
    } else {
        aborted("input_failed")
    }
}

fn aborted(reason: &str) -> DispatchReport {
    DispatchReport::Aborted {
        reason: reason.to_string(),
    }
}

unsafe fn open_target(target: &str) -> bool {
    let mut wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let instance = ShellExecuteW(
        HWND(0),
        PCWSTR(operation.as_ptr()),
        PCWSTR(wide.as_mut_ptr()),
        PCWSTR::null(),
        PCWSTR::null(),
        SW_SHOWNORMAL,
    );
    instance.0 as isize > 32
}

unsafe fn move_to(x: i32, y: i32) -> bool {
    let (dx, dy) = absolute(x, y);
    send(&[mouse(dx, dy, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, 0)])
}

unsafe fn click_at(x: i32, y: i32, right: bool, twice: bool) -> bool {
    let (dx, dy) = absolute(x, y);
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let (down, up) = if right {
        (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
    } else {
        (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
    };
    let mut events = vec![mouse(dx, dy, flags, 0), mouse(dx, dy, down, 0), mouse(dx, dy, up, 0)];
    if twice {
        events.push(mouse(dx, dy, down, 0));
        events.push(mouse(dx, dy, up, 0));
    }
    send(&events)
}

unsafe fn scroll_at(x: i32, y: i32, dy: i32) -> bool {
    let (dx, dy_abs) = absolute(x, y);
    let wheel = (dy.clamp(-20, 20) * 120) as u32;
    send(&[
        mouse(dx, dy_abs, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, 0),
        mouse(dx, dy_abs, MOUSEEVENTF_WHEEL, wheel),
    ])
}

unsafe fn press_keys(keys: &[String]) -> bool {
    let mut mapped = Vec::new();
    for key in keys {
        let Some(vk) = virtual_key(key) else {
            return false;
        };
        mapped.push(vk);
    }
    let mut events = Vec::new();
    for vk in &mapped {
        events.push(key_vk(*vk, false));
    }
    for vk in mapped.iter().rev() {
        events.push(key_vk(*vk, true));
    }
    send(&events)
}

unsafe fn type_text(text: &str) -> bool {
    let mut events = Vec::new();
    for unit in text.encode_utf16() {
        events.push(key_unicode(unit, false));
        events.push(key_unicode(unit, true));
    }
    send(&events)
}

unsafe fn copy_region(x: i32, y: i32, width: u32, height: u32) -> bool {
    if width == 0 || height == 0 || width > 4_000 || height > 4_000 {
        return false;
    }
    let Some(dib) = region_dib(x, y, width, height) else {
        return false;
    };
    if OpenClipboard(HWND(0)).is_err() {
        return false;
    }
    let _ = EmptyClipboard();
    let handle = GlobalAlloc(GMEM_MOVEABLE, dib.len());
    let ok = if let Ok(handle) = handle {
        let locked = GlobalLock(handle);
        if locked.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), locked as *mut u8, dib.len());
        let _ = GlobalUnlock(handle);
        SetClipboardData(8u32, HANDLE(handle.0 as isize)).is_ok()
    } else {
        false
    };
    let _ = CloseClipboard();
    ok
}

unsafe fn region_dib(x: i32, y: i32, width: u32, height: u32) -> Option<Vec<u8>> {
    let screen = GetDC(HWND(0));
    if screen.is_invalid() {
        return None;
    }
    let memory = CreateCompatibleDC(screen);
    let bitmap = CreateCompatibleBitmap(screen, width as i32, height as i32);
    if memory.is_invalid() || bitmap.is_invalid() {
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(HWND(0), screen);
        return None;
    }
    let previous = SelectObject(memory, bitmap);
    let copied = BitBlt(memory, 0, 0, width as i32, height as i32, screen, x, y, SRCCOPY);
    let header_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let pixels = width as usize * height as usize * 4;
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: header_size as u32,
            biWidth: width as i32,
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    let mut bgra = vec![0u8; pixels];
    let rows = GetDIBits(
        memory,
        bitmap,
        0,
        height,
        Some(bgra.as_mut_ptr() as *mut std::ffi::c_void),
        &mut info,
        DIB_RGB_COLORS,
    );
    SelectObject(memory, previous);
    let _ = DeleteObject(bitmap);
    let _ = DeleteDC(memory);
    let _ = ReleaseDC(HWND(0), screen);
    if copied.is_err() || rows == 0 {
        return None;
    }
    let mut dib = Vec::with_capacity(header_size + pixels);
    dib.extend_from_slice(std::slice::from_raw_parts(
        &info.bmiHeader as *const BITMAPINFOHEADER as *const u8,
        header_size,
    ));
    dib.extend_from_slice(&bgra);
    Some(dib)
}

unsafe fn absolute(x: i32, y: i32) -> (i32, i32) {
    let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
    let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
    let nx = (x - origin_x).clamp(0, width - 1);
    let ny = (y - origin_y).clamp(0, height - 1);
    let ax = (i64::from(nx) * 65535 / i64::from((width - 1).max(1))) as i32;
    let ay = (i64::from(ny) * 65535 / i64::from((height - 1).max(1))) as i32;
    (ax, ay)
}

unsafe fn send(events: &[INPUT]) -> bool {
    if events.is_empty() {
        return false;
    }
    SendInput(events, std::mem::size_of::<INPUT>() as i32) as usize == events.len()
}

fn mouse(dx: i32, dy: i32, flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_vk(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_unicode(unit: u16, up: bool) -> INPUT {
    let flags = if up {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn virtual_key(name: &str) -> Option<VIRTUAL_KEY> {
    Some(match name.to_ascii_lowercase().as_str() {
        "ctrl" => VK_CONTROL,
        "shift" => VK_SHIFT,
        "alt" => VK_MENU,
        "enter" => VK_RETURN,
        "tab" => VK_TAB,
        "escape" => VK_ESCAPE,
        "backspace" => VK_BACK,
        "delete" => VK_DELETE,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "space" => VK_SPACE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "f1" => VK_F1,
        "f2" => VK_F2,
        "f3" => VK_F3,
        "f4" => VK_F4,
        "f5" => VK_F5,
        "f6" => VK_F6,
        "f7" => VK_F7,
        "f8" => VK_F8,
        "f9" => VK_F9,
        "f10" => VK_F10,
        "f11" => VK_F11,
        "f12" => VK_F12,
        other if other.len() == 1 => {
            let byte = other.as_bytes()[0];
            if byte.is_ascii_digit() {
                VIRTUAL_KEY(u16::from(byte))
            } else if byte.is_ascii_alphabetic() {
                VIRTUAL_KEY(u16::from(byte.to_ascii_uppercase()))
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

fn live_window() -> Option<(String, String)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0 == 0 {
            return None;
        }
        let mut buffer = [0u16; 300];
        let count = GetWindowTextW(hwnd, &mut buffer);
        let title = if count > 0 {
            String::from_utf16_lossy(&buffer[..count as usize])
        } else {
            String::new()
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut name = [0u16; 260];
        let mut len = name.len() as u32;
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        if read.is_err() || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&name[..len as usize]);
        let file = full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string();
        Some((file, title))
    }
}
