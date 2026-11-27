<div align="center">

# hibiki-mmd (響き)

**Pure-Rust MMD Animation Engine, 30 fps Bezier Timeline, WAV Audio Sync & 23-Tool MCP Server**

[![Rust](https://img.shields.io/badge/rust-2021_edition-dea584?logo=rust)](Cargo.toml)
[![Version](https://img.shields.io/badge/version-0.2.0-blue)](Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP_Tools-23_stdio_JSON--RPC-6e56cf)](crates/miku-mcp/src/lib.rs)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

</div>

`hibiki-mmd` is a lightweight, zero-GPU-dependency MikuMikuDance (`PMD` / `PMX` / `VPD` / `VMD`) animation engine and headless studio written in pure Rust. It combines binary model/motion I/O, topological FK + CCD IK rigging, a 30 fps cubic Bezier multi-keyframe timeline, RIFF/WAV audio envelope analysis, a CPU toon software rasterizer, and a **built-in 23-tool Model Context Protocol (MCP) server** so AI agents and scripts can author animations, sync beats, export `.vmd` motions, and render PNG sequences out of the box.

---

## Visual Showcase

### 60-Frame Animation Authored End-to-End via MCP (`30 fps`)

Generated entirely through stdio MCP tool calls (`load_model` → `load_audio` → `get_audio_envelope` → `insert_bone_keyframe` / `insert_morph_keyframe` / `insert_camera_keyframe` → `export_vmd` → `render_sequence`):

<p align="center">
  <img src="samples/demo_wave.gif" alt="60-frame 30 fps greeting and wave animation rendered by hibiki-mmd" width="380" />
</p>

<p align="center">
  <img src="samples/demo_storyboard.png" alt="8-frame storyboard from frame 0 to frame 56" width="820" />
</p>

### Headless CPU Toon + Specular Rasterizer (~20–24 ms / frame)

| Rest Pose (Auto-Framed Camera) | Multi-Track Timeline Pose (Frame 16) |
| :---: | :---: |
| <img src="samples/miku_rest.png" alt="Rest pose render with two-pass alpha and toon shading" width="340" /> | <img src="samples/miku_v2_posed.png" alt="Posed and morphed render at frame 16" width="340" /> |
| Two-pass alpha blending + floor grid (`512×640`) | Bone Bezier + facial morph + camera orbit (`512×640`) |

---

## Architecture

```mermaid
flowchart LR
    Agent["AI Agent / CLI\n(stdio JSON-RPC 2.0)"]
    MCP["crates/miku-mcp\n23 Hardened MCP Tools"]
    Scene["crates/miku-core::Scene\nModel + Timeline + Audio + Camera"]
    Rig["Rig & Morph Engine\nTopological FK · Append · CCD IK · LBS"]
    Audio["WAV Sync Engine\nPCM 8/16/24/32 & Float32 · 30 fps RMS"]
    Render["CPU Toon Rasterizer\n2-Pass Alpha · Specular · Z-Buffer"]
    Out["Outputs\n.vmd · .vpd · .png Sequence · ffmpeg MP4"]

    Agent <--> MCP
    MCP <--> Scene
    Scene --> Rig
    Scene --> Audio
    Rig --> Render
    Render --> Out
    Scene --> Out
```

---

## Key Capabilities (`v0.2.0`)

- **Complete Core MMD Format Support**
  - **Models:** `PMD v1.0` (Shift-JIS + optional English extensions, dualdiffuse/sphere material slots) and `PMX 2.0 / 2.1` (UTF-16LE & UTF-8, `BDEF1` / `BDEF2` / `BDEF4` / `SDEF` / `QDEF` skinning, vertex, group, and bone morphs).
  - **Poses & Motions:** `VPD` pose import/export (Shift-JIS & UTF-8) and `VMD 0002` multi-keyframe import/export with full 64-byte 4-row shifted bone Bezier tables (`c * 16 + {0,4,8,12}`) and 24-byte camera Bezier tables compatible with `MikuMikuDance.exe` and Blender `mmd_tools`.
  - **Audio:** Zero-dependency `RIFF/WAV` parser supporting 8/16/24/32-bit PCM, `WAVE_FORMAT_EXTENSIBLE`, and 32-bit IEEE float, downmixing stereo/multi-channel audio to normalized mono with 30 fps per-frame RMS and peak amplitude envelopes.
- **MMD-Accurate Rigging & Deformation**
  - Left-handed Y-up coordinate space matching Direct3D9 MMD conventions.
  - Cycle-safe topological Forward Kinematics (handles out-of-order `parent_index > child_index` PMX rigs), PMX `append_rotate` (`0x0100`) and `append_translate` (`0x0200`) grant inheritance, damped CCD IK solver with knee Euler angle limits, and 4-bone Linear Blend Skinning.
- **Editable 30 fps Multi-Keyframe Timeline**
  - Sorted per-bone, per-morph, and camera tracks supporting out-of-order insertion, updates, deletion, fractional-frame evaluation, MMD cubic Bezier easing (`0..=127`), and 1-frame camera cuts (`span == 1`) vs smooth camera interpolation (`span > 1`).
  - Bilingual lookup: pose, query, or delete keyframes using either canonical Japanese names (`左腕`, `笑い`) or English aliases (`arm_L`, `smile`).
- **Pure-Rust Headless Renderer**
  - Perspective-correct textured software rasterizer with Z-buffering, opaque + translucent two-pass alpha blending, soft Blinn-Phong specular highlights over 3-band MMD toon diffuse shading, single-frame PNG export, and batch 30 fps PNG sequence rendering with a ready-to-run `ffmpeg` MP4 + WAV mux command.

---

## Built-in MCP Tools (23 Tools)

Run `miku-rust mcp` to expose all 23 JSON-RPC 2.0 tools over `stdio` (UTF-8 BOM-safe on Windows pipes):

| Category | Tools |
| --- | --- |
| **Scene & Inspection (5)** | `load_model`, `get_scene_info`, `list_bones`, `list_morphs`, `list_materials` |
| **Immediate Posing (3)** | `set_bone_pose`, `set_morph`, `reset_pose` |
| **Timeline Keyframing (6)** | `set_frame`, `insert_bone_keyframe`, `insert_morph_keyframe`, `insert_camera_keyframe`, `delete_keyframe`, `list_keyframes` |
| **Pose / Motion I/O (4)** | `load_vpd`, `export_vpd`, `load_vmd`, `export_vmd` |
| **Audio Sync & Rendering (5)** | `load_audio`, `get_audio_envelope`, `set_camera`, `render_frame`, `render_sequence` |

### MCP Client Configuration (`mcp_config.json` / Claude Desktop / Cursor)

```json
{
  "mcpServers": {
    "hibiki-mmd": {
      "command": "C:/path/to/hibiki-mmd/target/release/miku-rust.exe",
      "args": ["mcp"]
    }
  }
}
```

---

## Quick Start

### 1. Build & Run Tests

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release
```

### 2. CLI Usage

```powershell
# Inspect model metadata, bounding box, bones, materials, and morphs as JSON
.\target\release\miku-rust.exe inspect path\to\model.pmd

# Render a single posed frame to PNG
.\target\release\miku-rust.exe render path\to\model.pmd --vpd pose.vpd --out frame.png --yaw 18 --pitch 6 --width 512 --height 640

# Render a 30 fps PNG animation sequence from VMD + WAV (prints ready-to-run ffmpeg MP4 command)
.\target\release\miku-rust.exe sequence path\to\model.pmd --vmd motion.vmd --wav song.wav --out-dir out_frames --start 0 --end 60 --step 1

# Start the stdio JSON-RPC 2.0 MCP server
.\target\release\miku-rust.exe mcp
```

---

## Workspace Layout

```text
hibiki-mmd/
├── Cargo.toml                 # Workspace manifest (miku-core, miku-mcp, miku-cli)
├── LICENSE                    # MIT License
├── crates/
│   ├── miku-core/             # PMD/PMX/VPD/VMD I/O, WAV envelope, Timeline, FK/IK/Skinning, CPU Renderer
│   ├── miku-mcp/              # 23-tool JSON-RPC 2.0 stdio MCP server
│   └── miku-cli/              # Standalone `miku-rust` CLI + integration & adversarial test suite
├── docs/
│   ├── GUI_ROADMAP.md         # Roadmap for interactive desktop GUI (wgpu + egui/Slint + live MCP attach)
│   └── REA_MMD_ANALYSIS.md    # Reverse-engineering & format verification notes
└── samples/                   # Sample renders, storyboard, and animated GIF preview
```

---

## Roadmap

- [x] `PMD` / `PMX` / `VPD` / `VMD` parsers & writers + Shift-JIS / UTF-16LE / UTF-8 text handling
- [x] Topological FK, PMX grant/append bones, CCD IK solver, and vertex/group/bone morphs
- [x] 30 fps multi-keyframe Bezier timeline + RIFF/WAV amplitude envelope sync
- [x] Two-pass alpha + toon/specular headless PNG & sequence renderer
- [x] Hardened 23-tool `stdio` MCP server
- [ ] Interactive desktop GUI (`wgpu` 60 fps viewport, timeline curve editor, `rodio` playback, live shared `Arc<Mutex<Scene>>` MCP bridge) — see [`docs/GUI_ROADMAP.md`](docs/GUI_ROADMAP.md)
- [ ] Real-time rigid-body hair/cloth physics (`rapier3d`) and `.x` / `.pmm` stage support

---

## License & Credits

- **Code License:** Released under the [MIT License](LICENSE).
- **Non-Affiliation & Sample Model Attribution:** `hibiki-mmd` is an independent open-source project and is not affiliated with or endorsed by Crypton Future Media, INC. or Yu Higuchi. Sample preview renders depict the Animasa *Hatsune Miku* model (*Character: © Crypton Future Media, INC. `www.piapro.net`, used non-commercially under the Piapro Character License*).
