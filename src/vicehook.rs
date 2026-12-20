//! Single-clock ViceHook.dll native bridge for SecondPlay.asi.
//! Runs a cooperative fiber directly inside GTA VI's script tick, sharing the
//! exact same in-memory atomics (Pad 1 state + CURRENT_CAM_SLOT) with Present().
//! Zero file I/O, zero Luau storage caching, zero clock drift.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::state::*;
use crate::win32::*;

// Verified GTA VI 1.0.2.1 64-bit native hashes (profiles/natives.1.0.2.1.json)
const H_PLAYER_PED_ID: u64 = 0x6471F11FF69D8A77;
const H_GET_PARTNER_PED: u64 = 0xDA47D31E9BE29968;
const H_GET_PLAYER_CHAR_HASH: u64 = 0x6BB683FC651CCE47;
const H_QUERY_PERSCHAR: u64 = 0xCFF4391AEED220A9;
const H_GET_PERSCHAR_PED: u64 = 0x9351E011CE38F58E;
const PERSCHAR_JASON: u64 = 0x072B3FF4;
const PERSCHAR_LUCIA: u64 = 0xD058819F;
const H_DOES_ENTITY_EXIST: u64 = 0xD1F0E9882BD42914;
const H_GET_ENTITY_COORDS: u64 = 0x6C660BB25792A0F9;
const H_GET_ENTITY_HEADING: u64 = 0x91D0AAF83DCF226A;
const H_SET_ENTITY_VELOCITY: u64 = 0x91692E90E3664484;
const H_CREATE_CAMERA_WITH_PARAMS: u64 = 0xD81D29F467466460;
const H_SET_CAM_ACTIVE: u64 = 0x9EC7FF3778D6A435;
const H_RENDER_SCRIPT_CAMS: u64 = 0x1B6BD1B0CCD7EE98;
const H_SET_CAM_COORD: u64 = 0x611B6219061182BE;
const H_SET_CAM_ROT: u64 = 0xF52878E69C20597E;
const H_SET_CAM_MOTION_BLUR: u64 = 0x9BE7E061BA0276EC;
const H_SET_GP_CAM_MAX_BLUR: u64 = 0xE43A0FAFD2A6321A;
const H_GET_CAM_COORD: u64 = 0xD560FCBB94ED0EE3;
const H_GET_FINAL_RENDERED_CAM_COORD: u64 = 0x13D4BE90ACAD1FDA;
const H_IS_CAM_ACTIVE: u64 = 0xE7EF47199C103381;
const H_DESTROY_CAM: u64 = 0x2802AEBAB1981F49;
const H_TASK_COMBAT_PED: u64 = 0xF8453B7B0E991B7B;
const H_CLEAR_PED_TASKS: u64 = 0xE9500D321E10C3ED;
const H_CLEAR_PED_TASKS_IMM: u64 = 0x834CDF67555CB075;
const H_SET_BLOCKING_EVENTS: u64 = 0x9268240B607556B2;
const H_SET_PED_KEEP_TASK: u64 = 0xF043FD1068E2C789;
const H_TASK_STAND_STILL: u64 = 0x126CE6A66E641EC1;
const H_TASK_GO_STRAIGHT_TO_COORD: u64 = 0xB0E190742894A84B;
const H_TASK_JUMP: u64 = 0xFB1F984EF51BF79E;
const H_SET_MOVE_RATE: u64 = 0x5AF5C62EF7A407F0;
const H_SET_MOVE_BLEND_RATIO: u64 = 0x8E96ED3AE167D537;
const H_GET_BEST_WEAPON: u64 = 0x7477751D7B7C1671;
const H_SET_CURRENT_WEAPON: u64 = 0xAB6883F352096D4D;
const H_SET_WEAPON_VISIBLE: u64 = 0x0212658FF8DA5B33;
const H_REPORT_CRIME: u64 = 0xF787567009FC7988;
const H_SET_MISSION_ENTITY: u64 = 0xF7D1A79123E63D77;
const H_GET_PERSCHAR_FROM_PED: u64 = 0xC2AFEF69CD5E1C47;
const H_RETASK_PERSCHAR: u64 = 0x8023FCE99CE32D28;

const ROT_ORDER_ZYX: u64 = 2;
const XBTN_A: u32 = 0x1000;
const XBTN_B: u32 = 0x2000;
const XBTN_X: u32 = 0x4000;
const XBTN_DPAD_UP: u32 = 0x0001;
const XBTN_DPAD_RIGHT: u32 = 0x0008;
const XBTN_L3: u32 = 0x0040;
const XBTN_LB: u32 = 0x0100;

const P2_WEAPONS: [u32; 4] = [
    0xA2719263, // WEAPON_UNARMED
    0x1B06D571, // WEAPON_PISTOL
    0x83BF0278, // WEAPON_CARBINERIFLE
    0x1D073A89, // WEAPON_PUMPSHOTGUN
];

type FnScriptRegister = extern "C" fn(HMODULE, extern "C" fn());
type FnScriptUnregister = extern "C" fn(HMODULE);
type FnScriptWait = extern "C" fn(DWORD);
type FnNativeInit = extern "C" fn(u64);
type FnNativePush64 = extern "C" fn(u64);
type FnNativeCall = extern "C" fn() -> *mut u64;

static VH_MOD: AtomicUsize = AtomicUsize::new(0);
static FN_SCRIPT_REG: AtomicUsize = AtomicUsize::new(0);
static FN_SCRIPT_UNREG: AtomicUsize = AtomicUsize::new(0);
static FN_SCRIPT_WAIT: AtomicUsize = AtomicUsize::new(0);
static FN_NATIVE_INIT: AtomicUsize = AtomicUsize::new(0);
static FN_NATIVE_PUSH: AtomicUsize = AtomicUsize::new(0);
static FN_NATIVE_CALL: AtomicUsize = AtomicUsize::new(0);
static FIBER_REGISTERED: AtomicBool = AtomicBool::new(false);

// Pure no_std JOAAT32 hash
fn joaat32(s: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &b in s {
        let c = if b >= b'A' && b <= b'Z' { b + 32 } else { b };
        h = h.wrapping_add(c as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    h
}

// Compact no_std math (no libm / CRT required)
const PI: f32 = 3.14159265;
const TWO_PI: f32 = 6.28318530;
const HALF_PI: f32 = 1.57079633;

fn wrap_pi(mut x: f32) -> f32 {
    while x > PI {
        x -= TWO_PI;
    }
    while x < -PI {
        x += TWO_PI;
    }
    x
}

fn fast_sin(x: f32) -> f32 {
    let x = wrap_pi(x);
    let y = (4.0 / PI) * x - (4.0 / (PI * PI)) * x * if x < 0.0 { -x } else { x };
    0.225 * (y * if y < 0.0 { -y } else { y } - y) + y
}

fn fast_cos(x: f32) -> f32 {
    fast_sin(x + HALF_PI)
}

fn fast_sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut g = if x > 1.0 { x * 0.5 } else { 1.0 };
    let mut i = 0;
    while i < 8 {
        g = 0.5 * (g + x / g);
        i += 1;
    }
    g
}

fn fast_atan(z: f32) -> f32 {
    let abs_z = if z < 0.0 { -z } else { z };
    let r = if abs_z <= 1.0 {
        z / (1.0 + 0.28 * z * z)
    } else {
        let sign = if z < 0.0 { -1.0 } else { 1.0 };
        sign * HALF_PI - z / (z * z + 0.28)
    };
    r
}

fn fast_atan2(y: f32, x: f32) -> f32 {
    if x > 0.0 {
        fast_atan(y / x)
    } else if x < 0.0 && y >= 0.0 {
        fast_atan(y / x) + PI
    } else if x < 0.0 && y < 0.0 {
        fast_atan(y / x) - PI
    } else if x == 0.0 && y > 0.0 {
        HALF_PI
    } else if x == 0.0 && y < 0.0 {
        -HALF_PI
    } else {
        0.0
    }
}

#[inline]
unsafe fn n_init(hash: u64) {
    let f: FnNativeInit = core::mem::transmute(FN_NATIVE_INIT.load(Ordering::Relaxed));
    f(hash);
}
#[inline]
unsafe fn n_push(v: u64) {
    let f: FnNativePush64 = core::mem::transmute(FN_NATIVE_PUSH.load(Ordering::Relaxed));
    f(v);
}
#[inline]
unsafe fn n_push_f32(v: f32) {
    n_push(v.to_bits() as u64);
}
#[inline]
unsafe fn n_push_v3(x: f32, y: f32, z: f32) {
    // GTA VI ViceHook ABI: packed Vector3 occupies 2x 64-bit cells:
    //   cell 0: low32 = x, high32 = y
    //   cell 1: low32 = z, high32 = 0
    let xy = (x.to_bits() as u64) | ((y.to_bits() as u64) << 32);
    n_push(xy);
    n_push(z.to_bits() as u64);
}
#[inline]
unsafe fn n_call() -> *mut u64 {
    let f: FnNativeCall = core::mem::transmute(FN_NATIVE_CALL.load(Ordering::Relaxed));
    f()
}
#[inline]
unsafe fn wait_ms(ms: DWORD) {
    let f: FnScriptWait = core::mem::transmute(FN_SCRIPT_WAIT.load(Ordering::Relaxed));
    f(ms);
}

// GTA VI entity/ped handles are 16 bytes (2x 64-bit staging cells in ViceHook).
#[derive(Clone, Copy)]
struct Ent16 {
    lo: u64,
    hi: u64,
}

#[inline]
unsafe fn n_push_ent(e: Ent16) {
    n_push(e.lo);
    n_push(e.hi);
}
#[inline]
unsafe fn n_read_ent(r: *mut u64) -> Ent16 {
    if r.is_null() {
        Ent16 { lo: 0, hi: 0 }
    } else {
        Ent16 {
            lo: *r,
            hi: *r.add(1),
        }
    }
}

#[inline]
unsafe fn entity_exists(h: Ent16) -> bool {
    if h.lo == 0 && h.hi == 0 {
        return false;
    }
    n_init(H_DOES_ENTITY_EXIST);
    n_push_ent(h);
    let r = n_call();
    !r.is_null() && (*r & 0xFF) != 0
}

#[inline]
unsafe fn ent_same(a: Ent16, b: Ent16) -> bool {
    a.lo == b.lo && a.hi == b.hi
}

#[inline]
unsafe fn resolve_partner_ped(me_ped: Ent16) -> Ent16 {
    // 1. Try native PLAYER::_GET_PARTNER_PED (reject stale copy equal to me_ped)
    n_init(H_GET_PARTNER_PED);
    let p1 = n_read_ent(n_call());
    if !ent_same(p1, me_ped) && entity_exists(p1) {
        return p1;
    }

    // 2. Fallback via PERSCHAR (same proven path as jason_lucia_coop.luau)
    n_init(H_GET_PLAYER_CHAR_HASH);
    n_push(0);
    let r_ch = n_call();
    if r_ch.is_null() {
        return Ent16 { lo: 0, hi: 0 };
    }
    let cur_hash = (*r_ch as u32) as u64;
    let target_hash = if cur_hash == PERSCHAR_JASON {
        PERSCHAR_LUCIA
    } else if cur_hash == PERSCHAR_LUCIA {
        PERSCHAR_JASON
    } else {
        0
    };
    if target_hash == 0 {
        return Ent16 { lo: 0, hi: 0 };
    }

    n_init(H_QUERY_PERSCHAR);
    n_push(target_hash);
    let pc = n_read_ent(n_call());
    if pc.lo == 0 && pc.hi == 0 {
        return Ent16 { lo: 0, hi: 0 };
    }

    n_init(H_GET_PERSCHAR_PED);
    n_push_ent(pc);
    let p2 = n_read_ent(n_call());
    if !ent_same(p2, me_ped) && entity_exists(p2) {
        p2
    } else {
        Ent16 { lo: 0, hi: 0 }
    }
}

static LOGGED_RAW_COORDS: AtomicBool = AtomicBool::new(false);

#[inline]
unsafe fn get_entity_coords(h: Ent16) -> Option<(f32, f32, f32)> {
    if !entity_exists(h) {
        return None;
    }
    n_init(H_GET_ENTITY_COORDS);
    n_push_ent(h);
    n_push(1); // alive=true
    let r = n_call();
    if r.is_null() {
        return None;
    }
    if !LOGGED_RAW_COORDS.swap(true, Ordering::Relaxed) {
        let mut msg = StackBuf::<160>::new();
        msg.push_str("ViceHook RawCoords r0=");
        msg.push_hex(*r as usize);
        msg.push_str(" r1=");
        msg.push_hex(*r.add(1) as usize);
        msg.push_str(" r2=");
        msg.push_hex(*r.add(2) as usize);
        if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
            log_line(s);
        }
    }
    let r0 = *r;
    let r1 = *r.add(1);
    let x = f32::from_bits(r0 as u32);
    let y = f32::from_bits((r0 >> 32) as u32);
    let z = f32::from_bits(r1 as u32);
    Some((x, y, z))
}

#[inline]
unsafe fn get_entity_heading(h: Ent16) -> f32 {
    n_init(H_GET_ENTITY_HEADING);
    n_push_ent(h);
    let r = n_call();
    if r.is_null() {
        0.0
    } else {
        f32::from_bits(*r as u32)
    }
}

#[inline]
unsafe fn set_entity_velocity(h: Ent16, x: f32, y: f32, z: f32) {
    n_init(H_SET_ENTITY_VELOCITY);
    n_push_ent(h);
    n_push_v3(x, y, z);
    n_call();
}

#[inline]
unsafe fn task_go_straight_to_coord(h: Ent16, gx: f32, gy: f32, gz: f32, speed: f32, heading: f32) {
    // Binary-verified 12-cell layout for GTA VI 1.0.2.1 (RVA 0x44C5BE0 -> 0x44E7260):
    //   cell 0..1: ped (Ent16)
    //   cell 2..3: goal Vec3 (x|y<<32, z)
    //   cell 4   : lo32 = speed (f32), hi32 = timeout (-1 = 0xFFFFFFFF indefinite!)
    //              [Previously hi32 was 0 -> instant early exit at 0x44E7290!]
    //   cell 5   : lo32 = bUseFinalHeading (0), hi32 = distanceToSlide (0.25f)
    //   cell 6   : lo32 = targetHeading (f32 rad), hi32 = 0 (targetEntity.lo)
    //   cell 7..11: 0 (targetEntity.hi, pad, lookAtCoord = 0)
    let speed_timeout = (speed.to_bits() as u64) | (0xFFFF_FFFFu64 << 32);
    let flag_slide = (0.25_f32.to_bits() as u64) << 32;
    let hdg_cell = heading.to_bits() as u64;

    n_init(H_TASK_GO_STRAIGHT_TO_COORD);
    n_push_ent(h);
    n_push_v3(gx, gy, gz);
    n_push(speed_timeout);
    n_push(flag_slide);
    n_push(hdg_cell);
    n_push(0); // cell 7
    n_push(0); // cell 8
    n_push(0); // cell 9
    n_push(0); // cell 10
    n_push(0); // cell 11
    n_call();
}

#[inline]
unsafe fn clear_ped_tasks(h: Ent16) {
    // Binary-verified 4-cell layout (RVA 0x44BD630): Ent16, bool1, bool2
    n_init(H_CLEAR_PED_TASKS);
    n_push_ent(h);
    n_push(0);
    n_push(0);
    n_call();
}

#[inline]
unsafe fn clear_ped_tasks_imm(h: Ent16) {
    // Binary-verified 4-cell layout (RVA 0x44BD5C0): Ent16, bool1, bool2
    n_init(H_CLEAR_PED_TASKS_IMM);
    n_push_ent(h);
    n_push(0);
    n_push(0);
    n_call();
}

#[inline]
unsafe fn task_jump(h: Ent16) {
    // Binary-verified 3-cell layout (RVA 0x44C6EF0): Ent16, bool (unused)
    n_init(H_TASK_JUMP);
    n_push_ent(h);
    n_push(0);
    n_call();
}

#[inline]
unsafe fn set_move_speed_params(h: Ent16, rate: f32, blend_ratio: f32) {
    // Binary-verified 3-cell layout (RVA 0x4BD6370): Ent16, f32
    n_init(H_SET_MOVE_RATE);
    n_push_ent(h);
    n_push_f32(rate);
    n_call();

    n_init(H_SET_MOVE_BLEND_RATIO);
    n_push_ent(h);
    n_push_f32(blend_ratio);
    n_call();
}

#[inline]
unsafe fn set_p2_weapon(h: Ent16, wpn_hash: u32) {
    // Direct SET_CURRENT_PED_WEAPON (bypasses crashing GET_BEST_PED_WEAPON!)
    // Binary-verified 8 cells (RVA 0x4A8ECA0): Ent16, uint, bool, int, bool, bool, int
    n_init(H_SET_CURRENT_WEAPON);
    n_push_ent(h);
    n_push(wpn_hash as u64);
    n_push(1); // bForceInHand = true
    n_push(0);
    n_push(0);
    n_push(0);
    n_push(0);
    n_call();

    n_init(H_SET_WEAPON_VISIBLE);
    n_push_ent(h);
    n_push(if wpn_hash == 0xA2719263 { 0 } else { 1 });
    n_push(1);
    n_push(0);
    n_call();

    let mut msg = StackBuf::<96>::new();
    msg.push_str("ViceHook: P2 weapon=");
    msg.push_hex(wpn_hash as usize);
    if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
        log_line(s);
    }
}

#[inline]
unsafe fn report_p2_crime() {
    n_init(H_REPORT_CRIME);
    n_push(1);
    n_call();
}

#[inline]
unsafe fn lock_partner_ai_soft(h: Ent16) {
    // Smooth stand-still without hard CLEAR_PED_TASKS_IMMEDIATELY snapping!
    set_move_speed_params(h, 1.0, 0.0);
    n_init(H_SET_BLOCKING_EVENTS);
    n_push_ent(h);
    n_push(1);
    n_call();
    clear_ped_tasks(h);
    n_init(H_TASK_STAND_STILL);
    n_push_ent(h);
    n_push(0xFFFF_FFFFu64);
    n_call();
    n_init(H_SET_PED_KEEP_TASK);
    n_push_ent(h);
    n_push(1);
    n_call();
}

#[inline]
unsafe fn lock_partner_ai(h: Ent16) {
    // Prevent ambient despawn & stop "follow active player" AI from hijacking Pad 1
    n_init(H_SET_MISSION_ENTITY);
    n_push_ent(h);
    n_push(1);
    n_push(1);
    n_call();

    n_init(H_SET_BLOCKING_EVENTS);
    n_push_ent(h);
    n_push(1);
    n_call();

    clear_ped_tasks_imm(h);

    n_init(H_TASK_STAND_STILL);
    n_push_ent(h);
    n_push(0xFFFF_FFFFu64); // i32 -1 = indefinite
    n_call();

    n_init(H_SET_PED_KEEP_TASK);
    n_push_ent(h);
    n_push(1);
    n_call();
}

#[inline]
unsafe fn release_partner_ai(h: Ent16) {
    n_init(H_SET_BLOCKING_EVENTS);
    n_push_ent(h);
    n_push(0);
    n_call();
    n_init(H_SET_PED_KEEP_TASK);
    n_push_ent(h);
    n_push(0);
    n_call();
    clear_ped_tasks(h);

    // Restore story persistent character schedule cleanly when leaving split-screen
    n_init(H_GET_PERSCHAR_FROM_PED);
    n_push_ent(h);
    let pc = n_read_ent(n_call());
    if pc.lo != 0 || pc.hi != 0 {
        n_init(H_RETASK_PERSCHAR);
        n_push_ent(pc);
        n_call();
    }
}

#[inline]
unsafe fn task_combat_ped(p: Ent16, target: Ent16) {
    n_init(H_TASK_COMBAT_PED);
    n_push_ent(p);
    n_push_ent(target);
    n_push(0);
    n_push(16);
    n_push(0);
    n_push(0);
    n_call();
}

#[inline]
unsafe fn get_cam_coord(ch: i32) -> (f32, f32, f32) {
    n_init(H_GET_CAM_COORD);
    n_push(ch as u64);
    let r = n_call();
    if r.is_null() {
        return (0.0, 0.0, 0.0);
    }
    let r0 = *r;
    let r1 = *r.add(1);
    (f32::from_bits(r0 as u32), f32::from_bits((r0 >> 32) as u32), f32::from_bits(r1 as u32))
}

#[inline]
unsafe fn get_rendered_cam_coord() -> (f32, f32, f32) {
    n_init(H_GET_FINAL_RENDERED_CAM_COORD);
    let r = n_call();
    if r.is_null() {
        return (0.0, 0.0, 0.0);
    }
    let r0 = *r;
    let r1 = *r.add(1);
    (f32::from_bits(r0 as u32), f32::from_bits((r0 >> 32) as u32), f32::from_bits(r1 as u32))
}

#[inline]
unsafe fn is_cam_active(ch: i32) -> bool {
    n_init(H_IS_CAM_ACTIVE);
    n_push(ch as u64);
    let r = n_call();
    !r.is_null() && (*r & 0xFF) != 0
}

unsafe fn destroy_cam(cam: &mut i32) {
    if *cam > 0 {
        n_init(H_RENDER_SCRIPT_CAMS);
        n_push(0);
        n_push(1);
        n_push(200);
        n_push(1);
        n_push(0);
        n_push(0);
        n_call();

        n_init(H_DESTROY_CAM);
        n_push(*cam as u64);
        n_push(0);
        n_call();
        *cam = -1;
        log_line("ViceHook: split cam destroyed (NORMAL).");
    }
}

unsafe fn ensure_cam(cam: &mut i32, cx: f32, cy: f32, cz: f32, pitch: f32, yaw: f32) -> bool {
    if *cam > 0 {
        return true;
    }
    let hash = joaat32(b"DEFAULT_SCRIPTED_CAMERA") as u64;
    n_init(H_CREATE_CAMERA_WITH_PARAMS);
    n_push(hash);
    n_push_v3(cx, cy, cz);
    n_push_v3(pitch, 0.0, yaw);
    n_push_f32(55.0);
    n_push(1);
    n_push(ROT_ORDER_ZYX);
    let r = n_call();
    if r.is_null() {
        return false;
    }
    let ch = (*r as u32) as i32;
    if ch <= 0 {
        return false;
    }
    *cam = ch;

    n_init(H_SET_CAM_ACTIVE);
    n_push(ch as u64);
    n_push(1);
    n_call();

    n_init(H_SET_CAM_MOTION_BLUR);
    n_push(ch as u64);
    n_push_f32(0.0);
    n_call();

    n_init(H_RENDER_SCRIPT_CAMS);
    n_push(1);
    n_push(0);
    n_push(0);
    n_push(1);
    n_push(0);
    n_push(0);
    n_call();

    let mut msg = StackBuf::<96>::new();
    msg.push_str("ViceHook: single-clock split cam ACTIVE handle=");
    msg.push_u64(ch as u64);
    if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
        log_line(s);
    }
    true
}

extern "C" fn sp_script_main() {
    log_line("ViceHook: single-clock script fiber started.");
    let mut cam: i32 = -1;
    let mut next_slot: u32 = 0;
    let mut prev_set_slot: u32 = 0;
    let mut has_prev_slot: bool = false;
    let mut cams_initialized: bool = false;
    let mut partner_ai_locked: bool = false;
    let mut p2_was_moving: bool = false;
    let mut p2_idle_ticks: u32 = 0;
    let mut p2_wpn_idx: usize = 0;
    let mut p1_cam_yaw: f32 = 0.0;
    let mut p1_cam_pitch: f32 = -0.15;
    let mut p2_cam_yaw: f32 = 0.0;
    let mut p2_cam_pitch: f32 = -0.15;
    let mut p2_move_ticks: u32 = 0;
    let mut prev_btn: u32 = 0;
    let mut jump_cd: i32 = 0;
    let mut atk_cd: i32 = 0;
    let mut logged_ents: bool = false;
    let mut logged_both: bool = false;
    let mut cam_ticks: u64 = 0;

    loop {
        if SHUTDOWN_FLAG.load(Ordering::Acquire) {
            unsafe {
                destroy_cam(&mut cam);
            }
            break;
        }

        unsafe {
            n_init(H_PLAYER_PED_ID);
            let me_ped = n_read_ent(n_call());

            let me_ok = entity_exists(me_ped);
            let partner_ped = if me_ok {
                resolve_partner_ped(me_ped)
            } else {
                Ent16 { lo: 0, hi: 0 }
            };
            let p_ok = (partner_ped.lo != 0 || partner_ped.hi != 0) && !ent_same(partner_ped, me_ped);

            if !logged_ents && (me_ok || p_ok) {
                logged_ents = true;
                let mut msg = StackBuf::<160>::new();
                msg.push_str("ViceHook Ent16: me_ok=");
                msg.push_u64(if me_ok { 1 } else { 0 });
                msg.push_str(" p_ok=");
                msg.push_u64(if p_ok { 1 } else { 0 });
                msg.push_str(" me=");
                msg.push_hex(me_ped.lo as usize);
                msg.push_str(" p=");
                msg.push_hex(partner_ped.lo as usize);
                if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                    log_line(s);
                }
            }

            if !logged_both && me_ok && p_ok {
                logged_both = true;
                let mut msg = StackBuf::<160>::new();
                msg.push_str("ViceHook Ent16 BOTH OK: me_hi=");
                msg.push_hex(me_ped.hi as usize);
                msg.push_str(" p_hi=");
                msg.push_hex(partner_ped.hi as usize);
                if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                    log_line(s);
                }
            }

            // --- Direct in-memory Pad 1 -> Partner control (zero JSON cache!) ---
            if p_ok && P2_PAD_CONNECTED.load(Ordering::Relaxed) {
                let lx = P2_LX.load(Ordering::Relaxed) as f32 / 100.0;
                let ly = P2_LY.load(Ordering::Relaxed) as f32 / 100.0;
                let rx = P2_RX.load(Ordering::Relaxed) as f32 / 100.0;
                let ry = P2_RY.load(Ordering::Relaxed) as f32 / 100.0;
                let rt = P2_RT.load(Ordering::Relaxed);
                let btn = P2_BUTTONS.load(Ordering::Relaxed);

                if jump_cd > 0 {
                    jump_cd -= 1;
                }
                if atk_cd > 0 {
                    atk_cd -= 1;
                }

                if rx > 0.08 || rx < -0.08 {
                    p2_cam_yaw -= rx * 0.055;
                }
                if ry > 0.08 || ry < -0.08 {
                    p2_cam_pitch += ry * 0.03;
                    if p2_cam_pitch < -0.75 {
                        p2_cam_pitch = -0.75;
                    } else if p2_cam_pitch > 0.45 {
                        p2_cam_pitch = 0.45;
                    }
                }

                // LB (tap): cycle P2 weapon directly (no GET_BEST_PED_WEAPON)
                if (btn & XBTN_LB) != 0 && (prev_btn & XBTN_LB) == 0 {
                    p2_wpn_idx = (p2_wpn_idx + 1) % P2_WEAPONS.len();
                    set_p2_weapon(partner_ped, P2_WEAPONS[p2_wpn_idx]);
                }

                // B button: clear partner task softly (stop following / smooth stop)
                if (btn & XBTN_B) != 0 && (prev_btn & XBTN_B) == 0 {
                    lock_partner_ai_soft(partner_ped);
                    partner_ai_locked = true;
                }

                // X or RT: disabled temporarily (btn=0x4000 caused exit code 5 in TASK_COMBAT_PED / REPORT_CRIME)
                let _ = (me_ok, rt, &mut atk_cd);

                let mag = fast_sqrt(lx * lx + ly * ly);
                let sprint = (btn & XBTN_L3) != 0;
                if mag > 0.14 {
                    if !p2_was_moving {
                        n_init(H_SET_BLOCKING_EVENTS);
                        n_push_ent(partner_ped);
                        n_push(1);
                        n_call();
                        n_init(H_SET_PED_KEEP_TASK);
                        n_push_ent(partner_ped);
                        n_push(0);
                        n_call();
                        clear_ped_tasks(partner_ped);
                        p2_was_moving = true;
                        p2_move_ticks = 0;
                    }
                    // Apply real sprint vs walk speed & blend ratio every frame while moving
                    if sprint {
                        set_move_speed_params(partner_ped, 2.0, 3.0);
                    } else {
                        set_move_speed_params(partner_ped, 1.0, 1.5);
                    }
                    // Issue real animated walk/run waypoint ahead of P2
                    // (longer lookahead + less frequent refresh while sprinting prevents stop-start hitching!)
                    let refresh = if sprint { 10 } else { 6 };
                    if (p2_move_ticks % refresh) == 0 {
                        if let Some((px, py, pz)) = get_entity_coords(partner_ped) {
                            let inv = if mag > 1.0 { 1.0 / mag } else { 1.0 };
                            let nx = lx * inv;
                            let ny = ly * inv;
                            let sy = fast_sin(p2_cam_yaw);
                            let cy = fast_cos(p2_cam_yaw);
                            let dx = -sy * ny + cy * nx;
                            let dy = cy * ny + sy * nx;
                            let speed = if sprint { 3.5 } else { 1.5 };
                            let lookahead = if sprint { 6.0 } else { 1.8 };
                            let hdg = fast_atan2(-dx, dy);
                            task_go_straight_to_coord(
                                partner_ped,
                                px + dx * lookahead,
                                py + dy * lookahead,
                                pz,
                                speed,
                                hdg,
                            );
                            n_init(H_SET_PED_KEEP_TASK);
                            n_push_ent(partner_ped);
                            n_push(1);
                            n_call();
                            if (p2_move_ticks % 30) == 0 {
                                let mut msg = StackBuf::<128>::new();
                                msg.push_str(if sprint { "P2Run p=(" } else { "P2Move p=(" });
                                msg.push_i32(px as i32);
                                msg.push_str(",");
                                msg.push_i32(py as i32);
                                msg.push_str(") g=(");
                                msg.push_i32((px + dx * lookahead) as i32);
                                msg.push_str(",");
                                msg.push_i32((py + dy * lookahead) as i32);
                                msg.push_str(")");
                                if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                                    log_line(s);
                                }
                            }
                        }
                    }
                    p2_idle_ticks = 0;
                    p2_move_ticks = p2_move_ticks.wrapping_add(1);
                    if (btn & XBTN_A) != 0 && (prev_btn & XBTN_A) == 0 && jump_cd == 0 {
                        task_jump(partner_ped);
                        jump_cd = 28;
                    }
                } else {
                    if p2_was_moving {
                        // Smooth animated stop (no hard CLEAR_PED_TASKS_IMM freeze!)
                        lock_partner_ai_soft(partner_ped);
                        partner_ai_locked = true;
                        p2_was_moving = false;
                        p2_idle_ticks = 0;
                    } else if SPLIT_ENABLED.load(Ordering::Relaxed) {
                        // Periodically refresh soft stand-still lock while idle so story AI
                        // never wakes up and runs P2 back toward P1!
                        p2_idle_ticks = p2_idle_ticks.wrapping_add(1);
                        if (p2_idle_ticks % 90) == 0 {
                            lock_partner_ai_soft(partner_ped);
                        }
                    }
                    if (btn & XBTN_A) != 0 && (prev_btn & XBTN_A) == 0 && jump_cd == 0 {
                        task_jump(partner_ped);
                        jump_cd = 28;
                    }
                }

                prev_btn = btn;
            }

            // --- P1 right-stick camera orbit ---
            if P1_PAD_CONNECTED.load(Ordering::Relaxed) {
                let rx1 = P1_RX.load(Ordering::Relaxed) as f32 / 100.0;
                let ry1 = P1_RY.load(Ordering::Relaxed) as f32 / 100.0;
                if rx1 > 0.08 || rx1 < -0.08 {
                    p1_cam_yaw -= rx1 * 0.055;
                }
                if ry1 > 0.08 || ry1 < -0.08 {
                    p1_cam_pitch += ry1 * 0.03;
                    if p1_cam_pitch < -0.75 {
                        p1_cam_pitch = -0.75;
                    } else if p1_cam_pitch > 0.45 {
                        p1_cam_pitch = 0.45;
                    }
                }
            }

            // --- Single-clock split camera locked directly to SplitComposite ---
            if SPLIT_ENABLED.load(Ordering::Relaxed) && me_ok && p_ok {
                if !partner_ai_locked {
                    lock_partner_ai(partner_ped);
                    partner_ai_locked = true;
                    log_line("ViceHook: partner AI locked (STAND_STILL + MISSION_ENTITY).");
                }
                if !cams_initialized {
                    p1_cam_yaw = get_entity_heading(me_ped);
                    p2_cam_yaw = get_entity_heading(partner_ped);
                    cams_initialized = true;
                }

                // Keep P1 camera gently aligned behind active player while walking forward
                // so Lucia always walks straight relative to the left camera view!
                let ly1 = P1_LY.load(Ordering::Relaxed);
                let rx1 = P1_RX.load(Ordering::Relaxed);
                if ly1 > 20 && rx1 > -12 && rx1 < 12 {
                    let h = get_entity_heading(me_ped);
                    let diff = wrap_pi(h - p1_cam_yaw);
                    p1_cam_yaw += diff * 0.12;
                }

                // Exact handshake (0 extra settle ticks for maximum per-eye FPS):
                // Do NOT flip camera until Present() has copied the previous camera frame!
                let cur_seq = CAM_SEQ.load(Ordering::Acquire);
                let copied_seq = LAST_COPIED_SEQ.load(Ordering::Acquire);
                if has_prev_slot && copied_seq < cur_seq {
                    wait_ms(0);
                    continue;
                }

                if has_prev_slot {
                    CURRENT_CAM_SLOT.store(prev_set_slot, Ordering::Release);
                    CAM_SEQ.fetch_add(1, Ordering::Release);
                }

                let me_c = get_entity_coords(me_ped);
                let p_c = get_entity_coords(partner_ped);
                let slot = next_slot;
                let target_c = if slot == 0 { me_c } else { p_c };
                if let Some((tx, ty, tz)) = target_c {
                    // Decoupled absolute world camera yaw (no feedback loop when walking!)
                    let yaw = if slot == 0 { p1_cam_yaw } else { p2_cam_yaw };
                    let pitch_off = if slot == 0 { p1_cam_pitch } else { p2_cam_pitch };
                    let dist = 2.8_f32;
                    let height = 1.45_f32 - fast_sin(pitch_off) * 1.4_f32;
                    let cx = tx + fast_sin(yaw) * dist;
                    let cy = ty - fast_cos(yaw) * dist;
                    let cz = tz + height;
                    let dx = tx - cx;
                    let dy = ty - cy;
                    let dz = (tz + 1.0) - cz;
                    let horiz = fast_sqrt(dx * dx + dy * dy);
                    let pitch_rad = fast_atan2(dz, if horiz < 0.001 { 0.001 } else { horiz });
                    let yaw_rad = fast_atan2(-dx, dy);

                    if ensure_cam(&mut cam, cx, cy, cz, pitch_rad, yaw_rad) {
                        // Kill motion blur per-frame while split-screen is active
                        // (normal single-player settings.ini stays untouched!)
                        n_init(H_SET_GP_CAM_MAX_BLUR);
                        n_push_f32(0.0);
                        n_call();

                        n_init(H_SET_CAM_COORD);
                        n_push(cam as u64);
                        n_push_v3(cx, cy, cz);
                        n_push(0);
                        n_call();

                        n_init(H_SET_CAM_ROT);
                        n_push(cam as u64);
                        n_push_v3(pitch_rad, 0.0, yaw_rad);
                        n_push(ROT_ORDER_ZYX);
                        n_push(0);
                        n_call();

                        prev_set_slot = slot;
                        has_prev_slot = true;
                        next_slot = slot ^ 1;
                        cam_ticks += 1;
                        if cam_ticks == 1 || (cam_ticks % 121) == 0 {
                            let (gcx, gcy, gcz) = get_cam_coord(cam);
                            let (rcx, rcy, rcz) = get_rendered_cam_coord();
                            let active = is_cam_active(cam);
                            let mut msg = StackBuf::<256>::new();
                            msg.push_str("CamDiag n=");
                            msg.push_u64(cam_ticks);
                            msg.push_str(" s=");
                            msg.push_u64(slot as u64);
                            msg.push_str(" act=");
                            msg.push_u64(if active { 1 } else { 0 });
                            msg.push_str(" set=(");
                            msg.push_i32(cx as i32);
                            msg.push_str(",");
                            msg.push_i32(cy as i32);
                            msg.push_str(",");
                            msg.push_i32(cz as i32);
                            msg.push_str(") cam=(");
                            msg.push_i32(gcx as i32);
                            msg.push_str(",");
                            msg.push_i32(gcy as i32);
                            msg.push_str(",");
                            msg.push_i32(gcz as i32);
                            msg.push_str(") rnd=(");
                            msg.push_i32(rcx as i32);
                            msg.push_str(",");
                            msg.push_i32(rcy as i32);
                            msg.push_str(",");
                            msg.push_i32(rcz as i32);
                            msg.push_str(")");
                            if let Ok(s) = core::str::from_utf8(msg.as_slice()) {
                                log_line(s);
                            }
                        }
                    }
                }
            } else {
                if partner_ai_locked && p_ok {
                    release_partner_ai(partner_ped);
                }
                partner_ai_locked = false;
                destroy_cam(&mut cam);
                next_slot = 0;
                has_prev_slot = false;
                cams_initialized = false;
            }

            wait_ms(0);
        }
    }
}

pub fn init_vicehook(hmod: HMODULE) -> bool {
    if FIBER_REGISTERED.load(Ordering::Acquire) {
        return true;
    }
    unsafe {
        let vh = GetModuleHandleA(b"ViceHook.dll\0".as_ptr());
        if vh.is_null() {
            return false;
        }
        let p_reg = GetProcAddress(vh, b"scriptRegister\0".as_ptr());
        let p_unreg = GetProcAddress(vh, b"scriptUnregister\0".as_ptr());
        let p_wait = GetProcAddress(vh, b"scriptWait\0".as_ptr());
        let p_init = GetProcAddress(vh, b"nativeInit\0".as_ptr());
        let p_push = GetProcAddress(vh, b"nativePush64\0".as_ptr());
        let p_call = GetProcAddress(vh, b"nativeCall\0".as_ptr());
        if p_reg.is_null()
            || p_unreg.is_null()
            || p_wait.is_null()
            || p_init.is_null()
            || p_push.is_null()
            || p_call.is_null()
        {
            return false;
        }
        VH_MOD.store(vh as usize, Ordering::Release);
        FN_SCRIPT_REG.store(p_reg as usize, Ordering::Release);
        FN_SCRIPT_UNREG.store(p_unreg as usize, Ordering::Release);
        FN_SCRIPT_WAIT.store(p_wait as usize, Ordering::Release);
        FN_NATIVE_INIT.store(p_init as usize, Ordering::Release);
        FN_NATIVE_PUSH.store(p_push as usize, Ordering::Release);
        FN_NATIVE_CALL.store(p_call as usize, Ordering::Release);

        let reg: FnScriptRegister = core::mem::transmute(p_reg);
        reg(hmod, sp_script_main);
        FIBER_REGISTERED.store(true, Ordering::Release);
        log_line("ViceHook: bound native bridge & registered single-clock fiber.");
        true
    }
}

pub fn shutdown_vicehook(hmod: HMODULE) {
    if FIBER_REGISTERED.swap(false, Ordering::AcqRel) {
        let p_unreg = FN_SCRIPT_UNREG.load(Ordering::Acquire);
        if p_unreg != 0 {
            unsafe {
                let unreg: FnScriptUnregister = core::mem::transmute(p_unreg);
                unreg(hmod);
            }
        }
        log_line("ViceHook: unregistered fiber cleanly.");
    }
}
