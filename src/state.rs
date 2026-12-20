//! Global lock-free state, zero-allocation logger, INI config parser, and RAM monitor.

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use crate::win32::*;

/// Split-screen layout mode.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SplitLayout {
    /// Left = P1 (Jason), Right = P2 (Lucia)
    SideBySide = 0,
    /// Top = P1 (Jason), Bottom = P2 (Lucia)
    TopBottom = 1,
}

impl SplitLayout {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => SplitLayout::TopBottom,
            _ => SplitLayout::SideBySide,
        }
    }
}

/// Global shared runtime state — all atomics, zero mutexes on hot render path.
pub static SPLIT_ENABLED: AtomicBool = AtomicBool::new(false);
pub static SPLIT_LAYOUT: AtomicU32 = AtomicU32::new(SplitLayout::SideBySide as u32);
pub static VIEWPORT_SPLIT_ACTIVE: AtomicBool = AtomicBool::new(true);
pub static OVERLAY_VISIBLE: AtomicBool = AtomicBool::new(true);
pub static SWAP_PLAYERS: AtomicBool = AtomicBool::new(false);
pub static SHUTDOWN_FLAG: AtomicBool = AtomicBool::new(false);

pub static P1_PAD_INDEX: AtomicU32 = AtomicU32::new(0);
pub static P2_PAD_INDEX: AtomicU32 = AtomicU32::new(1);
pub static P1_PAD_CONNECTED: AtomicBool = AtomicBool::new(false);
pub static P2_PAD_CONNECTED: AtomicBool = AtomicBool::new(false);
pub static P1_BUTTONS: AtomicU32 = AtomicU32::new(0);
pub static P2_BUTTONS: AtomicU32 = AtomicU32::new(0);
pub static P1_LX: AtomicI32 = AtomicI32::new(0);
pub static P1_LY: AtomicI32 = AtomicI32::new(0);
pub static P1_RX: AtomicI32 = AtomicI32::new(0);
pub static P1_RY: AtomicI32 = AtomicI32::new(0);
pub static P2_LX: AtomicI32 = AtomicI32::new(0);
pub static P2_LY: AtomicI32 = AtomicI32::new(0);
pub static P2_RX: AtomicI32 = AtomicI32::new(0);
pub static P2_RY: AtomicI32 = AtomicI32::new(0);
pub static P2_LT: AtomicU32 = AtomicU32::new(0);
pub static P2_RT: AtomicU32 = AtomicU32::new(0);

// Swapchain & HWND telemetry captured from live DXGI Present hook
pub static GAME_HWND: AtomicUsize = AtomicUsize::new(0);
pub static BACKBUFFER_W: AtomicU32 = AtomicU32::new(0);
pub static BACKBUFFER_H: AtomicU32 = AtomicU32::new(0);
pub static PRESENT_COUNT: AtomicU64 = AtomicU64::new(0);
pub static VIEWPORT_INTERCEPT_COUNT: AtomicU64 = AtomicU64::new(0);
pub static SPLIT_FRAME_COUNTER: AtomicU64 = AtomicU64::new(0);
pub static CURRENT_CAM_SLOT: AtomicU32 = AtomicU32::new(0);
pub static CAM_SEQ: AtomicU64 = AtomicU64::new(0);
pub static LAST_COPIED_SEQ: AtomicU64 = AtomicU64::new(0);
pub static VP_DIAG_REMAINING: AtomicU32 = AtomicU32::new(0);
pub static HOOK_STATUS: AtomicI32 = AtomicI32::new(0); // 0=pending, 1=ok, <0=err

// RAM monitoring (in MiB)
pub static RAM_WARN_MB: AtomicU32 = AtomicU32::new(13500);
pub static PROC_WS_MB: AtomicU32 = AtomicU32::new(0);
pub static SYS_USED_MB: AtomicU32 = AtomicU32::new(0);
pub static SYS_TOTAL_MB: AtomicU32 = AtomicU32::new(16384);
pub static SYS_AVAIL_MB: AtomicU32 = AtomicU32::new(0);

// Log file handle (opened once on init, closed on detach)
static LOG_HANDLE: AtomicUsize = AtomicUsize::new(0);
static LOG_LOCK: AtomicBool = AtomicBool::new(false);

pub struct StackBuf<const N: usize> {
    pub buf: [u8; N],
    pub len: usize,
}

impl<const N: usize> StackBuf<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    pub fn push_bytes(&mut self, s: &[u8]) {
        for &b in s {
            if self.len + 1 < N {
                self.buf[self.len] = b;
                self.len += 1;
            }
        }
        self.buf[self.len] = 0;
    }

    pub fn push_str(&mut self, s: &str) {
        self.push_bytes(s.as_bytes());
    }

    pub fn push_u64(&mut self, mut v: u64) {
        let mut tmp = [0u8; 24];
        let mut i = 0usize;
        if v == 0 {
            self.push_bytes(b"0");
            return;
        }
        while v > 0 && i < tmp.len() {
            tmp[i] = b'0' + (v % 10) as u8;
            v /= 10;
            i += 1;
        }
        while i > 0 {
            i -= 1;
            self.push_bytes(&[tmp[i]]);
        }
    }

    #[allow(dead_code)]
    pub fn push_i32(&mut self, v: i32) {
        if v < 0 {
            self.push_bytes(b"-");
            self.push_u64((-(v as i64)) as u64);
        } else {
            self.push_u64(v as u64);
        }
    }

    pub fn push_hex(&mut self, v: usize) {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        self.push_bytes(b"0x");
        let mut started = false;
        let bits = core::mem::size_of::<usize>() * 8;
        let mut shift = bits;
        while shift > 0 {
            shift -= 4;
            let nib = ((v >> shift) & 0xF) as usize;
            if nib != 0 || started || shift == 0 {
                started = true;
                self.push_bytes(&[HEX[nib]]);
            }
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    pub fn as_ptr(&self) -> *const u8 {
        self.buf.as_ptr()
    }
}

/// Build a file path relative to the DLL's parent folder (e.g. `..\scripts\.data\jason_lucia_coop.json`).
pub fn build_relative_path(module: HMODULE, rel_path: &str) -> StackBuf<512> {
    let mut path = StackBuf::<512>::new();
    let mut raw = [0u8; 400];
    let n = unsafe { GetModuleFileNameA(module, raw.as_mut_ptr(), raw.len() as DWORD) } as usize;
    if n > 0 && n < raw.len() {
        let mut last_sep = 0usize;
        for i in 0..n {
            if raw[i] == b'\\' || raw[i] == b'/' {
                last_sep = i + 1;
            }
        }
        path.push_bytes(&raw[..last_sep]);
    }
    path.push_str(rel_path);
    path
}

/// Build a file path in the same directory as our DLL (e.g. `vodka-win64\mods\SecondPlay.log`).
pub fn build_sibling_path(module: HMODULE, filename: &str) -> StackBuf<512> {
    let mut path = StackBuf::<512>::new();
    let mut raw = [0u8; 400];
    let n = unsafe { GetModuleFileNameA(module, raw.as_mut_ptr(), raw.len() as DWORD) } as usize;
    if n > 0 && n < raw.len() {
        let mut last_sep = 0usize;
        for i in 0..n {
            if raw[i] == b'\\' || raw[i] == b'/' {
                last_sep = i + 1;
            }
        }
        path.push_bytes(&raw[..last_sep]);
    }
    path.push_str(filename);
    path
}

pub fn log_init(module: HMODULE) {
    let path = build_sibling_path(module, "SecondPlay.log");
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
        LOG_HANDLE.store(h as usize, Ordering::Release);
    }
}

pub fn log_close() {
    let h = LOG_HANDLE.swap(0, Ordering::AcqRel) as HANDLE;
    if !h.is_null() && h != INVALID_HANDLE_VALUE {
        unsafe {
            FlushFileBuffers(h);
            CloseHandle(h);
        }
    }
}

pub fn log_line(msg: &str) {
    let h = LOG_HANDLE.load(Ordering::Acquire) as HANDLE;
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return;
    }
    while LOG_LOCK
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }

    let mut line = StackBuf::<512>::new();
    let tick = unsafe { GetTickCount64() };
    line.push_str("[");
    line.push_u64(tick);
    line.push_str("ms] ");
    line.push_str(msg);
    line.push_str("\r\n");

    let mut written: DWORD = 0;
    unsafe {
        WriteFile(
            h,
            line.as_ptr(),
            line.len as DWORD,
            &mut written,
            core::ptr::null_mut(),
        );
    }
    LOG_LOCK.store(false, Ordering::Release);
}

/// Load `SecondPlay.ini` beside the DLL if present. Uses a 2 KiB stack buffer (zero heap).
pub fn load_config(module: HMODULE) {
    let path = build_sibling_path(module, "SecondPlay.ini");
    let h = unsafe {
        CreateFileA(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            core::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            core::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        log_line("Config: SecondPlay.ini not found, using defaults.");
        return;
    }

    let mut buf = [0u8; 2048];
    let mut read: DWORD = 0;
    let ok = unsafe {
        ReadFile(
            h,
            buf.as_mut_ptr(),
            buf.len() as DWORD,
            &mut read,
            core::ptr::null_mut(),
        )
    };
    unsafe {
        CloseHandle(h);
    }
    if ok == 0 || read == 0 {
        return;
    }

    let data = &buf[..read as usize];
    for line in data.split(|&b| b == b'\n') {
        let line = trim_bytes(line);
        if line.is_empty() || line[0] == b'#' || line[0] == b';' || line[0] == b'[' {
            continue;
        }
        if let Some(eq) = line.iter().position(|&b| b == b'=') {
            let key = trim_bytes(&line[..eq]);
            let val = trim_bytes(&line[eq + 1..]);
            apply_kv(key, val);
        }
    }
    log_line("Config: Loaded SecondPlay.ini.");
}

fn trim_bytes(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if first == b' ' || first == b'\t' || first == b'\r' {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn parse_u32(s: &[u8]) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let mut acc: u32 = 0;
    for &b in s {
        if b < b'0' || b > b'9' {
            return None;
        }
        acc = acc.saturating_mul(10).saturating_add((b - b'0') as u32);
    }
    Some(acc)
}

fn apply_kv(key: &[u8], val: &[u8]) {
    if key == b"start_enabled" {
        if let Some(v) = parse_u32(val) {
            SPLIT_ENABLED.store(v != 0, Ordering::Relaxed);
        }
    } else if key == b"split_mode" {
        if val == b"top_bottom" {
            SPLIT_LAYOUT.store(SplitLayout::TopBottom as u32, Ordering::Relaxed);
        } else {
            SPLIT_LAYOUT.store(SplitLayout::SideBySide as u32, Ordering::Relaxed);
        }
    } else if key == b"viewport_split" {
        if let Some(v) = parse_u32(val) {
            VIEWPORT_SPLIT_ACTIVE.store(v != 0, Ordering::Relaxed);
        }
    } else if key == b"overlay" {
        if let Some(v) = parse_u32(val) {
            OVERLAY_VISIBLE.store(v != 0, Ordering::Relaxed);
        }
    } else if key == b"p1_controller" {
        if let Some(v) = parse_u32(val) {
            P1_PAD_INDEX.store(v.min(3), Ordering::Relaxed);
        }
    } else if key == b"p2_controller" {
        if let Some(v) = parse_u32(val) {
            P2_PAD_INDEX.store(v.min(3), Ordering::Relaxed);
        }
    } else if key == b"ram_warn_mb" {
        if let Some(v) = parse_u32(val) {
            RAM_WARN_MB.store(v, Ordering::Relaxed);
        }
    }
}

/// Update process & system RAM telemetry (called ~4 Hz from worker thread).
pub fn refresh_ram_stats() {
    let mut mem = MEMORYSTATUSEX {
        dwLength: core::mem::size_of::<MEMORYSTATUSEX>() as DWORD,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        let total_mb = (mem.ullTotalPhys / (1024 * 1024)) as u32;
        let avail_mb = (mem.ullAvailPhys / (1024 * 1024)) as u32;
        let used_mb = total_mb.saturating_sub(avail_mb);
        SYS_TOTAL_MB.store(total_mb, Ordering::Relaxed);
        SYS_AVAIL_MB.store(avail_mb, Ordering::Relaxed);
        SYS_USED_MB.store(used_mb, Ordering::Relaxed);
    }

    let mut pmc = PROCESS_MEMORY_COUNTERS {
        cb: core::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as DWORD,
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };
    if unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            core::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as DWORD,
        )
    } != 0
    {
        let ws_mb = (pmc.WorkingSetSize / (1024 * 1024)) as u32;
        PROC_WS_MB.store(ws_mb, Ordering::Relaxed);
    }
}
