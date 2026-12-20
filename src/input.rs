//! Dual-controller XInput poller (P1 Jason / P2 Lucia) and edge-triggered hotkeys.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::state::*;
use crate::win32::*;

type FnXInputGetState =
    extern "system" fn(dw_user_index: DWORD, p_state: *mut XINPUT_STATE) -> DWORD;

static XINPUT_MOD: AtomicUsize = AtomicUsize::new(0);
static XINPUT_GET_STATE: AtomicUsize = AtomicUsize::new(0);
static F11_WAS_DOWN: AtomicBool = AtomicBool::new(false);

pub fn init_input() {
    unsafe {
        let mut h = LoadLibraryA(b"xinput1_4.dll\0".as_ptr());
        if h.is_null() {
            h = LoadLibraryA(b"xinput9_1_0.dll\0".as_ptr());
        }
        if !h.is_null() {
            let fn_ptr = GetProcAddress(h, b"XInputGetState\0".as_ptr());
            if !fn_ptr.is_null() {
                XINPUT_MOD.store(h as usize, Ordering::Release);
                XINPUT_GET_STATE.store(fn_ptr as usize, Ordering::Release);
                log_line("Input: XInput initialized (dual-controller P1/P2 ready).");
                return;
            }
            FreeLibrary(h);
        }
    }
    log_line("Input: XInput DLL not available; keyboard hotkeys still active.");
}

pub fn shutdown_input() {
    XINPUT_GET_STATE.store(0, Ordering::Release);
    let h = XINPUT_MOD.swap(0, Ordering::AcqRel) as HMODULE;
    if !h.is_null() {
        unsafe {
            FreeLibrary(h);
        }
    }
}

#[inline]
fn apply_deadzone(v: i16) -> i32 {
    const DZ: i32 = 4500;
    let iv = v as i32;
    if iv > -DZ && iv < DZ {
        0
    } else {
        // Scale to -100..100 for clean HUD/log diagnostics
        (iv * 100) / 32767
    }
}

/// Polls all 4 XInput slots once for diagnostic logging.
pub fn log_all_xinput_slots() {
    let fn_addr = XINPUT_GET_STATE.load(Ordering::Acquire);
    if fn_addr == 0 {
        return;
    }
    let get_state: FnXInputGetState = unsafe { core::mem::transmute(fn_addr) };
    let mut msg = StackBuf::<160>::new();
    msg.push_str("Input scan (XInput slots 0..3):");
    for idx in 0..4u32 {
        let mut st = XINPUT_STATE::default();
        let ok = get_state(idx, &mut st) == 0;
        msg.push_str(" [");
        msg.push_u64(idx as u64);
        msg.push_str(if ok { ":OK]" } else { ":--]" });
    }
    if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
        log_line(s);
    }
}

/// Polls P1 (Jason) and P2 (Lucia) controllers via XInput. Returns true if state changed.
pub fn poll_controllers() -> bool {
    let fn_addr = XINPUT_GET_STATE.load(Ordering::Acquire);
    if fn_addr == 0 {
        return false;
    }
    let get_state: FnXInputGetState = unsafe { core::mem::transmute(fn_addr) };

    let swap = SWAP_PLAYERS.load(Ordering::Relaxed);
    let p1_idx = if swap {
        P2_PAD_INDEX.load(Ordering::Relaxed)
    } else {
        P1_PAD_INDEX.load(Ordering::Relaxed)
    };
    let p2_idx = if swap {
        P1_PAD_INDEX.load(Ordering::Relaxed)
    } else {
        P2_PAD_INDEX.load(Ordering::Relaxed)
    };

    let mut st1 = XINPUT_STATE::default();
    let c1 = get_state(p1_idx, &mut st1) == 0;
    let prev_c1 = P1_PAD_CONNECTED.swap(c1, Ordering::Relaxed);
    let b1 = if c1 { st1.Gamepad.wButtons as u32 } else { 0 };
    let prev_b1 = P1_BUTTONS.swap(b1, Ordering::Relaxed);
    let lx1 = if c1 { apply_deadzone(st1.Gamepad.sThumbLX) } else { 0 };
    let ly1 = if c1 { apply_deadzone(st1.Gamepad.sThumbLY) } else { 0 };
    let rx1 = if c1 { apply_deadzone(st1.Gamepad.sThumbRX) } else { 0 };
    let ry1 = if c1 { apply_deadzone(st1.Gamepad.sThumbRY) } else { 0 };
    let prev_lx1 = P1_LX.swap(lx1, Ordering::Relaxed);
    let prev_ly1 = P1_LY.swap(ly1, Ordering::Relaxed);
    P1_RX.store(rx1, Ordering::Relaxed);
    P1_RY.store(ry1, Ordering::Relaxed);

    let mut st2 = XINPUT_STATE::default();
    let c2 = get_state(p2_idx, &mut st2) == 0;
    let prev_c2 = P2_PAD_CONNECTED.swap(c2, Ordering::Relaxed);
    let b2 = if c2 { st2.Gamepad.wButtons as u32 } else { 0 };
    let prev_b2 = P2_BUTTONS.swap(b2, Ordering::Relaxed);
    let lx2 = if c2 { apply_deadzone(st2.Gamepad.sThumbLX) } else { 0 };
    let ly2 = if c2 { apply_deadzone(st2.Gamepad.sThumbLY) } else { 0 };
    let rx2 = if c2 { apply_deadzone(st2.Gamepad.sThumbRX) } else { 0 };
    let ry2 = if c2 { apply_deadzone(st2.Gamepad.sThumbRY) } else { 0 };
    let lt2 = if c2 { st2.Gamepad.bLeftTrigger as u32 } else { 0 };
    let rt2 = if c2 { st2.Gamepad.bRightTrigger as u32 } else { 0 };
    let prev_lx2 = P2_LX.swap(lx2, Ordering::Relaxed);
    let prev_ly2 = P2_LY.swap(ly2, Ordering::Relaxed);
    P2_RX.store(rx2, Ordering::Relaxed);
    P2_RY.store(ry2, Ordering::Relaxed);
    P2_LT.store(lt2, Ordering::Relaxed);
    P2_RT.store(rt2, Ordering::Relaxed);

    if c1 != prev_c1 || c2 != prev_c2 {
        log_all_xinput_slots();
    }
    if b1 != prev_b1 && b1 != 0 {
        let mut msg = StackBuf::<128>::new();
        msg.push_str("Pad P1[");
        msg.push_u64(p1_idx as u64);
        msg.push_str("] btn=");
        msg.push_hex(b1 as usize);
        msg.push_str(" L=(");
        msg.push_i32(lx1);
        msg.push_str(",");
        msg.push_i32(ly1);
        msg.push_str(")");
        if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
            log_line(s);
        }
    }
    if b2 != prev_b2 && b2 != 0 {
        let mut msg = StackBuf::<128>::new();
        msg.push_str("Pad P2[");
        msg.push_u64(p2_idx as u64);
        msg.push_str("] btn=");
        msg.push_hex(b2 as usize);
        msg.push_str(" L=(");
        msg.push_i32(lx2);
        msg.push_str(",");
        msg.push_i32(ly2);
        msg.push_str(") R=(");
        msg.push_i32(rx2);
        msg.push_str(",");
        msg.push_i32(ry2);
        msg.push_str(")");
        if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
            log_line(s);
        }
    }

    (c1 != prev_c1)
        || (c2 != prev_c2)
        || (b1 != prev_b1)
        || (b2 != prev_b2)
        || ((lx1 / 10) != (prev_lx1 / 10))
        || ((ly1 / 10) != (prev_ly1 / 10))
        || ((lx2 / 10) != (prev_lx2 / 10))
        || ((ly2 / 10) != (prev_ly2 / 10))
}

/// Writes P2 (Pad1) analog/button state + split state to `..\scripts\.data\jason_lucia_coop.json`
/// so `jason_lucia_coop.luau` can drive the partner character and alternate-frame camera.
pub fn write_p2_bridge_json(module: HMODULE) {
    let path = build_relative_path(module, "..\\scripts\\.data\\jason_lucia_coop.json");
    let p2_ok = P2_PAD_CONNECTED.load(Ordering::Relaxed);
    let lx = P2_LX.load(Ordering::Relaxed);
    let ly = P2_LY.load(Ordering::Relaxed);
    let rx = P2_RX.load(Ordering::Relaxed);
    let ry = P2_RY.load(Ordering::Relaxed);
    let lt = P2_LT.load(Ordering::Relaxed);
    let rt = P2_RT.load(Ordering::Relaxed);
    let btn = P2_BUTTONS.load(Ordering::Relaxed);
    let split = if SPLIT_ENABLED.load(Ordering::Relaxed) { 1u64 } else { 0u64 };
    let slot = ((PRESENT_COUNT.load(Ordering::Relaxed) & 1) as u64)
        ^ (if SWAP_PLAYERS.load(Ordering::Relaxed) { 1u64 } else { 0u64 });

    let mut json = StackBuf::<256>::new();
    json.push_str("{\"p2_ok\":");
    json.push_str(if p2_ok { "true" } else { "false" });
    json.push_str(",\"p2_lx\":");
    json.push_i32(lx);
    json.push_str(",\"p2_ly\":");
    json.push_i32(ly);
    json.push_str(",\"p2_rx\":");
    json.push_i32(rx);
    json.push_str(",\"p2_ry\":");
    json.push_i32(ry);
    json.push_str(",\"p2_lt\":");
    json.push_u64(lt as u64);
    json.push_str(",\"p2_rt\":");
    json.push_u64(rt as u64);
    json.push_str(",\"p2_btn\":");
    json.push_u64(btn as u64);
    json.push_str(",\"split\":");
    json.push_u64(split);
    json.push_str(",\"slot\":");
    json.push_u64(slot);
    json.push_str("}");

    let h = unsafe {
        CreateFileA(
            path.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            core::ptr::null_mut(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            core::ptr::null_mut(),
        )
    };
    if h != INVALID_HANDLE_VALUE && !h.is_null() {
        let mut written: DWORD = 0;
        unsafe {
            WriteFile(
                h,
                json.as_ptr(),
                json.len as DWORD,
                &mut written,
                core::ptr::null_mut(),
            );
            CloseHandle(h);
        }
    }
}

/// Polls F11 hotkeys. Returns true if any visual state changed and overlay should repaint.
pub fn poll_hotkeys() -> bool {
    let f11_down = unsafe { (GetAsyncKeyState(VK_F11) as u16 & 0x8000) != 0 };
    let was_down = F11_WAS_DOWN.swap(f11_down, Ordering::Relaxed);
    if !f11_down || was_down {
        return false;
    }

    let shift = unsafe { (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0 };
    let ctrl = unsafe { (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0 };
    let alt = unsafe { (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0 };

    if shift {
        let cur = SplitLayout::from_u32(SPLIT_LAYOUT.load(Ordering::Relaxed));
        let next = match cur {
            SplitLayout::SideBySide => SplitLayout::TopBottom,
            SplitLayout::TopBottom => SplitLayout::SideBySide,
        };
        SPLIT_LAYOUT.store(next as u32, Ordering::Relaxed);
        log_line(match next {
            SplitLayout::SideBySide => "Hotkey [Shift+F11]: Layout -> Side-by-Side (50/50)",
            SplitLayout::TopBottom => "Hotkey [Shift+F11]: Layout -> Top-Bottom (50/50)",
        });
    } else if ctrl {
        let swapped = !SWAP_PLAYERS.load(Ordering::Relaxed);
        SWAP_PLAYERS.store(swapped, Ordering::Relaxed);
        log_line(if swapped {
            "Hotkey [Ctrl+F11]: Swapped controllers (P1=Pad1, P2=Pad0)"
        } else {
            "Hotkey [Ctrl+F11]: Normal controllers (P1=Pad0, P2=Pad1)"
        });
    } else if alt {
        let vis = !OVERLAY_VISIBLE.load(Ordering::Relaxed);
        OVERLAY_VISIBLE.store(vis, Ordering::Relaxed);
        log_line(if vis {
            "Hotkey [Alt+F11]: Overlay HUD -> ON"
        } else {
            "Hotkey [Alt+F11]: Overlay HUD -> OFF"
        });
    } else {
        let enabled = !SPLIT_ENABLED.load(Ordering::Relaxed);
        SPLIT_ENABLED.store(enabled, Ordering::Relaxed);
        if enabled {
            SPLIT_FRAME_COUNTER.store(0, Ordering::Release);
            VP_DIAG_REMAINING.store(24, Ordering::Relaxed);
        }
        log_line(if enabled {
            "Hotkey [F11]: Split-Screen -> ENABLED (slot reset to 0)"
        } else {
            "Hotkey [F11]: Split-Screen -> DISABLED"
        });
    }
    true
}
