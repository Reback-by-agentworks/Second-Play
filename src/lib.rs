//! SecondPlay — Ultra-low-RAM split-screen prototype mod (.asi) for VODKA (GTA VI).
//! Pure `#![no_std]` Windows x64 DLL (no CRT, zero heap allocations on hot path).

#![no_std]
#![no_main]

mod d3d12_hook;
mod input;
mod overlay;
mod state;
mod vicehook;
mod win32;

use core::ffi::c_void;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::d3d12_hook::{install_hooks, uninstall_hooks};
use crate::input::{init_input, poll_controllers, poll_hotkeys, shutdown_input};
use crate::overlay::Overlay;
use crate::state::*;
use crate::vicehook::{init_vicehook, shutdown_vicehook};
use crate::win32::*;

static MODULE_HANDLE: AtomicUsize = AtomicUsize::new(0);
static WORKER_THREAD: AtomicUsize = AtomicUsize::new(0);

// Required CRT-free symbols for `#![no_std]` + `/NODEFAULTLIB` on Windows x64
#[used]
#[no_mangle]
pub static _fltused: i32 = 0;

#[no_mangle]
pub unsafe extern "C" fn memset(dest: *mut c_void, c: i32, n: usize) -> *mut c_void {
    let dst = dest as *mut u8;
    let mut i = 0;
    while i < n {
        core::ptr::write_volatile(dst.add(i), c as u8);
        i += 1;
    }
    dest
}

#[no_mangle]
pub unsafe extern "C" fn memcpy(dest: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    let dst = dest as *mut u8;
    let s = src as *const u8;
    let mut i = 0;
    while i < n {
        core::ptr::write_volatile(dst.add(i), core::ptr::read_volatile(s.add(i)));
        i += 1;
    }
    dest
}

#[no_mangle]
pub unsafe extern "C" fn memcmp(s1: *const c_void, s2: *const c_void, n: usize) -> i32 {
    let a_ptr = s1 as *const u8;
    let b_ptr = s2 as *const u8;
    let mut i = 0;
    while i < n {
        let a = *a_ptr.add(i);
        let b = *b_ptr.add(i);
        if a != b {
            return (a as i32) - (b as i32);
        }
        i += 1;
    }
    0
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe {
            Sleep(1000);
        }
    }
}

/// Exported telemetry snapshot for diagnostics & automated smoke tests.
#[repr(C)]
pub struct SecondPlayStats {
    pub hook_status: i32,
    pub split_enabled: u32,
    pub split_layout: u32,
    pub backbuffer_w: u32,
    pub backbuffer_h: u32,
    pub proc_ws_mb: u32,
    pub sys_used_mb: u32,
    pub sys_avail_mb: u32,
    pub present_count: u64,
    pub viewport_intercept_count: u64,
}

#[no_mangle]
pub extern "C" fn SecondPlay_GetStats(out: *mut SecondPlayStats) {
    if out.is_null() {
        return;
    }
    unsafe {
        (*out) = SecondPlayStats {
            hook_status: HOOK_STATUS.load(Ordering::Relaxed),
            split_enabled: if SPLIT_ENABLED.load(Ordering::Relaxed) { 1 } else { 0 },
            split_layout: SPLIT_LAYOUT.load(Ordering::Relaxed),
            backbuffer_w: BACKBUFFER_W.load(Ordering::Relaxed),
            backbuffer_h: BACKBUFFER_H.load(Ordering::Relaxed),
            proc_ws_mb: PROC_WS_MB.load(Ordering::Relaxed),
            sys_used_mb: SYS_USED_MB.load(Ordering::Relaxed),
            sys_avail_mb: SYS_AVAIL_MB.load(Ordering::Relaxed),
            present_count: PRESENT_COUNT.load(Ordering::Relaxed),
            viewport_intercept_count: VIEWPORT_INTERCEPT_COUNT.load(Ordering::Relaxed),
        };
    }
}

#[no_mangle]
pub extern "C" fn SecondPlay_SetSplitEnabled(enabled: u32) {
    SPLIT_ENABLED.store(enabled != 0, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn SecondPlay_SetLayout(layout: u32) {
    SPLIT_LAYOUT.store(if layout == 1 { 1 } else { 0 }, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn SecondPlay_Shutdown() {
    SHUTDOWN_FLAG.store(true, Ordering::Release);
}

extern "system" fn worker_thread(_param: *mut c_void) -> DWORD {
    let hmod = MODULE_HANDLE.load(Ordering::Acquire) as HMODULE;
    log_init(hmod);
    log_line("SecondPlay v0.1.0 initialized (no_std, ultra-low-RAM build).");
    log_line("Hotkeys: F11=Toggle Split | Shift+F11=Layout | Ctrl+F11=Swap Pads | Alt+F11=HUD");

    load_config(hmod);
    init_input();
    refresh_ram_stats();

    {
        let mut msg = StackBuf::<160>::new();
        msg.push_str("Initial RAM: proc=");
        msg.push_u64(PROC_WS_MB.load(Ordering::Relaxed) as u64);
        msg.push_str("MB sys_used=");
        msg.push_u64(SYS_USED_MB.load(Ordering::Relaxed) as u64);
        msg.push_str("/");
        msg.push_u64(SYS_TOTAL_MB.load(Ordering::Relaxed) as u64);
        msg.push_str("MB avail=");
        msg.push_u64(SYS_AVAIL_MB.load(Ordering::Relaxed) as u64);
        msg.push_str("MB");
        if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
            log_line(s);
        }
    }

    let mut hooks_installed = false;
    let mut vh_ready = false;
    let mut overlay = Overlay::new(hmod);
    let mut tick_count: u32 = 0;

    while !SHUTDOWN_FLAG.load(Ordering::Acquire) {
        if !hooks_installed && (tick_count % 4 == 0) {
            hooks_installed = install_hooks(hmod);
        }
        if !vh_ready && (tick_count % 8 == 0) {
            vh_ready = init_vicehook(hmod);
        }

        overlay.pump_messages();

        let mut dirty = poll_hotkeys();
        if poll_controllers() {
            dirty = true;
        }

        // Refresh RAM stats every ~256 ms (16 ticks * 16 ms)
        if (tick_count & 0x0F) == 0 {
            refresh_ram_stats();
            dirty = true;
        }

        overlay.sync(dirty);

        tick_count = tick_count.wrapping_add(1);
        unsafe {
            Sleep(16);
        }
    }

    overlay.destroy();
    shutdown_vicehook(hmod);
    if hooks_installed {
        uninstall_hooks();
    }
    shutdown_input();

    {
        let mut msg = StackBuf::<160>::new();
        msg.push_str("Shutdown summary: presents=");
        msg.push_u64(PRESENT_COUNT.load(Ordering::Relaxed));
        msg.push_str(" vp_splits=");
        msg.push_u64(VIEWPORT_INTERCEPT_COUNT.load(Ordering::Relaxed));
        msg.push_str(" proc_ram=");
        msg.push_u64(PROC_WS_MB.load(Ordering::Relaxed) as u64);
        msg.push_str("MB");
        if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
            log_line(s);
        }
    }
    log_close();
    0
}

#[no_mangle]
pub extern "system" fn _DllMainCRTStartup(
    hmodule: HMODULE,
    reason: DWORD,
    _reserved: *mut c_void,
) -> BOOL {
    match reason {
        DLL_PROCESS_ATTACH => {
            unsafe {
                DisableThreadLibraryCalls(hmodule);
            }
            MODULE_HANDLE.store(hmodule as usize, Ordering::Release);
            SHUTDOWN_FLAG.store(false, Ordering::Release);

            // 64 KiB stack keeps thread memory footprint minimal
            let th = unsafe {
                CreateThread(
                    core::ptr::null_mut(),
                    65536,
                    worker_thread,
                    core::ptr::null_mut(),
                    0,
                    core::ptr::null_mut(),
                )
            };
            if !th.is_null() {
                WORKER_THREAD.store(th as usize, Ordering::Release);
            }
            TRUE
        }
        DLL_PROCESS_DETACH => {
            SHUTDOWN_FLAG.store(true, Ordering::Release);
            let th = WORKER_THREAD.swap(0, Ordering::AcqRel) as HANDLE;
            if !th.is_null() {
                unsafe {
                    CloseHandle(th);
                }
            }
            TRUE
        }
        _ => TRUE,
    }
}
