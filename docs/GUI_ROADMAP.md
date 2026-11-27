# MikuRust — Bagian 4: Desktop GUI Handoff Blueprint (Home PC Continuation)

This document is the self-contained roadmap for building the interactive desktop GUI (`crates/miku-gui`) on top of the verified `miku-core` + `miku-mcp` workspace (`v0.2.0`).

---

## 1. Current Verified Baseline (Ready Before Starting GUI)

Everything below is already built, unit-tested (`cargo test --workspace`), clippy-clean (`cargo clippy --workspace --all-targets -- -D warnings`), and verified against shipped `MMD_v932x64` assets:

- **`crates/miku-core`**: PMD v1.0 & PMX 2.0/2.1 parsers, VPD/VMD read+write, RIFF WAV 30 fps audio & RMS envelope, editable multi-keyframe `Timeline` (bone/morph/camera + Bezier curves), topological FK + CCD IK + vertex/group/bone morphs + LBS skinning, and headless PNG/sequence renderer.
- **`crates/miku-mcp`**: 23-tool JSON-RPC 2.0 stdio MCP server (UTF-8 BOM-safe on Windows).
- **`crates/miku-cli`**: Standalone `miku-rust.exe` (`mcp`, `inspect`, `render`, `sequence`).

> **Home PC Prerequisites:** Install Rust (`rustup`, `RUSTUP_HOME`/`CARGO_HOME` on `D:` if desired) + GPU drivers supporting Vulkan or DirectX 12 (for `wgpu`), plus optional `ffmpeg` on `PATH` for MP4 video export.

---

## 2. GUI Stack Decision: `egui` + `wgpu` vs `Slint` + `wgpu`

You do not need to decide before reading this — pick based on which feel matters most to you when you sit at your home PC:

| Dimension | `egui` / `eframe` + `wgpu` *(Recommended for 3D Editors)* | `Slint` + `wgpu` *(Modern App Look like Aurora)* |
| --- | --- | --- |
| **3D Viewport Embedding** | First-class (`egui_wgpu::Callback`), renders directly into any panel/tab with shared `wgpu::Device` & render pass. | Possible via `wgpu` texture/underlay integration, slightly more glue code between `.slint` UI and 3D render targets. |
| **Timeline, Curve Editor & Gizmos** | Very fast to build custom canvases (frame grid, diamond keyframes, draggable Bezier handles, 3D bone gizmo overlays) using `egui::Painter`. | Declarative `.slint` excels at clean forms/lists/cards, but custom interactive curve editors and 3D gizmos take more effort. |
| **Visual Aesthetic** | Technical/tool aesthetic (like Blender / RenderDoc / Unity Inspector); customizable via `egui::Visuals`. | Polished native/modern app aesthetic out of the box (like Aurora). |
| **Build Speed & Dependencies** | Pure Rust, fast incremental compiles, MIT/Apache-2.0 license. | Requires `.slint` build step (`slint-build`); check Slint license terms (GPLv3 / Royalty-free attribution / Commercial). |
| **Best Fit For MikuRust** | **Best overall** for an MMD-style animation editor + live AI Agent viewport. | Choose if you want a sleek launcher/viewer UI first and only light timeline controls. |

---

## 3. Target Architecture: Live GUI + Shared MCP Server

The killer feature of `MikuRust` is **watching the AI Agent pose and animate Miku live inside the desktop window** while you scrub the timeline or tweak bones manually.

```mermaid
flowchart LR
    Core["crates/miku-core\nArc&lt;Mutex&lt;Scene&gt;&gt;\n+ dirty_flags / revision counter"]
    McpThread["Background MCP Thread\n(miku-mcp over stdio or local TCP/HTTP)"]
    GuiThread["Main UI Thread (crates/miku-gui)\nwgpu 3D Viewport + Timeline + Bone/Morph Inspector"]
    AudioThread["Audio Playback (rodio / cpal)\nSynced to 30 fps playhead"]

    McpThread <--> Core
    GuiThread <--> Core
    Core --> AudioThread
```

### Key Architectural Rules (Do NOT Break These)
1. **Single source of truth:** Put `Scene` inside `Arc<Mutex<Scene>>` paired with an `AtomicU64` revision counter (`scene_rev`). Whenever either the GUI or an MCP tool mutates pose, morph, timeline, or camera, bump `scene_rev`.
2. **Never block the UI thread:** `miku-mcp` reads stdio (or a local loopback port like `127.0.0.1:7878`) on a background `std::thread`, acquires the lock only for the mutation/query, drops the lock immediately, and requests a viewport repaint (`ctx.request_repaint()`).
3. **Reuse `miku-core` math directly:** The `wgpu` vertex shader takes the exact `evaluate_mesh()` output first (CPU skinning → upload dynamic vertex buffer) in Milestone 1 so visuals match the verified software renderer 1:1; move skinning to a GPU storage buffer / compute shader only after everything renders accurately.

---

## 4. Workspace Extension (`crates/miku-gui`)

Add `"crates/miku-gui"` to root `Cargo.toml` members when ready:

```text
crates/miku-gui/
├── Cargo.toml           # depends on miku-core, miku-mcp, eframe (wgpu feature), wgpu, rfd, rodio
└── src/
    ├── main.rs          # Launches eframe window + optional `--mcp` background bridge
    ├── viewport.rs      # wgpu pipeline (mesh, toon/specular WGSL shader, floor grid, bone overlay)
    ├── timeline_ui.rs   # 30 fps frame scrubber, diamond keyframes, Bezier curve widget, WAV waveform
    ├── inspector_ui.rs  # Bone tree, Euler/IK sliders, Morph sliders, Camera & Material panels
    └── playback.rs      # 30 fps transport clock + WAV audio sync via rodio
```

### Reference MMD Color Palette (Extracted from `reference/MMD_v932x64/Data/color.txt`)
If you want an authentic dark MMD theme option alongside a modern dark theme:
- **Timeline background alt rows:** `RGB(19, 19, 19)` and `RGB(55, 55, 60)`
- **Grid line / 5-frame tick / playhead:** `RGB(75, 75, 75)` / `RGB(150, 150, 255)` / `RGB(150, 255, 150)`
- **Selected keyframe highlight:** `RGB(255, 100, 100)`
- **Camera panel accent:** `RGB(50, 50, 100)` → `RGB(20, 20, 30)`
- **Morph / facial accent:** `RGB(50, 100, 50)` → `RGB(20, 30, 20)`

---

## 5. Step-by-Step Implementation Milestones (At Home)

### Milestone G1 — `wgpu` Real-Time Viewport (60 fps)
- Create `crates/miku-gui` with `eframe` (`wgpu` backend) + `rfd` native file dialog (`Open PMD/PMX`, `Open VPD/VMD`, `Open WAV`).
- Build WGSL shader (`shaders/mmd_toon.wgsl`) replicating `miku-core::renderer` math: left-handed Y-up `Mat4::look_at_lh` + `perspective_lh`, diffuse texture, two-pass alpha blending, Blinn-Phong specular, and MMD toon ramp (upgrading to real `toon01..10.bmp` + `.sph`/`.spa` matcap sphere maps).
- Add mouse orbit (RMB drag), pan (MMB drag), and zoom (scroll wheel) mutating `Scene.camera`.
- **Done check:** Load `Miku_Hatsune_Ver2.pmd` and orbit smoothly at 60 fps with crisp eyes, hair transparency, and floor grid.

### Milestone G2 — Interactive Bone/Morph Inspector & Timeline Editor
- Left panel: searchable Bone hierarchy tree + Euler rotation/translation drag sliders + `IK Enable` toggle + Morph sliders grouped by category (`eyebrow`, `eye`, `mouth`, `other`).
- Bottom panel: 30 fps MMD timeline grid showing Bone, Morph, and Camera tracks + diamond keyframe markers + WAV RMS waveform background (directly reading `AudioTrack::frame_envelope`) + Play/Pause/Scrub buttons + `Insert Keyframe` / `Delete Keyframe` / `Export VMD`.
- Add 2D Bezier curve editor popup editing `BoneKeyframe.bezier` (`0..=127` control points).
- **Done check:** Pose Miku at frame 0 and frame 30, adjust Bezier easing, scrub smoothly, export `.vmd`, and re-import in MMD v9.32 to verify visual parity.

### Milestone G3 — Real-Time Audio Playback & Live Agent MCP Attach
- Wire `rodio` (or `cpal`) to play `AudioTrack.mono_samples` synced to the 30 fps playhead (seekable on timeline scrub).
- Add `--mcp-stdio` (or local MCP bridge `--mcp-port 7878`) mode in `miku-gui` sharing `Arc<Mutex<Scene>>` so Antigravity / Claude Code can call `set_bone_pose`, `insert_bone_keyframe`, `set_frame`, and `render_frame` and you watch Miku move live in the GUI window!
- Optional: register `"miku-rust"` in `C:\Users\Cesario Hafidh\.gemini\config\mcp_config.json` once verified stable.

### Milestone G4 — Physics, `.pmm`/`.x`, & Video Export Polish
- Add `rapier3d` (or Bullet binding) reading PMD/PMX `RigidBody` and `Joint` sections for real-time twin-tail & skirt physics (start with kinematic-to-dynamic bone sync + angular spring limits).
- Add `.x` accessory loader (`stage01.x`, `negi.x`) and `.pmm` project reader (use REA + Ghidra on `MikuMikuDance.exe` if any `.pmm` field layout needs verification).
- Add one-click MP4 export button invoking `ffmpeg` with the command already generated by `miku-core::renderer::render_sequence`.

---

## 6. Verification Checklist on Home PC
1. `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass with 0 warnings.
2. Viewport opens on Windows 11 with Vulkan/DX12 backend, handles window resize and DPI scaling cleanly without device-loss crashes.
3. Live MCP pose call updates the open GUI viewport within 1 frame without deadlocking.
4. Exported `.vmd` + `.vpd` files open cleanly in reference `MikuMikuDance.exe` v9.32.
