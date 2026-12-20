# Second-Play

Open-source **single-screen 50/50 split-screen co-op prototype** for **GTA VI (Xbox v1.0.2.1)** running via `LarpXmem` / `GE-Proton` + `VISE` (`ViceHook.dll`).

> **Status:** Working open-world split-screen prototype (no proprietary game files, runners, or saves included). Shared publicly so contributors can help finish P2 weapons, combat, map/HUD, and post-composite Frame Generation.

## What Already Works
- **Zero-PSO `CopyTextureRegion` 50/50 Split-Composite** (`src/d3d12_hook.rs`):
  - Side-by-Side (`2x 1280x1440`) and Top-Bottom (`2x 2560x720`, default) layouts.
  - Exact `CAM_SEQ` / `LAST_COPIED_SEQ` handshake with zero ghosting and ~0.1% drift across **6,120+ consecutive frames** (`s0=3063 / s1=3057`).
- **Single-Clock `ViceHook.dll` Native Bridge** (`src/vicehook.rs`):
  - Binary-verified **16-byte entity handles** (`Ent16 { lo, hi }`) and **packed `Vector3`** (`x | (y << 32), z`).
  - Independent P1 & P2 right-stick camera orbit with per-frame `motion_blur = 0`.
  - Binary-verified **12-cell `TASK_GO_STRAIGHT_TO_COORD`** animated walking & sprint (`L3`) for P2, smooth stop (`CLEAR_PED_TASKS` + `blend=0.0`), and animated jump (`TASK_JUMP`).
  - Despawn protection (`SET_ENTITY_AS_MISSION_ENTITY`) and `PERSCHAR` fallback (`_QUERY_PERSCHAR_INDEX_FROM_HASH` → `_GET_PERSCHAR_PED_INDEX`).
- **Dual XInput Controller Routing** (`src/input.rs`, `src/overlay.rs`):
  - Live `P1` / `P2` analog stick & button badges + RAM monitor.

## Controls
| Key / Button | Action |
|---|---|
| `F11` | Toggle Split-Screen ON / OFF |
| `Shift + F11` | Switch Layout (`Top-Bottom` ↔ `Side-by-Side`) |
| `Ctrl + F11` | Swap P1 ↔ P2 controllers |
| `Alt + F11` | Toggle Overlay HUD |
| P2 Left Stick | Move partner (animated `TASK_GO_STRAIGHT_TO_COORD`) |
| P2 Right Stick | Orbit P2 camera |
| P2 `L3` | Sprint |
| P2 `A` | Animated jump (`TASK_JUMP`) |
| P2 `LB` | Cycle `SET_CURRENT_PED_WEAPON` hashes (WIP — needs GTA VI inventory hashes) |
| P2 `B` | Soft stop / hold position |

## Build (`#![no_std]` Windows x64 DLL)
```bash
rustup target add x86_64-pc-windows-gnu
mkdir -p build
rustc --edition 2021 --target x86_64-pc-windows-gnu --crate-type cdylib \
  -C opt-level=s -C lto=fat -C codegen-units=1 -C panic=abort -C strip=symbols \
  -C linker=x86_64-w64-mingw32-gcc \
  -C link-arg=-nostdlib -C link-arg=-Wl,--entry,_DllMainCRTStartup \
  -C link-arg=-Wl,--subsystem,windows \
  -C link-arg=-lkernel32 -C link-arg=-luser32 -C link-arg=-lgdi32 \
  src/lib.rs -o build/SecondPlay.asi
```

Copy `build/SecondPlay.asi` and `SecondPlay.ini` into your `larp/bin/plugins/` directory.

## Known Issues / Open TODOs (Contributions Welcome!)
1. **P2 Weapons:** `GET_BEST_PED_WEAPON` crashes (`exit code 5`) inside inventory lookup. Direct `SET_CURRENT_PED_WEAPON` works without crashing, but needs valid GTA VI weapon/collection hashes (`_GIVE_WEAPON_COLLECTION_TO_PED`, `0x338DA2FB7665FB50`).
2. **P2 Combat / Police:** Pressing `X` (`TASK_COMBAT_PED` + `REPORT_CRIME`) is temporarily disabled because it triggered `exit code 5` in testing.
3. **P2 Map / Phone:** GTA VI's native phone and pause map are tied to `PLAYER_PED_ID()`. A custom P2 radar/coordinate overlay or top-down mini-cam is planned.
4. **Frame Generation:** Built-in FG (FSR/XeFG) runs before `Present()` and interpolates between P1 and P2 frames. External post-composite FG (e.g., `lsfg-vk`) is the recommended path.
5. **Story Missions:** Open-world roaming works well; scripted story missions assume a single player entity.
6. **LOD Distance:** Far-separated characters drop to lower LOD because engine streaming focuses on P1.
7. **P1 Weapons & Vehicles:** P1 can currently only draw weapons inside vehicles, and P2 can only enter vehicles as a passenger after P1 gets in.
8. **Occasional Camera Swapping & Visual Quality:** P1 and P2 cameras can occasionally swap places during heavy frame-pacing spikes, and overall visual quality/sharpness is degraded under split-screen (reduced render resolution + disabled motion blur/VRS).
