# REA Analysis of MikuMikuDance v9.32 x64 & MikuRust Audit Log

## 1. Shipped Artifact Analyzed
- **Local path (gitignored):** `reference/MMD_v932x64`
- **Source:** `MikuMikuDanceE_v932x64.zip` (6,799,642 bytes)

## 2. REA Static Findings

### `MikuMikuDance.exe`
- **SHA-256:** `07516fd3bf1e6b1339836b6773a156f61bdd6f848eeb621fdda012375df313a1` (1,722,368 bytes, PE64 `x86_64`)
- **Evidence IDs:** `ev_665559091f511c0a99197116ef44c45558881ff9db6c3132de421dc7d2d783b5` (imports), `ev_c8287797c98a42cce7ffc66b2244a80e2233d01630ce8cd698c06785ddac0d91` (hardening)
- **Observed toolchain & runtime:** MSVC 2008 (`MSVCR90.dll`, `VCOMP90.DLL` OpenMP); unsigned (`authenticode_present: disabled`), ASLR + NX enabled, HighEntropyVA & CFG disabled, debug record present.
- **Observed graphics & math pipeline:** `d3d9.dll` (`Direct3DCreate9`) + `d3dx9_43.dll` (27 functions: `D3DXQuaternionMultiply/Normalize/Inverse`, `D3DXMatrixRotationX/Y`, `D3DXVec3Transform`, `D3DXLoadMeshFromXW`, `D3DXSaveSurfaceToFileW`). Confirms **Left-Handed Y-Up** Direct3D coordinate conventions.
- **Observed media & physics:** `DSOUND.dll`, `WINMM.dll`, `AVIFIL32.dll`, `MSVFW32.dll`. Bullet Physics is statically linked (no external Bullet DLL imported).

### `Data\MMDxShow.dll`
- **SHA-256:** `71bc29e08d369f59bf409a2f56931aab34fb15ea5fd60c9f776112b6d7cc2835` (50,688 bytes, PE64 `x86_64`)
- **Evidence IDs:** `ev_066dd69935c6bf6fade957c381722550410dbce07607a5b3e3ebdf78cea5b838` (imports), `ev_6bd9b331b310db22af566f3fd9310a1e27aea56b664b7ff9eec1a278d3b7b5d0` (exports)
- **Observed role:** MSVC 2010 (`MSVCR100.dll`) DirectShow COM filter exporting `DllCanUnloadNow`, `DllGetClassObject`, `DllMain`, `DllRegisterServer`, `DllUnregisterServer`.

### Shipped Assets Verified on Disk
- **Models (`UserFile\Model\*.pmd`):** 12+ PMD v1.0 models (`magic = "Pmd"`, `version = 1.0`, Shift-JIS + optional English names), including `Miku_Hatsune_Ver2.pmd` (712,126 B) and 0-vertex `Dammy_Bone.pmd`.
- **Poses (`UserFile\Pose\*.vpd`):** 4 Shift-JIS text poses using `Bone<n>{<name>\r\n tx,ty,tz;\r\n qx,qy,qz,qw;\r\n}`; all 4 match `14/14` bones on `Miku_Hatsune_Ver2.pmd`.
- **Projects (`UserFile\*.pmm`):** Binary header `"Polygon Movie maker 0001"` (deferred to post-v0.2).
- **Palette (`Data\color.txt`):** Plain-text RGB theme table used as reference in `docs/GUI_ROADMAP.md`.

## 3. Bagian 1 Audit Findings → Bagian 3 Resolution Status

| Audit Finding | Severity | Resolution in `v0.2.0` (`crates/*`) |
| --- | --- | --- |
| Windows UTF-8 BOM (`\u{FEFF}`) broke line 1 of MCP stdio (`-32700`) | Critical | **Fixed** in `miku-mcp::process_jsonrpc_line` (`trim_start_matches('\u{FEFF}')`), verified live via PowerShell pipe + unit test. |
| `compute_world_matrices` assumed `parent_index < child_index` | High | **Fixed** via cached topological evaluation order (`compute_topological_bone_order`) + PMX out-of-order regression test. |
| PMD `bone_type == 4` child links wrongly marked `is_ik = true` | High | **Fixed** in `MmdModel::from_pmd`; only IK effectors (`ik_bones` / `bone_type == 2`) are marked `is_ik`, verified on `左ひざ` vs `左足ＩＫ`. |
| `encode_sjis_fixed` could cut mid-character on 15-byte VMD names | Medium | **Fixed** with `char`-boundary Shift-JIS encoding + regression test. |
| `set_frame` left stale bone/morph poses and ignored VMD camera tracks | Medium | **Fixed** in `Scene::set_frame` + dedicated `Timeline` module evaluating bone, morph, and camera tracks with MMD Bezier curves. |
| Single-frame `export_vmd` & missing WAV audio support | Medium | **Implemented** full multi-keyframe `Timeline` (insert/delete/list/export VMD), zero-dep RIFF WAV parser (`audio.rs`) with 30 fps RMS/peak envelope, and batch `render_sequence`. |
| Renderer alpha cutout & missing specular | Medium | **Upgraded** to two-pass alpha blending (opaque + translucent) and soft Blinn-Phong specular over MMD toon shading. |
| Nested `experiment_v1/` layout without `.gitignore` | High | **Refactored** into clean root Cargo workspace (`miku-core`, `miku-mcp`, `miku-cli`), added `.gitignore` excluding `/target/`, `/reference/`, `/AGENT.md`, and removed `experiment_v1/`. |
| VMD 64-byte bone interpolation left rows 1–3 (`16..64`) zeroed | High | **Fixed** in `vmd::pack_bone_bezier` (populated all 4 shifted 16-byte rows so `MikuMikuDance.exe` reads Y/Z/Rot Bezier curves accurately) and upgraded `renders/miku_wave_demo/miku_wave.vmd`. |
| `list_keyframes` did not resolve English bone/morph aliases | Medium | **Fixed** in `miku-mcp` (`list_keyframes` now resolves English names like `"arm_L"` / `"arm_R"` to canonical Japanese track names via `MmdModel`). |
| `AudioTrack::frame_envelope` & `get_audio_envelope` off-by-one end frame | Medium | **Fixed** by clamping to `total_frames_30fps().saturating_sub(1)` and returning `[]` cleanly on 0-sample WAVs. |
| JSON-RPC notifications outside `notifications/*` & `f64 -> f32` overflow | Medium | **Hardened** `miku-mcp` to return `None` for any JSON-RPC object without `"id"`, emit `-32600` on invalid requests, and reject non-finite `f32` overflows (`1e100`) or wrong-length arrays. |
| PMX `append_translate` (`0x0200`), PMD `*` sphere-first textures, & unmappable Shift-JIS | Low | **Fixed** in `pmx.rs`, `model.rs`, `vpd.rs`, and `formats/mod.rs` (`?` fallback instead of HTML numeric entities). |

## 4. Remaining Unknowns / Deferred Scope
- Disassembly/pseudocode of `MikuMikuDance.exe` internal IK/physics constants (requires connecting Ghidra/IDA/Kuna to REA).
- `.pmm` project parser, `.x` accessory mesh loader, Rapier3D hair/cloth physics, MME `.fx` shaders, and interactive desktop GUI (documented in `docs/GUI_ROADMAP.md`).
