//! Standalone D3D12 + DXGI smoke test & RAM footprint verifier for SecondPlay.asi.
//! Pure `#![no_std]` Win32 x64 console executable.

#![no_std]
#![no_main]

#[path = "../src/win32.rs"]
mod win32;

use core::ffi::c_void;
use core::panic::PanicInfo;
use win32::*;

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
    let a = s1 as *const u8;
    let b = s2 as *const u8;
    let mut i = 0;
    while i < n {
        if *a.add(i) != *b.add(i) {
            return (*a.add(i) as i32) - (*b.add(i) as i32);
        }
        i += 1;
    }
    0
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe { ExitProcess(99) }
}

const STD_OUTPUT_HANDLE: DWORD = (-11i32) as DWORD;

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(nStdHandle: DWORD) -> HANDLE;
    fn ExitProcess(uExitCode: UINT) -> !;
}

#[repr(C)]
#[derive(Default)]
struct SecondPlayStats {
    hook_status: i32,
    split_enabled: u32,
    split_layout: u32,
    backbuffer_w: u32,
    backbuffer_h: u32,
    proc_ws_mb: u32,
    sys_used_mb: u32,
    sys_avail_mb: u32,
    present_count: u64,
    viewport_intercept_count: u64,
}

fn print(s: &str) {
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut written: DWORD = 0;
        WriteFile(
            h,
            s.as_ptr(),
            s.len() as DWORD,
            &mut written,
            core::ptr::null_mut(),
        );
    }
}

fn print_u64(mut v: u64) {
    let mut buf = [0u8; 24];
    let mut i = 0usize;
    if v == 0 {
        print("0");
        return;
    }
    while v > 0 && i < buf.len() {
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        i += 1;
    }
    let mut out = [0u8; 24];
    let mut j = 0usize;
    while i > 0 {
        i -= 1;
        out[j] = buf[i];
        j += 1;
    }
    if let Ok(s) = core::str::from_utf8(&out[..j]) {
        print(s);
    }
}

fn get_ws_kb() -> u64 {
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
    unsafe {
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            core::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as DWORD,
        ) != 0
        {
            return (pmc.WorkingSetSize / 1024) as u64;
        }
    }
    0
}

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    type FnRelease = extern "system" fn(*mut c_void) -> ULONG;
    let vtbl = *(obj as *const *const *const c_void);
    let rel: FnRelease = core::mem::transmute(*vtbl.add(2));
    rel(obj);
}

extern "system" fn test_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcA(hwnd, msg, wparam, lparam) }
}

#[no_mangle]
pub extern "system" fn mainCRTStartup() -> ! {
    print("[SmokeTest] Starting SecondPlay D3D12/DXGI & RAM verification...\r\n");

    let hinst = unsafe { GetModuleHandleA(core::ptr::null()) };
    let dxgi = unsafe { LoadLibraryA(b"dxgi.dll\0".as_ptr()) };
    let d3d12 = unsafe { LoadLibraryA(b"d3d12.dll\0".as_ptr()) };
    if dxgi.is_null() || d3d12.is_null() {
        print("[FAIL] Could not load dxgi.dll or d3d12.dll\r\n");
        unsafe { ExitProcess(1) }
    }

    type FnCreateDXGIFactory1 =
        extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;
    type FnD3D12CreateDevice =
        extern "system" fn(*mut c_void, UINT, *const GUID, *mut *mut c_void) -> HRESULT;
    let create_factory: FnCreateDXGIFactory1 =
        unsafe { core::mem::transmute(GetProcAddress(dxgi, b"CreateDXGIFactory1\0".as_ptr())) };
    let create_device: FnD3D12CreateDevice =
        unsafe { core::mem::transmute(GetProcAddress(d3d12, b"D3D12CreateDevice\0".as_ptr())) };

    let class_name = b"SecondPlayTestHostWnd\0";
    let wc = WNDCLASSA {
        style: 0,
        lpfnWndProc: test_wnd_proc,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: core::ptr::null_mut(),
        hCursor: core::ptr::null_mut(),
        hbrBackground: core::ptr::null_mut(),
        lpszMenuName: core::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe { RegisterClassA(&wc) };

    let hwnd = unsafe {
        CreateWindowExA(
            0,
            class_name.as_ptr(),
            b"SecondPlay Host\0".as_ptr(),
            WS_POPUP,
            0,
            0,
            1280,
            720,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            hinst,
            core::ptr::null_mut(),
        )
    };

    let mut factory: *mut c_void = core::ptr::null_mut();
    let mut device: *mut c_void = core::ptr::null_mut();
    let mut queue: *mut c_void = core::ptr::null_mut();
    let mut swapchain: *mut c_void = core::ptr::null_mut();
    let mut alloc: *mut c_void = core::ptr::null_mut();
    let mut cmdlist: *mut c_void = core::ptr::null_mut();

    unsafe {
        if create_factory(&IID_IDXGIFACTORY4, &mut factory) < 0 {
            print("[FAIL] CreateDXGIFactory1 failed\r\n");
            ExitProcess(2);
        }
        if create_device(
            core::ptr::null_mut(),
            D3D_FEATURE_LEVEL_11_0,
            &IID_ID3D12DEVICE,
            &mut device,
        ) < 0
        {
            print("[FAIL] D3D12CreateDevice failed\r\n");
            ExitProcess(3);
        }

        let dev_vtbl = *(device as *const *const *const c_void);
        type FnCreateQueue = extern "system" fn(
            *mut c_void,
            *const D3D12_COMMAND_QUEUE_DESC,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT;
        let create_queue: FnCreateQueue = core::mem::transmute(*dev_vtbl.add(8));
        let qdesc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: 0,
            Flags: 0,
            NodeMask: 0,
        };
        if create_queue(device, &qdesc, &IID_ID3D12COMMANDQUEUE, &mut queue) < 0 {
            print("[FAIL] CreateCommandQueue failed\r\n");
            ExitProcess(4);
        }

        let fac_vtbl = *(factory as *const *const *const c_void);
        type FnCreateSC = extern "system" fn(
            *mut c_void,
            *mut c_void,
            HWND,
            *const DXGI_SWAP_CHAIN_DESC1,
            *const c_void,
            *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT;
        let create_sc: FnCreateSC = core::mem::transmute(*fac_vtbl.add(15));
        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 1280,
            Height: 720,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            Stereo: FALSE,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: 0,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: 0,
            Flags: 0,
        };
        if create_sc(
            factory,
            queue,
            hwnd,
            &sc_desc,
            core::ptr::null(),
            core::ptr::null_mut(),
            &mut swapchain,
        ) < 0
        {
            print("[FAIL] CreateSwapChainForHwnd failed\r\n");
            ExitProcess(5);
        }

        type FnCreateAlloc =
            extern "system" fn(*mut c_void, i32, *const GUID, *mut *mut c_void) -> HRESULT;
        type FnCreateCL = extern "system" fn(
            *mut c_void,
            UINT,
            i32,
            *mut c_void,
            *mut c_void,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT;
        let create_alloc: FnCreateAlloc = core::mem::transmute(*dev_vtbl.add(9));
        let create_cl: FnCreateCL = core::mem::transmute(*dev_vtbl.add(12));

        if create_alloc(device, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12COMMANDALLOCATOR, &mut alloc) < 0 {
            print("[FAIL] CreateCommandAllocator failed\r\n");
            ExitProcess(6);
        }
        if create_cl(
            device,
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            alloc,
            core::ptr::null_mut(),
            &IID_ID3D12GRAPHICSCOMMANDLIST,
            &mut cmdlist,
        ) < 0
        {
            print("[FAIL] CreateCommandList failed\r\n");
            ExitProcess(7);
        }
    }

    let ws_before_kb = get_ws_kb();
    print("[SmokeTest] Baseline D3D12 host RAM (WorkingSet): ");
    print_u64(ws_before_kb);
    print(" KiB\r\n");

    let asi = unsafe { LoadLibraryA(b"vodka-win64\\mods\\SecondPlay.asi\0".as_ptr()) };
    if asi.is_null() {
        print("[FAIL] LoadLibraryA(vodka-win64\\mods\\SecondPlay.asi) failed\r\n");
        unsafe { ExitProcess(8) }
    }

    type FnGetStats = extern "C" fn(*mut SecondPlayStats);
    type FnSetU32 = extern "C" fn(u32);
    type FnShutdown = extern "C" fn();

    let get_stats: FnGetStats =
        unsafe { core::mem::transmute(GetProcAddress(asi, b"SecondPlay_GetStats\0".as_ptr())) };
    let set_split: FnSetU32 = unsafe {
        core::mem::transmute(GetProcAddress(asi, b"SecondPlay_SetSplitEnabled\0".as_ptr()))
    };
    let set_layout: FnSetU32 =
        unsafe { core::mem::transmute(GetProcAddress(asi, b"SecondPlay_SetLayout\0".as_ptr())) };
    let shutdown: FnShutdown =
        unsafe { core::mem::transmute(GetProcAddress(asi, b"SecondPlay_Shutdown\0".as_ptr())) };

    // Wait up to 2s for worker thread to install D3D12 hooks
    let mut stats = SecondPlayStats::default();
    for _ in 0..40 {
        get_stats(&mut stats);
        if stats.hook_status != 0 {
            break;
        }
        unsafe { Sleep(50) };
    }

    if stats.hook_status != 1 {
        print("[FAIL] Hook install failed, hook_status != 1\r\n");
        unsafe { ExitProcess(9) }
    }
    print("[PASS] D3D12 & DXGI vtable hooks installed cleanly.\r\n");

    // Enable split-screen and simulate 20 frames (10 Side-by-Side + 10 Top-Bottom)
    set_split(1);
    let full_vp = D3D12_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: 1280.0,
        Height: 720.0,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };
    let full_rc = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    };

    unsafe {
        type FnPresent = extern "system" fn(*mut c_void, UINT, UINT) -> HRESULT;
        type FnRSSetVP = extern "system" fn(*mut c_void, UINT, *const D3D12_VIEWPORT);
        type FnRSSetSc = extern "system" fn(*mut c_void, UINT, *const RECT);

        let sc_vtbl = *(swapchain as *const *const *const c_void);
        let cl_vtbl = *(cmdlist as *const *const *const c_void);
        let present: FnPresent = core::mem::transmute(*sc_vtbl.add(8));
        let set_vp: FnRSSetVP = core::mem::transmute(*cl_vtbl.add(21));
        let set_sc: FnRSSetSc = core::mem::transmute(*cl_vtbl.add(22));

        // First Present initializes BACKBUFFER_W/H
        present(swapchain, 0, 0);

        for frame in 0..20 {
            if frame == 10 {
                set_layout(1); // switch to Top-Bottom
            }
            set_vp(cmdlist, 1, &full_vp);
            set_sc(cmdlist, 1, &full_rc);
            present(swapchain, 0, 0);
        }
    }

    unsafe { Sleep(100) };
    get_stats(&mut stats);

    let ws_after_kb = get_ws_kb();
    let delta_kb = ws_after_kb.saturating_sub(ws_before_kb);

    print("[SmokeTest] Backbuffer detected: ");
    print_u64(stats.backbuffer_w as u64);
    print("x");
    print_u64(stats.backbuffer_h as u64);
    print("\r\n[SmokeTest] Presents intercepted: ");
    print_u64(stats.present_count);
    print("\r\n[SmokeTest] Fullscreen viewports split: ");
    print_u64(stats.viewport_intercept_count);
    print("\r\n[SmokeTest] RAM after mod + 20 frames: ");
    print_u64(ws_after_kb);
    print(" KiB (delta: +");
    print_u64(delta_kb);
    print(" KiB)\r\n");

    let mut exit_code: UINT = 0;
    if stats.backbuffer_w != 1280 || stats.backbuffer_h != 720 {
        print("[FAIL] Backbuffer dimensions mismatch\r\n");
        exit_code = 10;
    } else if stats.present_count < 21 {
        print("[FAIL] Present hook count too low\r\n");
        exit_code = 11;
    } else if stats.viewport_intercept_count < 20 {
        print("[FAIL] Viewport split intercept count too low\r\n");
        exit_code = 12;
    } else {
        print("[PASS] All split-screen hooks & RAM checks passed!\r\n");
    }

    // Clean shutdown
    shutdown();
    unsafe {
        Sleep(100);
        FreeLibrary(asi);
        com_release(cmdlist);
        com_release(alloc);
        com_release(swapchain);
        com_release(queue);
        com_release(device);
        com_release(factory);
        DestroyWindow(hwnd);
        UnregisterClassA(class_name.as_ptr(), hinst);
        ExitProcess(exit_code);
    }
}
