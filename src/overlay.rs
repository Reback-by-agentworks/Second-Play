//! Ultra-lightweight click-through Win32 split-screen divider & RAM/Pad HUD overlay.
//! Zero heap allocations, zero D3D12 PSO interference, hidden when split-screen is off.

use core::sync::atomic::Ordering;
use crate::state::*;
use crate::win32::*;

const COLOR_KEY: COLORREF = rgb(255, 0, 255);
const OVERLAY_CLASS: &[u8] = b"SecondPlayOverlayWnd\0";

pub struct Overlay {
    hwnd: HWND,
    hinstance: HINSTANCE,
    last_rect: RECT,
    visible: bool,
}

impl Overlay {
    pub fn new(hinstance: HINSTANCE) -> Self {
        let wc = WNDCLASSA {
            style: 0,
            lpfnWndProc: overlay_wnd_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: core::ptr::null_mut(),
            hCursor: core::ptr::null_mut(),
            hbrBackground: core::ptr::null_mut(),
            lpszMenuName: core::ptr::null(),
            lpszClassName: OVERLAY_CLASS.as_ptr(),
        };
        unsafe {
            RegisterClassA(&wc);
        }

        let hwnd = unsafe {
            CreateWindowExA(
                WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                OVERLAY_CLASS.as_ptr(),
                b"SecondPlay Overlay\0".as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                hinstance,
                core::ptr::null_mut(),
            )
        };

        if !hwnd.is_null() {
            unsafe {
                SetLayeredWindowAttributes(hwnd, COLOR_KEY, 255, LWA_COLORKEY);
                ShowWindow(hwnd, SW_HIDE);
            }
        }

        Self {
            hwnd,
            hinstance,
            last_rect: RECT::default(),
            visible: false,
        }
    }

    pub fn pump_messages(&self) {
        if self.hwnd.is_null() {
            return;
        }
        unsafe {
            let mut msg: MSG = core::mem::zeroed();
            while PeekMessageA(&mut msg, self.hwnd, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageA(&msg);
            }
        }
    }

    pub fn sync(&mut self, force_repaint: bool) {
        if self.hwnd.is_null() {
            return;
        }

        let should_show = SPLIT_ENABLED.load(Ordering::Relaxed)
            && OVERLAY_VISIBLE.load(Ordering::Relaxed);
        let game_hwnd = GAME_HWND.load(Ordering::Acquire) as HWND;
        let fg_hwnd = unsafe { GetForegroundWindow() };

        if !should_show
            || game_hwnd.is_null()
            || fg_hwnd != game_hwnd
            || unsafe { IsWindow(game_hwnd) == 0 || IsWindowVisible(game_hwnd) == 0 }
        {
            if self.visible {
                unsafe {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
            return;
        }

        let mut cr = RECT::default();
        let mut pt = POINT::default();
        unsafe {
            if GetClientRect(game_hwnd, &mut cr) == 0 {
                return;
            }
            ClientToScreen(game_hwnd, &mut pt);
        }
        let w = cr.right - cr.left;
        let h = cr.bottom - cr.top;
        if w < 64 || h < 64 {
            return;
        }

        let target = RECT {
            left: pt.x,
            top: pt.y,
            right: pt.x + w,
            bottom: pt.y + h,
        };

        let moved = target.left != self.last_rect.left
            || target.top != self.last_rect.top
            || target.right != self.last_rect.right
            || target.bottom != self.last_rect.bottom;

        if moved || !self.visible {
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    target.left,
                    target.top,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.last_rect = target;
            self.visible = true;
            unsafe {
                InvalidateRect(self.hwnd, core::ptr::null(), TRUE);
            }
        } else if force_repaint {
            unsafe {
                InvalidateRect(self.hwnd, core::ptr::null(), FALSE);
            }
        }
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                DestroyWindow(self.hwnd);
                UnregisterClassA(OVERLAY_CLASS.as_ptr(), self.hinstance);
            }
            self.hwnd = core::ptr::null_mut();
        }
    }
}

extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            unsafe {
                paint_overlay(hwnd);
            }
            0
        }
        _ => unsafe { DefWindowProcA(hwnd, msg, wparam, lparam) },
    }
}

unsafe fn paint_overlay(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = core::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }

    let mut rc = RECT::default();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    // Fill with transparent color key
    let key_brush = CreateSolidBrush(COLOR_KEY);
    FillRect(hdc, &rc, key_brush);
    DeleteObject(key_brush);

    let layout = SplitLayout::from_u32(SPLIT_LAYOUT.load(Ordering::Relaxed));

    // Crisp 2px split divider line
    let divider_pen = CreatePen(PS_SOLID, 2, rgb(0, 220, 255));
    let old_pen = SelectObject(hdc, divider_pen);
    match layout {
        SplitLayout::SideBySide => {
            let mid_x = w / 2;
            MoveToEx(hdc, mid_x, 0, core::ptr::null_mut());
            LineTo(hdc, mid_x, h);
        }
        SplitLayout::TopBottom => {
            let mid_y = h / 2;
            MoveToEx(hdc, 0, mid_y, core::ptr::null_mut());
            LineTo(hdc, w, mid_y);
        }
    }
    SelectObject(hdc, old_pen);
    DeleteObject(divider_pen);

    // Compact badge font
    let font = CreateFontA(
        16,
        0,
        0,
        0,
        FW_BOLD,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        DEFAULT_PITCH,
        b"Consolas\0".as_ptr(),
    );
    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT_BK);

    let swap = SWAP_PLAYERS.load(Ordering::Relaxed);
    let p1_ok = P1_PAD_CONNECTED.load(Ordering::Relaxed);
    let p2_ok = P2_PAD_CONNECTED.load(Ordering::Relaxed);
    let p1_btn = P1_BUTTONS.load(Ordering::Relaxed);
    let p2_btn = P2_BUTTONS.load(Ordering::Relaxed);
    let p1_lx = P1_LX.load(Ordering::Relaxed);
    let p1_ly = P1_LY.load(Ordering::Relaxed);
    let p2_lx = P2_LX.load(Ordering::Relaxed);
    let p2_ly = P2_LY.load(Ordering::Relaxed);

    // P1 badge (Jason) with live gamepad diagnostics
    let mut p1_txt = StackBuf::<96>::new();
    p1_txt.push_str("P1 JASON [PAD");
    p1_txt.push_u64(if swap { 1 } else { 0 });
    p1_txt.push_str(if p1_ok { ":OK] L:" } else { ":--] L:" });
    p1_txt.push_i32(p1_lx);
    p1_txt.push_str(",");
    p1_txt.push_i32(p1_ly);
    if p1_btn != 0 {
        p1_txt.push_str(" B:");
        p1_txt.push_hex(p1_btn as usize);
    }
    draw_badge(hdc, 12, 10, p1_txt.as_slice(), rgb(80, 240, 140));

    // P2 badge (Lucia) with live gamepad diagnostics
    let mut p2_txt = StackBuf::<96>::new();
    p2_txt.push_str("P2 LUCIA [PAD");
    p2_txt.push_u64(if swap { 0 } else { 1 });
    p2_txt.push_str(if p2_ok { ":OK] L:" } else { ":--] L:" });
    p2_txt.push_i32(p2_lx);
    p2_txt.push_str(",");
    p2_txt.push_i32(p2_ly);
    if p2_btn != 0 {
        p2_txt.push_str(" B:");
        p2_txt.push_hex(p2_btn as usize);
    }
    let (p2_x, p2_y) = match layout {
        SplitLayout::SideBySide => (w / 2 + 12, 10),
        SplitLayout::TopBottom => (12, h / 2 + 10),
    };
    draw_badge(hdc, p2_x, p2_y, p2_txt.as_slice(), rgb(255, 130, 200));

    // RAM budget badge (important on 16GB system)
    let ws_mb = PROC_WS_MB.load(Ordering::Relaxed);
    let sys_used = SYS_USED_MB.load(Ordering::Relaxed);
    let sys_tot = SYS_TOTAL_MB.load(Ordering::Relaxed);
    let warn_mb = RAM_WARN_MB.load(Ordering::Relaxed);

    let mut ram_txt = StackBuf::<96>::new();
    ram_txt.push_str("SP RAM: ");
    ram_txt.push_u64(ws_mb as u64);
    ram_txt.push_str("MB | SYS ");
    ram_txt.push_u64(sys_used as u64);
    ram_txt.push_str("/");
    ram_txt.push_u64(sys_tot as u64);
    ram_txt.push_str("MB");
    if sys_used >= warn_mb {
        ram_txt.push_str(" [LOW RAM!]");
    }
    let ram_color = if sys_used >= warn_mb {
        rgb(255, 90, 90)
    } else {
        rgb(230, 230, 230)
    };
    draw_badge(hdc, (w / 2 - 140).max(12), h - 28, ram_txt.as_slice(), ram_color);

    SelectObject(hdc, old_font);
    DeleteObject(font);
    EndPaint(hwnd, &ps);
}

unsafe fn draw_badge(hdc: HDC, x: INT, y: INT, text: &[u8], fg: COLORREF) {
    let bg = CreateSolidBrush(rgb(18, 20, 26));
    let bg_rect = RECT {
        left: x - 4,
        top: y - 2,
        right: x + (text.len() as INT) * 8 + 6,
        bottom: y + 18,
    };
    FillRect(hdc, &bg_rect, bg);
    DeleteObject(bg);

    SetTextColor(hdc, fg);
    TextOutA(hdc, x, y, text.as_ptr(), text.len() as INT);
}
