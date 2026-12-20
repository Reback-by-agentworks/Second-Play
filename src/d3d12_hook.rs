//! Zero-PSO D3D12 Split-Screen Composite hook.
//! Captures the game's real DIRECT command queue + SwapChain3 backbuffers,
//! copies alternating frames into two small offscreen textures (left=P1, right=P2),
//! and blits both halves side-by-side (or top-bottom) via hardware CopyTextureRegion
//! right before Present(). Zero shaders, zero PSOs, zero 4-strip bugs.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use crate::state::*;
use crate::win32::*;

type FnCreateDXGIFactory1 =
    extern "system" fn(riid: *const GUID, pp_factory: *mut *mut c_void) -> HRESULT;
type FnD3D12CreateDevice = extern "system" fn(
    p_adapter: *mut c_void,
    minimum_feature_level: UINT,
    riid: *const GUID,
    pp_device: *mut *mut c_void,
) -> HRESULT;

type FnQueryInterface =
    extern "system" fn(this: *mut c_void, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT;
type FnRelease = extern "system" fn(this: *mut c_void) -> ULONG;

type FnPresent =
    extern "system" fn(this: *mut c_void, sync_interval: UINT, flags: UINT) -> HRESULT;
type FnPresent1 = extern "system" fn(
    this: *mut c_void,
    sync_interval: UINT,
    present_flags: UINT,
    p_present_params: *const c_void,
) -> HRESULT;
type FnGetBuffer = extern "system" fn(
    this: *mut c_void,
    buffer: UINT,
    riid: *const GUID,
    pp_surface: *mut *mut c_void,
) -> HRESULT;
type FnGetDesc =
    extern "system" fn(this: *mut c_void, p_desc: *mut DXGI_SWAP_CHAIN_DESC) -> HRESULT;
type FnGetCurrentBackBufferIndex = extern "system" fn(this: *mut c_void) -> UINT;

type FnExecuteCommandLists = extern "system" fn(
    this: *mut c_void,
    num_lists: UINT,
    pp_lists: *const *mut c_void,
);
type FnQueueSignal =
    extern "system" fn(this: *mut c_void, p_fence: *mut c_void, value: u64) -> HRESULT;
type FnQueueGetDesc =
    extern "system" fn(this: *mut c_void, out_desc: *mut D3D12_COMMAND_QUEUE_DESC);
type FnGetDevice =
    extern "system" fn(this: *mut c_void, riid: *const GUID, pp_device: *mut *mut c_void) -> HRESULT;

type FnCreateAlloc = extern "system" fn(
    *mut c_void,
    i32,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;
type FnCreateCmdList = extern "system" fn(
    *mut c_void,
    UINT,
    i32,
    *mut c_void,
    *mut c_void,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;
type FnCreateCommittedResource = extern "system" fn(
    *mut c_void,
    *const D3D12_HEAP_PROPERTIES,
    i32,
    *const D3D12_RESOURCE_DESC,
    UINT,
    *const c_void,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;
type FnCreateFence =
    extern "system" fn(*mut c_void, u64, i32, *const GUID, *mut *mut c_void) -> HRESULT;

type FnListClose = extern "system" fn(*mut c_void) -> HRESULT;
type FnListReset = extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT;
type FnCopyTextureRegion = extern "system" fn(
    *mut c_void,
    *const D3D12_TEXTURE_COPY_LOCATION,
    UINT,
    UINT,
    UINT,
    *const D3D12_TEXTURE_COPY_LOCATION,
    *const D3D12_BOX,
);
type FnResourceBarrier =
    extern "system" fn(*mut c_void, UINT, *const D3D12_RESOURCE_BARRIER);

type FnFenceGetCompletedValue = extern "system" fn(*mut c_void) -> u64;
type FnFenceSetEventOnCompletion =
    extern "system" fn(*mut c_void, u64, HANDLE) -> HRESULT;

// Saved vtable slots & original functions
static SWAPCHAIN_VTABLE_PRESENT_SLOT: AtomicUsize = AtomicUsize::new(0);
static SWAPCHAIN_VTABLE_PRESENT1_SLOT: AtomicUsize = AtomicUsize::new(0);
static QUEUE_VTABLE_EXEC_SLOT: AtomicUsize = AtomicUsize::new(0);

static ORIG_PRESENT: AtomicUsize = AtomicUsize::new(0);
static ORIG_PRESENT1: AtomicUsize = AtomicUsize::new(0);
static ORIG_EXEC_LISTS: AtomicUsize = AtomicUsize::new(0);

// Captured real DIRECT command queue from the game
static CAPTURED_QUEUE: AtomicUsize = AtomicUsize::new(0);

// Lazily allocated zero-PSO composite state (0 bytes allocated until F11 is enabled)
static COMP_LOCK: AtomicBool = AtomicBool::new(false);
static COMP_DEVICE: AtomicUsize = AtomicUsize::new(0);
static COMP_ALLOC: AtomicUsize = AtomicUsize::new(0);
static COMP_LIST: AtomicUsize = AtomicUsize::new(0);
static COMP_FENCE: AtomicUsize = AtomicUsize::new(0);
static COMP_EVENT: AtomicUsize = AtomicUsize::new(0);
static COMP_FENCE_VAL: AtomicU64 = AtomicU64::new(0);
static COMP_SLOT0_COUNT: AtomicU64 = AtomicU64::new(0);
static COMP_SLOT1_COUNT: AtomicU64 = AtomicU64::new(0);
static TEX_LEFT: AtomicUsize = AtomicUsize::new(0);
static TEX_RIGHT: AtomicUsize = AtomicUsize::new(0);
static COMP_W: AtomicUsize = AtomicUsize::new(0);
static COMP_H: AtomicUsize = AtomicUsize::new(0);
static COMP_FMT: AtomicUsize = AtomicUsize::new(0);
static COMP_LAYOUT: AtomicUsize = AtomicUsize::new(99);
static COMP_HAS_LEFT: AtomicBool = AtomicBool::new(false);
static COMP_HAS_RIGHT: AtomicBool = AtomicBool::new(false);
static COMP_LOGGED_READY: AtomicBool = AtomicBool::new(false);

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let vtbl = *(obj as *const *const *const c_void);
    let release: FnRelease = core::mem::transmute(*vtbl.add(2));
    release(obj);
}

unsafe fn patch_vtable_slot(vtbl: *mut usize, index: usize, hook_fn: usize) -> Option<(usize, usize)> {
    let slot_ptr = vtbl.add(index);
    let orig = *slot_ptr;
    if orig == hook_fn {
        return Some((slot_ptr as usize, orig));
    }
    let mut old_prot: DWORD = 0;
    if VirtualProtect(
        slot_ptr as *mut c_void,
        core::mem::size_of::<usize>(),
        PAGE_EXECUTE_READWRITE,
        &mut old_prot,
    ) == 0
    {
        return None;
    }
    *slot_ptr = hook_fn;
    let mut tmp: DWORD = 0;
    VirtualProtect(
        slot_ptr as *mut c_void,
        core::mem::size_of::<usize>(),
        old_prot,
        &mut tmp,
    );
    Some((slot_ptr as usize, orig))
}

unsafe fn restore_vtable_slot(slot_addr: usize, orig_fn: usize) {
    if slot_addr == 0 || orig_fn == 0 {
        return;
    }
    let slot_ptr = slot_addr as *mut usize;
    let mut old_prot: DWORD = 0;
    if VirtualProtect(
        slot_ptr as *mut c_void,
        core::mem::size_of::<usize>(),
        PAGE_EXECUTE_READWRITE,
        &mut old_prot,
    ) != 0
    {
        *slot_ptr = orig_fn;
        let mut tmp: DWORD = 0;
        VirtualProtect(
            slot_ptr as *mut c_void,
            core::mem::size_of::<usize>(),
            old_prot,
            &mut tmp,
        );
    }
}

unsafe fn wait_comp_fence() {
    let fence = COMP_FENCE.load(Ordering::Acquire) as *mut c_void;
    let ev = COMP_EVENT.load(Ordering::Acquire) as HANDLE;
    let target = COMP_FENCE_VAL.load(Ordering::Acquire);
    if fence.is_null() || ev.is_null() || target == 0 {
        return;
    }
    let vtbl = *(fence as *const *const *const c_void);
    let get_val: FnFenceGetCompletedValue = core::mem::transmute(*vtbl.add(8));
    if get_val(fence) < target {
        let set_ev: FnFenceSetEventOnCompletion = core::mem::transmute(*vtbl.add(9));
        if set_ev(fence, target, ev) >= 0 {
            WaitForSingleObject(ev, 2000);
        }
    }
}

unsafe fn release_comp_resources() {
    wait_comp_fence();
    com_release(TEX_LEFT.swap(0, Ordering::AcqRel) as *mut c_void);
    com_release(TEX_RIGHT.swap(0, Ordering::AcqRel) as *mut c_void);
    com_release(COMP_LIST.swap(0, Ordering::AcqRel) as *mut c_void);
    com_release(COMP_ALLOC.swap(0, Ordering::AcqRel) as *mut c_void);
    com_release(COMP_FENCE.swap(0, Ordering::AcqRel) as *mut c_void);
    com_release(COMP_DEVICE.swap(0, Ordering::AcqRel) as *mut c_void);
    let ev = COMP_EVENT.swap(0, Ordering::AcqRel) as HANDLE;
    if !ev.is_null() {
        CloseHandle(ev);
    }
    COMP_FENCE_VAL.store(0, Ordering::Release);
    COMP_W.store(0, Ordering::Release);
    COMP_H.store(0, Ordering::Release);
    COMP_FMT.store(0, Ordering::Release);
    COMP_LAYOUT.store(99, Ordering::Release);
    COMP_HAS_LEFT.store(false, Ordering::Release);
    COMP_HAS_RIGHT.store(false, Ordering::Release);
    COMP_LOGGED_READY.store(false, Ordering::Release);
}

unsafe fn create_half_tex(device: *mut c_void, w: u64, h: UINT, fmt: UINT) -> *mut c_void {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CPUPageProperty: 0,
        MemoryPoolPreference: 0,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: w,
        Height: h,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: 0, // D3D12_TEXTURE_LAYOUT_UNKNOWN
        Flags: 0,
    };
    let vtbl = *(device as *const *const *const c_void);
    let create_res: FnCreateCommittedResource = core::mem::transmute(*vtbl.add(27));
    let mut res: *mut c_void = core::ptr::null_mut();
    if create_res(
        device,
        &heap,
        0,
        &desc,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
        core::ptr::null(),
        &IID_ID3D12RESOURCE,
        &mut res,
    ) >= 0
    {
        res
    } else {
        core::ptr::null_mut()
    }
}

unsafe fn ensure_comp_resources(
    queue: *mut c_void,
    w: UINT,
    h: UINT,
    fmt: UINT,
    layout: SplitLayout,
) -> bool {
    let layout_u = layout as usize;
    if TEX_LEFT.load(Ordering::Acquire) != 0
        && TEX_RIGHT.load(Ordering::Acquire) != 0
        && COMP_W.load(Ordering::Acquire) == w as usize
        && COMP_H.load(Ordering::Acquire) == h as usize
        && COMP_FMT.load(Ordering::Acquire) == fmt as usize
        && COMP_LAYOUT.load(Ordering::Acquire) == layout_u
    {
        return true;
    }

    release_comp_resources();

    let q_vtbl = *(queue as *const *const *const c_void);
    let get_dev: FnGetDevice = core::mem::transmute(*q_vtbl.add(7));
    let mut device: *mut c_void = core::ptr::null_mut();
    if get_dev(queue, &IID_ID3D12DEVICE, &mut device) < 0 || device.is_null() {
        return false;
    }

    let d_vtbl = *(device as *const *const *const c_void);
    let create_alloc: FnCreateAlloc = core::mem::transmute(*d_vtbl.add(9));
    let create_list: FnCreateCmdList = core::mem::transmute(*d_vtbl.add(12));
    let create_fence: FnCreateFence = core::mem::transmute(*d_vtbl.add(36));

    let mut alloc: *mut c_void = core::ptr::null_mut();
    let mut list: *mut c_void = core::ptr::null_mut();
    let mut fence: *mut c_void = core::ptr::null_mut();

    if create_alloc(device, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12COMMANDALLOCATOR, &mut alloc) < 0
        || alloc.is_null()
    {
        com_release(device);
        return false;
    }
    if create_list(
        device,
        0,
        D3D12_COMMAND_LIST_TYPE_DIRECT,
        alloc,
        core::ptr::null_mut(),
        &IID_ID3D12GRAPHICSCOMMANDLIST,
        &mut list,
    ) < 0
        || list.is_null()
    {
        com_release(alloc);
        com_release(device);
        return false;
    }
    // Start closed so Reset() works uniformly on every frame
    let l_vtbl = *(list as *const *const *const c_void);
    let close_fn: FnListClose = core::mem::transmute(*l_vtbl.add(9));
    close_fn(list);

    if create_fence(device, 0, 0, &IID_ID3D12FENCE, &mut fence) < 0 || fence.is_null() {
        com_release(list);
        com_release(alloc);
        com_release(device);
        return false;
    }
    let ev = CreateEventA(core::ptr::null_mut(), FALSE, FALSE, core::ptr::null());
    if ev.is_null() {
        com_release(fence);
        com_release(list);
        com_release(alloc);
        com_release(device);
        return false;
    }

    let (tw, th) = match layout {
        SplitLayout::SideBySide => ((w / 2) as u64, h),
        SplitLayout::TopBottom => (w as u64, h / 2),
    };
    let left = create_half_tex(device, tw, th, fmt);
    let right = create_half_tex(device, tw, th, fmt);
    if left.is_null() || right.is_null() {
        com_release(left);
        com_release(right);
        CloseHandle(ev);
        com_release(fence);
        com_release(list);
        com_release(alloc);
        com_release(device);
        log_line("SplitComposite: failed to allocate half-screen textures.");
        return false;
    }

    COMP_DEVICE.store(device as usize, Ordering::Release);
    COMP_ALLOC.store(alloc as usize, Ordering::Release);
    COMP_LIST.store(list as usize, Ordering::Release);
    COMP_FENCE.store(fence as usize, Ordering::Release);
    COMP_EVENT.store(ev as usize, Ordering::Release);
    TEX_LEFT.store(left as usize, Ordering::Release);
    TEX_RIGHT.store(right as usize, Ordering::Release);
    COMP_W.store(w as usize, Ordering::Release);
    COMP_H.store(h as usize, Ordering::Release);
    COMP_FMT.store(fmt as usize, Ordering::Release);
    COMP_LAYOUT.store(layout_u, Ordering::Release);

    if !COMP_LOGGED_READY.swap(true, Ordering::Relaxed) {
        let mut msg = StackBuf::<160>::new();
        msg.push_str("SplitComposite READY: 2x ");
        msg.push_u64(tw);
        msg.push_str("x");
        msg.push_u64(th as u64);
        msg.push_str(" fmt=");
        msg.push_u64(fmt as u64);
        msg.push_str(" (zero-PSO CopyTextureRegion)");
        if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
            log_line(s);
        }
    }
    true
}

#[inline]
fn make_barrier(res: *mut c_void, before: UINT, after: UINT) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: 0,
        Transition: D3D12_RESOURCE_TRANSITION_BARRIER {
            pResource: res,
            Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            StateBefore: before,
            StateAfter: after,
        },
    }
}

#[inline]
fn make_loc(res: *mut c_void) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: res,
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        SubresourceIndex: 0,
        _pad: [0u8; 28],
    }
}

/// Computes the active half-screen slot (0 = P1 Left/Top, 1 = P2 Right/Bottom).
/// Reads CURRENT_CAM_SLOT published directly by our ViceHook script fiber (single clock!).
#[inline]
fn active_half_slot() -> u32 {
    let base = CURRENT_CAM_SLOT.load(Ordering::Acquire) & 1;
    if SWAP_PLAYERS.load(Ordering::Relaxed) {
        base ^ 1
    } else {
        base
    }
}

unsafe fn try_composite_split(swapchain: *mut c_void) {
    if !SPLIT_ENABLED.load(Ordering::Relaxed) || !VIEWPORT_SPLIT_ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let queue = CAPTURED_QUEUE.load(Ordering::Acquire) as *mut c_void;
    if queue.is_null() {
        return;
    }
    if COMP_LOCK
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    let sc_vtbl = *(swapchain as *const *const *const c_void);
    let get_desc: FnGetDesc = core::mem::transmute(*sc_vtbl.add(12));
    let mut desc: DXGI_SWAP_CHAIN_DESC = core::mem::zeroed();
    if get_desc(swapchain, &mut desc) < 0 || desc.BufferDesc.Width < 640 || desc.BufferDesc.Height < 360 {
        COMP_LOCK.store(false, Ordering::Release);
        return;
    }

    let w = desc.BufferDesc.Width;
    let h = desc.BufferDesc.Height;
    let fmt = desc.BufferDesc.Format;
    let layout = SplitLayout::from_u32(SPLIT_LAYOUT.load(Ordering::Relaxed));

    // Query IDXGISwapChain3 for current backbuffer index
    let qi: FnQueryInterface = core::mem::transmute(*sc_vtbl.add(0));
    let mut sc3: *mut c_void = core::ptr::null_mut();
    if qi(swapchain, &IID_IDXGISWAPCHAIN3, &mut sc3) < 0 || sc3.is_null() {
        COMP_LOCK.store(false, Ordering::Release);
        return;
    }
    let sc3_vtbl = *(sc3 as *const *const *const c_void);
    let get_idx: FnGetCurrentBackBufferIndex = core::mem::transmute(*sc3_vtbl.add(36));
    let bb_idx = get_idx(sc3);
    com_release(sc3);

    let get_buf: FnGetBuffer = core::mem::transmute(*sc_vtbl.add(9));
    let mut backbuf: *mut c_void = core::ptr::null_mut();
    if get_buf(swapchain, bb_idx, &IID_ID3D12RESOURCE, &mut backbuf) < 0 || backbuf.is_null() {
        COMP_LOCK.store(false, Ordering::Release);
        return;
    }

    if !ensure_comp_resources(queue, w, h, fmt, layout) {
        com_release(backbuf);
        COMP_LOCK.store(false, Ordering::Release);
        return;
    }

    wait_comp_fence();

    let alloc = COMP_ALLOC.load(Ordering::Acquire) as *mut c_void;
    let list = COMP_LIST.load(Ordering::Acquire) as *mut c_void;
    let left_tex = TEX_LEFT.load(Ordering::Acquire) as *mut c_void;
    let right_tex = TEX_RIGHT.load(Ordering::Acquire) as *mut c_void;
    let fence = COMP_FENCE.load(Ordering::Acquire) as *mut c_void;

    // Reset allocator (ID3D12CommandAllocator::Reset slot 8)
    type FnAllocReset = extern "system" fn(*mut c_void) -> HRESULT;
    let a_vtbl = *(alloc as *const *const *const c_void);
    let alloc_reset: FnAllocReset = core::mem::transmute(*a_vtbl.add(8));
    if alloc_reset(alloc) < 0 {
        com_release(backbuf);
        COMP_LOCK.store(false, Ordering::Release);
        return;
    }

    let l_vtbl = *(list as *const *const *const c_void);
    let list_reset: FnListReset = core::mem::transmute(*l_vtbl.add(10));
    let list_close: FnListClose = core::mem::transmute(*l_vtbl.add(9));
    let copy_region: FnCopyTextureRegion = core::mem::transmute(*l_vtbl.add(16));
    let barrier: FnResourceBarrier = core::mem::transmute(*l_vtbl.add(26));

    if list_reset(list, alloc, core::ptr::null_mut()) < 0 {
        com_release(backbuf);
        COMP_LOCK.store(false, Ordering::Release);
        return;
    }

    let slot = active_half_slot();
    let dst_tex = if slot == 0 { left_tex } else { right_tex };
    let cam_seq = CAM_SEQ.load(Ordering::Acquire);
    let prev_seq = LAST_COPIED_SEQ.load(Ordering::Relaxed);
    let should_capture = cam_seq != prev_seq;

    let src_box = match layout {
        SplitLayout::SideBySide => D3D12_BOX {
            left: w / 4,
            top: 0,
            front: 0,
            right: w / 4 + w / 2,
            bottom: h,
            back: 1,
        },
        SplitLayout::TopBottom => D3D12_BOX {
            left: 0,
            top: h / 4,
            front: 0,
            right: w,
            bottom: h / 4 + h / 2,
            back: 1,
        },
    };
    if should_capture {
        let b_in = [
            make_barrier(backbuf, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE),
            make_barrier(dst_tex, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
        ];
        barrier(list, 2, b_in.as_ptr());
        copy_region(list, &make_loc(dst_tex), 0, 0, 0, &make_loc(backbuf), &src_box);

        if slot == 0 {
            COMP_HAS_LEFT.store(true, Ordering::Release);
        } else {
            COMP_HAS_RIGHT.store(true, Ordering::Release);
        }
        LAST_COPIED_SEQ.store(cam_seq, Ordering::Release);

        // 2. Blit BOTH cached halves back onto the swapchain backbuffer
        let b_mid = [
            make_barrier(dst_tex, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE),
            make_barrier(backbuf, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
        ];
        barrier(list, 2, b_mid.as_ptr());
    } else {
        // No new camera tick since last copy: skip capture and re-blit clean halves!
        let b_mid = make_barrier(backbuf, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);
        barrier(list, 1, &b_mid);
    }

    let full_half_box = match layout {
        SplitLayout::SideBySide => D3D12_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: w / 2,
            bottom: h,
            back: 1,
        },
        SplitLayout::TopBottom => D3D12_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: w,
            bottom: h / 2,
            back: 1,
        },
    };
    let (rx, ry) = match layout {
        SplitLayout::SideBySide => (w / 2, 0),
        SplitLayout::TopBottom => (0, h / 2),
    };

    if COMP_HAS_LEFT.load(Ordering::Acquire) {
        copy_region(list, &make_loc(backbuf), 0, 0, 0, &make_loc(left_tex), &full_half_box);
    }
    if COMP_HAS_RIGHT.load(Ordering::Acquire) {
        copy_region(list, &make_loc(backbuf), rx, ry, 0, &make_loc(right_tex), &full_half_box);
    }

    // 3. Return backbuffer to PRESENT
    let b_out = make_barrier(backbuf, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
    barrier(list, 1, &b_out);

    if list_close(list) >= 0 {
        let orig_exec = ORIG_EXEC_LISTS.load(Ordering::Acquire);
        if orig_exec != 0 {
            let exec: FnExecuteCommandLists = core::mem::transmute(orig_exec);
            let lists = [list];
            exec(queue, 1, lists.as_ptr());

            let next_val = COMP_FENCE_VAL.fetch_add(1, Ordering::AcqRel) + 1;
            let q_vtbl = *(queue as *const *const *const c_void);
            let signal: FnQueueSignal = core::mem::transmute(*q_vtbl.add(14));
            signal(queue, fence, next_val);
            if slot == 0 {
                COMP_SLOT0_COUNT.fetch_add(1, Ordering::Relaxed);
            } else {
                COMP_SLOT1_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            let count = SPLIT_FRAME_COUNTER.fetch_add(1, Ordering::AcqRel) + 1;
            VIEWPORT_INTERCEPT_COUNT.fetch_add(1, Ordering::Relaxed);
            if count == 1 || (count % 120) == 0 {
                let mut msg = StackBuf::<128>::new();
                msg.push_str("SplitComposite frames=");
                msg.push_u64(count);
                msg.push_str(" s0=");
                msg.push_u64(COMP_SLOT0_COUNT.load(Ordering::Relaxed));
                msg.push_str(" s1=");
                msg.push_u64(COMP_SLOT1_COUNT.load(Ordering::Relaxed));
                msg.push_str(" last=");
                msg.push_u64(slot as u64);
                if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                    log_line(s);
                }
            }
        }
    }

    com_release(backbuf);
    COMP_LOCK.store(false, Ordering::Release);
}

extern "system" fn hk_execute_command_lists(
    this: *mut c_void,
    num_lists: UINT,
    pp_lists: *const *mut c_void,
) {
    // Capture the game's first real DIRECT command queue
    if CAPTURED_QUEUE.load(Ordering::Relaxed) == 0 && !this.is_null() {
        unsafe {
            let vtbl = *(this as *const *const *const c_void);
            let get_desc: FnQueueGetDesc = core::mem::transmute(*vtbl.add(18));
            let mut desc = D3D12_COMMAND_QUEUE_DESC {
                Type: -1,
                Priority: 0,
                Flags: 0,
                NodeMask: 0,
            };
            get_desc(this, &mut desc);
            if desc.Type == D3D12_COMMAND_LIST_TYPE_DIRECT {
                if CAPTURED_QUEUE
                    .compare_exchange(0, this as usize, Ordering::AcqRel, Ordering::Relaxed)
                    .is_ok()
                {
                    let mut msg = StackBuf::<96>::new();
                    msg.push_str("SplitComposite: captured DIRECT queue=");
                    msg.push_hex(this as usize);
                    if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                        log_line(s);
                    }
                }
            }
        }
    }

    let orig = ORIG_EXEC_LISTS.load(Ordering::Acquire);
    if orig != 0 {
        let f: FnExecuteCommandLists = unsafe { core::mem::transmute(orig) };
        f(this, num_lists, pp_lists);
    }
}

fn on_present_common(swapchain: *mut c_void) {
    let count = PRESENT_COUNT.fetch_add(1, Ordering::Relaxed);
    if count == 0 || (count & 0xFF) == 0 {
        unsafe {
            let vtbl = *(swapchain as *const *const *const c_void);
            let get_desc: FnGetDesc = core::mem::transmute(*vtbl.add(12));
            let mut desc: DXGI_SWAP_CHAIN_DESC = core::mem::zeroed();
            if get_desc(swapchain, &mut desc) >= 0 {
                let prev_w = BACKBUFFER_W.swap(desc.BufferDesc.Width, Ordering::Relaxed);
                let prev_h = BACKBUFFER_H.swap(desc.BufferDesc.Height, Ordering::Relaxed);
                GAME_HWND.store(desc.OutputWindow as usize, Ordering::Release);

                if count == 0 || prev_w != desc.BufferDesc.Width || prev_h != desc.BufferDesc.Height {
                    let mut msg = StackBuf::<160>::new();
                    msg.push_str("DXGI Present active: ");
                    msg.push_u64(desc.BufferDesc.Width as u64);
                    msg.push_str("x");
                    msg.push_u64(desc.BufferDesc.Height as u64);
                    msg.push_str(" HWND=");
                    msg.push_hex(desc.OutputWindow as usize);
                    if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                        log_line(s);
                    }
                }
            }
        }
    }

    unsafe {
        try_composite_split(swapchain);
    }
}

extern "system" fn hk_present(this: *mut c_void, sync_interval: UINT, flags: UINT) -> HRESULT {
    on_present_common(this);
    let orig = ORIG_PRESENT.load(Ordering::Acquire);
    if orig != 0 {
        let f: FnPresent = unsafe { core::mem::transmute(orig) };
        f(this, sync_interval, flags)
    } else {
        0
    }
}

extern "system" fn hk_present1(
    this: *mut c_void,
    sync_interval: UINT,
    present_flags: UINT,
    p_present_params: *const c_void,
) -> HRESULT {
    on_present_common(this);
    let orig = ORIG_PRESENT1.load(Ordering::Acquire);
    if orig != 0 {
        let f: FnPresent1 = unsafe { core::mem::transmute(orig) };
        f(this, sync_interval, present_flags, p_present_params)
    } else {
        0
    }
}

extern "system" fn dummy_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcA(hwnd, msg, wparam, lparam) }
}

/// Discovers DXGI SwapChain and D3D12 CommandQueue vtables via temporary dummy objects
/// and patches Present, Present1, and ExecuteCommandLists.
pub fn install_hooks(hinstance: HINSTANCE) -> bool {
    let dxgi = unsafe { GetModuleHandleA(b"dxgi.dll\0".as_ptr()) };
    let d3d12 = unsafe { GetModuleHandleA(b"d3d12.dll\0".as_ptr()) };
    if dxgi.is_null() || d3d12.is_null() {
        return false;
    }

    let p_create_factory = unsafe { GetProcAddress(dxgi, b"CreateDXGIFactory1\0".as_ptr()) };
    let p_create_device = unsafe { GetProcAddress(d3d12, b"D3D12CreateDevice\0".as_ptr()) };
    if p_create_factory.is_null() || p_create_device.is_null() {
        log_line("D3D12Hook: Failed to resolve DXGI/D3D12 entry points.");
        HOOK_STATUS.store(-1, Ordering::Relaxed);
        return false;
    }

    let create_factory: FnCreateDXGIFactory1 = unsafe { core::mem::transmute(p_create_factory) };
    let create_device: FnD3D12CreateDevice = unsafe { core::mem::transmute(p_create_device) };

    let class_name = b"SecondPlayDummyWnd\0";
    let wc = WNDCLASSA {
        style: 0,
        lpfnWndProc: dummy_wnd_proc,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: core::ptr::null_mut(),
        hCursor: core::ptr::null_mut(),
        hbrBackground: core::ptr::null_mut(),
        lpszMenuName: core::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe {
        RegisterClassA(&wc);
    }

    let dummy_hwnd = unsafe {
        CreateWindowExA(
            0,
            class_name.as_ptr(),
            b"SPDummy\0".as_ptr(),
            WS_POPUP,
            0,
            0,
            64,
            64,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            hinstance,
            core::ptr::null_mut(),
        )
    };
    if dummy_hwnd.is_null() {
        HOOK_STATUS.store(-2, Ordering::Relaxed);
        return false;
    }

    let mut factory: *mut c_void = core::ptr::null_mut();
    let mut device: *mut c_void = core::ptr::null_mut();
    let mut queue: *mut c_void = core::ptr::null_mut();
    let mut swapchain: *mut c_void = core::ptr::null_mut();
    let mut ok = false;

    unsafe {
        if create_factory(&IID_IDXGIFACTORY4, &mut factory) >= 0 && !factory.is_null() {
            if create_device(
                core::ptr::null_mut(),
                D3D_FEATURE_LEVEL_11_0,
                &IID_ID3D12DEVICE,
                &mut device,
            ) >= 0
                && !device.is_null()
            {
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

                if create_queue(device, &qdesc, &IID_ID3D12COMMANDQUEUE, &mut queue) >= 0
                    && !queue.is_null()
                {
                    let q_vtbl = *(queue as *const *mut usize);
                    if let Some((slot, orig)) = patch_vtable_slot(
                        q_vtbl,
                        10,
                        hk_execute_command_lists as *const () as usize,
                    ) {
                        QUEUE_VTABLE_EXEC_SLOT.store(slot, Ordering::Release);
                        ORIG_EXEC_LISTS.store(orig, Ordering::Release);
                    }

                    let fac_vtbl = *(factory as *const *const *const c_void);
                    type FnCreateSCForHwnd = extern "system" fn(
                        *mut c_void,
                        *mut c_void,
                        HWND,
                        *const DXGI_SWAP_CHAIN_DESC1,
                        *const c_void,
                        *mut c_void,
                        *mut *mut c_void,
                    ) -> HRESULT;
                    let create_sc: FnCreateSCForHwnd = core::mem::transmute(*fac_vtbl.add(15));
                    let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                        Width: 64,
                        Height: 64,
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        Stereo: FALSE,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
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
                        dummy_hwnd,
                        &sc_desc,
                        core::ptr::null(),
                        core::ptr::null_mut(),
                        &mut swapchain,
                    ) >= 0
                        && !swapchain.is_null()
                    {
                        let sc_vtbl = *(swapchain as *const *mut usize);
                        if let Some((slot, orig)) =
                            patch_vtable_slot(sc_vtbl, 8, hk_present as *const () as usize)
                        {
                            SWAPCHAIN_VTABLE_PRESENT_SLOT.store(slot, Ordering::Release);
                            ORIG_PRESENT.store(orig, Ordering::Release);
                            ok = true;
                        }
                        if let Some((slot, orig)) =
                            patch_vtable_slot(sc_vtbl, 22, hk_present1 as *const () as usize)
                        {
                            SWAPCHAIN_VTABLE_PRESENT1_SLOT.store(slot, Ordering::Release);
                            ORIG_PRESENT1.store(orig, Ordering::Release);
                        }
                    }
                }
            }
        }

        com_release(swapchain);
        com_release(queue);
        com_release(device);
        com_release(factory);
        DestroyWindow(dummy_hwnd);
        UnregisterClassA(class_name.as_ptr(), hinstance);
    }

    if ok {
        HOOK_STATUS.store(1, Ordering::Relaxed);
        log_line("D3D12Hook: Installed Present, Present1, ExecuteCommandLists (Zero-PSO Split-Composite).");
    } else {
        HOOK_STATUS.store(-3, Ordering::Relaxed);
        log_line("D3D12Hook: Failed to install DXGI/D3D12 hooks.");
    }
    ok
}

/// Restores all patched vtable entries and releases composite textures cleanly.
pub fn uninstall_hooks() {
    unsafe {
        release_comp_resources();
        restore_vtable_slot(
            SWAPCHAIN_VTABLE_PRESENT_SLOT.swap(0, Ordering::AcqRel),
            ORIG_PRESENT.swap(0, Ordering::AcqRel),
        );
        restore_vtable_slot(
            SWAPCHAIN_VTABLE_PRESENT1_SLOT.swap(0, Ordering::AcqRel),
            ORIG_PRESENT1.swap(0, Ordering::AcqRel),
        );
        restore_vtable_slot(
            QUEUE_VTABLE_EXEC_SLOT.swap(0, Ordering::AcqRel),
            ORIG_EXEC_LISTS.swap(0, Ordering::AcqRel),
        );
    }
    log_line("D3D12Hook: Uninstalled hooks cleanly.");
}
