//! One click-through, topmost, layered window over the virtual screen.
//!
//! The window does not take mouse input and does not read pixels from other
//! applications. It only paints the draw commands it is given.

#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreatePen, DeleteDC, DeleteObject, GetDC, GetStockObject,
    LineTo, MoveToEx, Rectangle, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TextOutW,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DEFAULT_GUI_FONT,
    DIB_RGB_COLORS, HDC, HGDIOBJ, HOLLOW_BRUSH, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, RegisterClassW, SetWindowPos,
    ShowWindow, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HMENU, HWND_TOPMOST,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WINDOW_EX_STYLE, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::{compose, to_local, DrawOp, Frame, GuideOverlay};

const CLASS_NAME: &[u16] = &[
    b'N' as u16,
    b'i' as u16,
    b's' as u16,
    b'D' as u16,
    b'i' as u16,
    b'v' as u16,
    b'e' as u16,
    b'G' as u16,
    b'u' as u16,
    b'i' as u16,
    b'd' as u16,
    b'e' as u16,
    0,
];
const TITLE: &[u16] = &[
    b'N' as u16,
    b'i' as u16,
    b's' as u16,
    b'D' as u16,
    b'i' as u16,
    b'v' as u16,
    b'e' as u16,
    0,
];

static CLASS_READY: AtomicBool = AtomicBool::new(false);

pub struct WindowsOverlay {
    hwnd: HWND,
    origin_x: i32,
    origin_y: i32,
    width: i32,
    height: i32,
}

impl WindowsOverlay {
    pub fn new() -> Self {
        Self {
            hwnd: HWND(0),
            origin_x: 0,
            origin_y: 0,
            width: 0,
            height: 0,
        }
    }

    fn destroy(&mut self) {
        if self.hwnd.0 != 0 {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND(0);
        }
        self.width = 0;
        self.height = 0;
    }

    fn ensure(&mut self) -> bool {
        unsafe {
            let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if width <= 0 || height <= 0 || width > 32_000 || height > 32_000 {
                self.destroy();
                return false;
            }
            if self.hwnd.0 != 0
                && self.origin_x == origin_x
                && self.origin_y == origin_y
                && self.width == width
                && self.height == height
            {
                return true;
            }
            self.destroy();
            if !register_class() {
                return false;
            }
            let ex = WINDOW_EX_STYLE(
                WS_EX_LAYERED.0
                    | WS_EX_TRANSPARENT.0
                    | WS_EX_TOPMOST.0
                    | WS_EX_NOACTIVATE.0
                    | WS_EX_TOOLWINDOW.0,
            );
            let hwnd = CreateWindowExW(
                ex,
                PCWSTR(CLASS_NAME.as_ptr()),
                PCWSTR(TITLE.as_ptr()),
                WS_POPUP,
                origin_x,
                origin_y,
                width,
                height,
                HWND(0),
                HMENU(0),
                instance(),
                None,
            );
            if hwnd.0 == 0 {
                return false;
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                origin_x,
                origin_y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            self.hwnd = hwnd;
            self.origin_x = origin_x;
            self.origin_y = origin_y;
            self.width = width;
            self.height = height;
            true
        }
    }
}

impl Default for WindowsOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl GuideOverlay for WindowsOverlay {
    fn present(&mut self, frame: &Frame) {
        let ops = compose(frame);
        if ops.is_empty() || !self.ensure() {
            self.clear();
            return;
        }
        unsafe {
            if !paint(
                self.hwnd,
                self.origin_x,
                self.origin_y,
                self.width,
                self.height,
                &ops,
            ) {
                self.destroy();
                return;
            }
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn clear(&mut self) {
        if self.hwnd.0 != 0 {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.destroy();
    }

    fn is_shown(&self) -> bool {
        self.hwnd.0 != 0
    }
}

impl Drop for WindowsOverlay {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn instance() -> windows::Win32::Foundation::HINSTANCE {
    match GetModuleHandleW(PCWSTR::null()) {
        Ok(module) => windows::Win32::Foundation::HINSTANCE(module.0),
        Err(_) => windows::Win32::Foundation::HINSTANCE(0),
    }
}

unsafe fn register_class() -> bool {
    if CLASS_READY.load(Ordering::Relaxed) {
        return true;
    }
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance(),
        hIcon: Default::default(),
        hCursor: Default::default(),
        hbrBackground: Default::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(CLASS_NAME.as_ptr()),
    };
    if RegisterClassW(&class) == 0 && !CLASS_READY.load(Ordering::Relaxed) {
        return false;
    }
    CLASS_READY.store(true, Ordering::Relaxed);
    true
}

unsafe fn paint(
    hwnd: HWND,
    origin_x: i32,
    origin_y: i32,
    width: i32,
    height: i32,
    ops: &[DrawOp],
) -> bool {
    let screen = GetDC(HWND(0));
    if screen.is_invalid() {
        return false;
    }
    let memory = CreateCompatibleDC(screen);
    if memory.is_invalid() {
        let _ = ReleaseDC(HWND(0), screen);
        return false;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0 as _,
            biSizeImage: (width as u32)
                .saturating_mul(height as u32)
                .saturating_mul(4),
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: Default::default(),
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap = match CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, HANDLE(0), 0) {
        Ok(bitmap) if !bitmap.is_invalid() && !bits.is_null() => bitmap,
        _ => {
            let _ = DeleteDC(memory);
            let _ = ReleaseDC(HWND(0), screen);
            return false;
        }
    };
    let previous = SelectObject(memory, bitmap);
    let _ = info;
    draw_ops(memory, origin_x, origin_y, width, height, ops);
    let count = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    premultiply(std::slice::from_raw_parts_mut(bits as *mut u8, count));
    let destination = POINT {
        x: origin_x,
        y: origin_y,
    };
    let size = SIZE {
        cx: width,
        cy: height,
    };
    let source = POINT { x: 0, y: 0 };
    let blend = windows::Win32::Graphics::Gdi::BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let painted = UpdateLayeredWindow(
        hwnd,
        screen,
        Some(&destination),
        Some(&size),
        memory,
        Some(&source),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    )
    .is_ok();
    if !previous.is_invalid() {
        SelectObject(memory, previous);
    }
    let _ = DeleteObject(bitmap);
    let _ = DeleteDC(memory);
    let _ = ReleaseDC(HWND(0), screen);
    painted
}

unsafe fn draw_ops(dc: HDC, origin_x: i32, origin_y: i32, width: i32, height: i32, ops: &[DrawOp]) {
    let sand = COLORREF(0x004A_A8E2);
    let pen = CreatePen(PS_SOLID, 3, sand);
    let hollow = GetStockObject(HOLLOW_BRUSH);
    let font = GetStockObject(DEFAULT_GUI_FONT);
    let previous_pen = if !pen.is_invalid() {
        SelectObject(dc, pen)
    } else {
        HGDIOBJ::default()
    };
    if !hollow.is_invalid() {
        SelectObject(dc, hollow);
    }
    if !font.is_invalid() {
        SelectObject(dc, font);
    }
    let _ = SetBkMode(dc, TRANSPARENT);
    let _ = SetTextColor(dc, sand);
    for op in ops {
        match op {
            DrawOp::StrokeRect {
                x,
                y,
                width: w,
                height: h,
            } => {
                let (x, y) = to_local(*x, *y, origin_x, origin_y);
                if x >= width || y >= height {
                    continue;
                }
                let _ = Rectangle(
                    dc,
                    x,
                    y,
                    x.saturating_add(*w as i32),
                    y.saturating_add(*h as i32),
                );
            }
            DrawOp::Line { x1, y1, x2, y2 } => {
                let (x1, y1) = to_local(*x1, *y1, origin_x, origin_y);
                let (x2, y2) = to_local(*x2, *y2, origin_x, origin_y);
                let _ = MoveToEx(dc, x1, y1, None);
                let _ = LineTo(dc, x2, y2);
            }
            DrawOp::Text { x, y, text } => {
                let (x, y) = to_local(*x, *y, origin_x, origin_y);
                if text.is_empty() || x >= width || y >= height {
                    continue;
                }
                let wide: Vec<u16> = text.encode_utf16().collect();
                let _ = TextOutW(dc, x, y, &wide);
            }
        }
    }
    if !pen.is_invalid() {
        if !previous_pen.is_invalid() {
            SelectObject(dc, previous_pen);
        }
        let _ = DeleteObject(pen);
    }
}

fn premultiply(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        if pixel[0] | pixel[1] | pixel[2] == 0 {
            pixel[3] = 0;
            continue;
        }
        let alpha = 220u16;
        pixel[0] = ((pixel[0] as u16) * alpha / 255) as u8;
        pixel[1] = ((pixel[1] as u16) * alpha / 255) as u8;
        pixel[2] = ((pixel[2] as u16) * alpha / 255) as u8;
        pixel[3] = alpha as u8;
    }
}
