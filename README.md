<div align="center">

<img src="docs/assets/lucvia-logo.svg" alt="LucVIAMD — LucVIa Logo" width="760" />

### Native Windows Xbox Series S Runtime & D3D12/DXIL Translator — Tuned for AMD RDNA2 (RX 6600 8 GB)

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.88%2B%20(2024)-orange.svg)](rust-toolchain.toml)
[![Target](https://img.shields.io/badge/GPU-AMD%20RDNA2%20%2F%20RX%206600%208GB-ED343E.svg)](#hardware-target--guardrails)
[![D3D12](https://img.shields.io/badge/Graphics-D3D12%20SM%206.6-F58BB9.svg)](#what-lucvia-adds)

**No game assets, executables, keys, or proprietary dumps are stored in this repository.** See [Rule #1 (Asset Policy)](docs/asset-policy.md).

</div>

---

## Overview

**LucVIa** is a performance- and rendering-focused Windows compatibility layer fork built upon **VIctory** and the **Grimkaaah** / community optimization series. It translates Xbox Series X|S PE binaries, HLE system/memory/DirectStorage/audio calls, and native RDNA2 shader programs (`FSSM` / `XBCH`) to Windows **Direct3D 12 (SM 6.6)** on the fly.

This branch specifically targets **8 GB VRAM + 16 GB system RAM AMD RDNA2** systems (reference hardware: **AMD Radeon RX 6600 8 GB + Ryzen 5 5600 + Windows 11**) running Xbox Series S targets without sacrificing visual fidelity, hair/foliage transparency, or scene lighting.

---

## What LucVIa Adds

### 1. Safe CPU ↔ GPU Pipelining & RDNA2 Stability Shields
* **Overlapped Frame Submission (`VICTORY_LATE_WAIT=2`):** Lets CPU command-list preparation run concurrently with GPU execution instead of idling synchronously per submission (`VICTORY_RELAY=0` remains safe for 8 GB WDDM stability).
* **Raw Buffer View Clamping (`VICTORY_RAW_VIEW_CLAMP=1`):** Clamps out-of-bounds, unaligned, or zero-element raw SRV/UAV descriptors (`raw_at` / `raw_uav_at`) to avoid RDNA2 `DXGI_ERROR_DEVICE_HUNG` faults.
* **Common-State Decay Tracking (`HostList::buffer_state`):** Tracks `Shadow` buffers across draw/dispatch bindings and splits `ExecuteCommandLists` cleanly before `D3D12_RESOURCE_STATE_COMMON` decay hazards.

### 2. Buffer Copy Cuts, Lockless Pipelines & Memory Efficiency
* **GPU Read-Only Memory Skipping (`VICTORY_GPU_RO_SKIP=1`):** Clips GPU-RO regions and routes shader UAV write tracking through `Shadow::shader_writes` so static title allocations are not repeatedly re-compared.
* **Large `XMemAllocDefault` Write-Watch (`VICTORY_WATCH_LARGE_XMEM=1`):** Attaches `MEM_WRITE_WATCH` tracking to large console allocations and explicit placements, cutting redundant full-range frame scans.
* **AVX2 Non-Temporal Snapshots:** Uses `_mm256_stream_si256` (`>= 64 KiB`) in `Shadow` snapshots to avoid polluting Ryzen L3 cache during buffer comparisons.
* **`mimalloc` Global Allocator & `TEXTURE_TURNS`:** Replaces the default host allocator (with process-heap fallback support) and rotates resting texture hash checks across 4 frames (`VICTORY_TEXTURE_TURNS=1`).
* **Coalesced Card Steps (`VICTORY_CARD_STEPS=2`, `VICTORY_CARD_STEPS_JOIN=4096`):** Merges adjacent staging spans within a 4 KiB gap into single host-to-card transfers (~3.5x fewer copy commands).
* **Per-Name Pipeline Synchronization & Batched Landings:** Replaces coarse hash-bucketed pipeline library locks with per-pipeline name condition variables, freezes static sampler order, and batches DirectStorage `landed_beside` updates.
* **Time-Critical Audio Decoder Thread:** Sets `THREAD_PRIORITY_TIME_CRITICAL` on audio decode workers to prevent crackles under heavy shader/frame load.

### 3. Zero-Drain Stage-Scoped Mesh Launch (`VICTORY_MESH_LAUNCH=1`)
* Embeds a dedicated HLSL amplification shader (`as_6_6`, [`launch.hlsl`](crates/victory-gpu/src/launch.hlsl)) that validates and bounds indirect mesh records (`DispatchMesh`) directly on the GPU without draining the graphics pipeline between draws for CPU/compute clamps.
* Cache-key isolation (`container_uses_mesh_launch`) scopes the payload flag strictly to `HwStage::Ms` shaders so existing non-mesh VS/PS/CS shader caches remain 100% valid.

### 4. RDNA2 Rendering Accuracy, 8 GB Texture Fallback & Scene-Only RCAS
* **64-bit Integer & Wave64 Fixes:** Accurate dword-split 64-bit `u64`/`i64` comparisons, `v_mad_u64_u32` carry propagation, `ds_bpermute_b32` half-wave wrap & `waveActiveBallot` inactive-lane zeroing for Wave32/Wave64, and `Tracer::waterfall_shape` descriptor loop recovery.
* **Non-Local Texture Fallback (`VICTORY_TEXTURES_IN_PC=1`):** Places overflow title textures in host-visible `L0` memory when local VRAM is tight—guarded by `residency::pressured()` (`VICTORY_RESIDENCY=1`, `VICTORY_RESIDENCY_LIMITED=1`) to protect 16 GB RAM / WDDM `NON_LOCAL` budgets.
* **Scene-Only 5-Tap Anti-Ringing RCAS (`VICTORY_SHARPEN=0.35`):** Sharpens the 3D scene plane (`t0`) during display composition (`VICTORY_PLANES=1`) while keeping the 2D HUD/UI overlay (`t1`) untouched, paired with Rockstar native 2/3 TAAU (`VICTORY_UPSCALER=6`).

---

## Hardware Target & Guardrails

Default settings in [`scripts/play-lucvia.ps1`](scripts/play-lucvia.ps1) are tuned for **8 GB VRAM + 16 GB DDR4**:

| Switch | Value | Purpose |
| :--- | :--- | :--- |
| `VICTORY_EARLY_DEPTH` | `0` | Keeps default depth behavior for transparent & hair passes |
| `VICTORY_BVH_BUILDER` | `0` | Disables heavy RT BVH rebuilds; pairs with `VICTORY_AMBIENT` (`1.05`) & `VICTORY_AMBIENT_AIR` (`1.25`) |
| `VICTORY_UPSCALER` | `6` | Rockstar native TAAU temporal upscaling + `VICTORY_SHARPEN=0.35` |
| `VICTORY_LATE_WAIT` / `VICTORY_RELAY` | `0` / `0` (`Stable`), `2` / `2` (`Fast`) | Synchronous ring safety with `VICTORY_PORT_CONSTANTS=1` in `Stable`; full async relay in `Fast` |
| `VICTORY_MESH_LAUNCH` | `1` | Card-side indirect mesh bounding via amplification stage |
| `VICTORY_RESIDENCY` / `VICTORY_RESIDENCY_LIMITED` | `1` / `1` | Keeps system RAM & WDDM non-local shared memory safe on 16 GB hosts |
| `VICTORY_D3D12_DRED` | `light` | Lightweight DRED diagnostics without excessive memory tax |

---

## Building from Source

### Prerequisites
* Windows 10 / 11 (x86_64)
* Rust toolchain matching [`rust-toolchain.toml`](rust-toolchain.toml) (`1.88+`)
* MSVC Build Tools (`x86_64-pc-windows-msvc`) & Windows 11 SDK

### Build & Verify

```powershell
# Verify asset policy and tests
cargo test -p xtask
cargo test -p victory-shader --lib
cargo test -p victory-gpu --lib -- --test-threads=1
cargo test -p victory-hle --lib -- --test-threads=1

# Build release binary
cargo build --release --bin victory
```

---

## Running

You must supply your own legal copy of the Xbox Series title executable outside this repository:

```powershell
# Warm cached pipelines (optional, if you already have a known-pipelines book)
.\target\release\victory.exe warm --jobs 2 --used

# Launch with RX 6600 8GB Stable profile (1080p TAAU + RCAS 0.35)
.\scripts\play-lucvia.ps1 -Exe "C:\Path\To\title.exe"

# Optional: 936p internal output or Diagnostics build
.\scripts\play-lucvia.ps1 -Exe "C:\Path\To\title.exe" -Preset FSR936p
```

Configuration can also be stored in a local untracked `victory.toml` (see [`victory.example.toml`](victory.example.toml)). Runtime caches are placed in `%LOCALAPPDATA%` outside the repository.

---

## Architecture & Docs

* [Architecture Overview](docs/architecture.md)
* [Asset Policy (Rule #1)](docs/asset-policy.md)
* [Technical Findings](docs/findings.md)
* [Ray Tracing Notes](docs/fork-ray-tracing.md)
* [Frame Capture & Replay](docs/replay.md)

---

## Credits & License

LucVIa builds directly on the open-source research and optimizations of **VIctory**, **Grimkaaah**, **sley**, **fxceless**, **trustno1**, and **foxhound** contributors.

Licensed under the **GNU General Public License v3.0 or later** — see [LICENSE](LICENSE).
