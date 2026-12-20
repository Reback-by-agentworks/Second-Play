# Second-Play — Fedora / Linux Handoff

## Goal
Build a **single-screen 50/50 split-screen** co-op prototype for **GTA VI (Xbox v1.0.2.1)** with **Jason + Lucia** (2nd monitor `1440x900` Series S mode is deferred until split-screen works).

## Hardware
- **GPU:** AMD RX 9070 XT (16 GB VRAM) — use **RADV** on Linux
- **CPU:** Intel Core Ultra 5 250KF Plus
- **RAM:** 16 GB (Windows hit `15.6 / 15.9 GB` easily; switching to **Fedora** for lower RAM overhead and better AMD driver stability)
- **Monitors:** 1) 2560x1440 @ 200Hz (Series X target), 2) 1440x900 @ 75Hz (Series S target, later)

## Runner Change
- **Windows:** Tried `VODKA` (`vodka-win64`), hit recurring `DXGI_ERROR_DEVICE_HUNG` (`0x887A0006` / `0x887A0005` in `larp_gpu::rt`) on RX 9070 XT Windows drivers.
- **Linux (Fedora):** Switching to **`larp-xmem`** + **`VISE-Linux-Runner-Bundle-0.9.0-linux-x64.tar.gz`**.

## What Already Works & Is Verified
1. **VISE v0.9.0 + GTA VI 1.0.2.1:**
   - Matched `game_scarlett_master.exe` (`SizeOfImage=184995840`, `TimeDateStamp=0x6AF783D4`).
   - Verified all **6,829** native handlers.
   - Loaded `7952987A` save (`SARC0015`) at `pos=(401.0, -483.8, 5.7)`.
   - `protagonist_switcher.luau` (`F9` Path A swap) worked and swapped Jason <-> Lucia.
2. **Custom Scripts Ready:**
   - `vodka-win64/scripts/jason_lucia_coop.luau` — live Jason + Lucia detection, distance tracking, `F11` HUD toggle, `F8` Duo-Cam framing both characters.
   - `vodka-win64/scripts/protagonist_switcher.luau` — official Path A `F9` switcher.
3. **Save Directory Ready:**
   - `7952987A/` (use `LARP_DATA_DIR=<Second-Play-path>` so VODKA/larp-xmem reads `SARC0015` directly).
4. **Standalone Rust `#![no_std]` Mod (Reference):**
   - `src/` (`lib.rs`, `d3d12_hook.rs`, `input.rs`, `overlay.rs`, `state.rs`, `win32.rs`) — ultra-low-RAM (~4 MB delta) Windows D3D12/XInput prototype (`SecondPlay.asi`, 17.5 KB).

## Windows Cleanup Done
- Renamed `vodka-win64/xinput1_4.dll` -> `xinput1_4.dll.disabled` so Windows VODKA runs cleanly.
- Moved `SecondPlay.asi` -> `vodka-win64/mods/.disabled/`.
- Moved `vise-menu.asi` -> `vodka-win64/plugins/.disabled/`.

## Next Steps on Fedora
1. Place `larp-xmem` and `VISE-Linux-Runner-Bundle-0.9.0-linux-x64.tar.gz` into `Second-Play/`.
2. Copy `vodka-win64/scripts/jason_lucia_coop.luau` and `protagonist_switcher.luau` into the VISE Linux `scripts/` folder.
3. Point `LARP_DATA_DIR` to `Second-Play/` (so `7952987A` / `SARC0015` loads).
4. Implement **dual-controller input routing** (Pad0 -> Jason, Pad1 -> Lucia) and **50/50 split-screen viewport/camera rendering** on RADV/Vulkan.
