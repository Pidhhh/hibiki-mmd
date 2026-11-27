//! Built-in MCP (Model Context Protocol) JSON-RPC 2.0 server over stdio.
//!
//! Strips UTF-8 BOM (`\u{FEFF}`) defensively on incoming stdio lines (fixing Windows/PowerShell pipes)
//! and exposes 23 tools covering model inspection, posing, morphs, multi-keyframe timeline authoring,
//! WAV 30 fps audio sync, VPD/VMD I/O, and single/sequence PNG rendering.

use anyhow::{bail, Result};
use miku_core::renderer::{render_scene_to_png, render_sequence};
use miku_core::scene::{CameraKeyframeInput, Scene};
use miku_core::timeline::LINEAR_BEZIER;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::Path;

const SERVER_NAME: &str = "miku-rust";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn run_stdio_server() -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut scene = Scene::default();

    for line in stdin.lock().lines() {
        let line = line?;
        if let Some(resp) = process_jsonrpc_line(&mut scene, &line) {
            writeln!(out, "{resp}")?;
            out.flush()?;
        }
    }
    Ok(())
}

/// Parse and handle a single raw stdio line (tolerating leading UTF-8 BOM `\u{FEFF}`).
pub fn process_jsonrpc_line(scene: &mut Scene, raw_line: &str) -> Option<Value> {
    let trimmed = raw_line.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return None;
    }
    let req: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {e}") }
            }));
        }
    };
    handle_jsonrpc_request(scene, &req)
}

pub fn handle_jsonrpc_request(scene: &mut Scene, req: &Value) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": { "code": -32600, "message": "Invalid Request: expected JSON object" }
        }));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id.map(|req_id| {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": { "code": -32600, "message": "Invalid Request: missing string 'method'" }
            })
        });
    };
    // JSON-RPC 2.0: any request object lacking an "id" member is a Notification and MUST NOT receive a response.
    let req_id = id?;
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let client_proto = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "protocolVersion": client_proto,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    }
                }
            }))
        }
        "ping" => Some(json!({ "jsonrpc": "2.0", "id": req_id, "result": {} })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": { "tools": tool_definitions() }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (is_error, payload) = match dispatch_tool(scene, name, &args) {
                Ok(v) => (false, v),
                Err(e) => (true, json!({ "error": format!("{e:#}") })),
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                    }],
                    "structuredContent": payload,
                    "isError": is_error
                }
            }))
        }
        other => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": { "code": -32601, "message": format!("Method not found: {other}") }
        })),
    }
}

pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "load_model",
            "description": "Load a MikuMikuDance .pmd or .pmx model into the active scene and auto-frame the camera.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "name": "get_scene_info",
            "description": "Inspect loaded model stats, timeline summary, loaded WAV audio info, camera, light, and active frame.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_bones",
            "description": "List or filter bones (Japanese/English name, parent, rest position, is_ik effector flag).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                }
            }
        },
        {
            "name": "list_morphs",
            "description": "List or filter vertex/group/bone morphs in the loaded model with current weights.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                }
            }
        },
        {
            "name": "list_materials",
            "description": "List materials in the loaded model (diffuse RGBA, specular, alpha/translucent, texture path, triangle count).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "set_bone_pose",
            "description": "Set an immediate bone pose override (translation + Euler degrees [rx,ry,rz] or quaternion [qx,qy,qz,qw]).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bone": { "type": "string" },
                    "translation": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "euler_deg": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "quaternion": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 }
                },
                "required": ["bone"]
            }
        },
        {
            "name": "set_morph",
            "description": "Set an immediate morph weight (typically 0.0..=1.0).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "morph": { "type": "string" },
                    "weight": { "type": "number" }
                },
                "required": ["morph", "weight"]
            }
        },
        {
            "name": "reset_pose",
            "description": "Reset active bone pose and morph overrides back to rest pose (keeps timeline tracks intact).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "load_vpd",
            "description": "Apply a MikuMikuDance .vpd pose file to the currently loaded model.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "name": "export_vpd",
            "description": "Export active bone poses as a Shift-JIS MikuMikuDance .vpd pose file.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "name": "load_vmd",
            "description": "Import a MikuMikuDance .vmd motion file into the timeline (replace=true by default) and evaluate frame 0.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "replace": { "type": "boolean" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "export_vmd",
            "description": "Export the full multi-keyframe timeline (or active pose snapshot at snapshot_frame if timeline is empty) to .vmd.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "frame": { "type": "integer", "minimum": 0 }
                },
                "required": ["path"]
            }
        },
        {
            "name": "set_frame",
            "description": "Evaluate all timeline tracks (bones, morphs, camera) at a specific frame (supports fractional frames with MMD Bezier interpolation).",
            "inputSchema": {
                "type": "object",
                "properties": { "frame": { "type": "number", "minimum": 0 } },
                "required": ["frame"]
            }
        },
        {
            "name": "insert_bone_keyframe",
            "description": "Insert or update a bone keyframe on the timeline at `frame` with optional Bezier easing [x1,y1,x2,y2] (0..=127).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bone": { "type": "string" },
                    "frame": { "type": "integer", "minimum": 0 },
                    "translation": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "euler_deg": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "quaternion": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "bezier": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 127 }, "minItems": 4, "maxItems": 4 }
                },
                "required": ["bone", "frame"]
            }
        },
        {
            "name": "insert_morph_keyframe",
            "description": "Insert or update a morph keyframe on the timeline at `frame`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "morph": { "type": "string" },
                    "frame": { "type": "integer", "minimum": 0 },
                    "weight": { "type": "number" }
                },
                "required": ["morph", "frame", "weight"]
            }
        },
        {
            "name": "insert_camera_keyframe",
            "description": "Insert or update a camera keyframe on the timeline at `frame` with optional Bezier easing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "frame": { "type": "integer", "minimum": 0 },
                    "target": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "distance": { "type": "number" },
                    "yaw_deg": { "type": "number" },
                    "pitch_deg": { "type": "number" },
                    "fov_deg": { "type": "number" },
                    "bezier": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 127 }, "minItems": 4, "maxItems": 4 }
                },
                "required": ["frame"]
            }
        },
        {
            "name": "delete_keyframe",
            "description": "Delete a keyframe from track 'bone', 'morph', or 'camera' at `frame`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "track": { "type": "string", "enum": ["bone", "morph", "camera"] },
                    "name": { "type": "string", "description": "Bone or morph name (required for bone/morph tracks)" },
                    "frame": { "type": "integer", "minimum": 0 }
                },
                "required": ["track", "frame"]
            }
        },
        {
            "name": "list_keyframes",
            "description": "List keyframes on the timeline, optionally filtered by track ('bone'|'morph'|'camera'), name, and frame range.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "track": { "type": "string", "enum": ["bone", "morph", "camera"] },
                    "name": { "type": "string" },
                    "start_frame": { "type": "integer", "minimum": 0 },
                    "end_frame": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                }
            }
        },
        {
            "name": "load_audio",
            "description": "Load a RIFF/WAV audio track (PCM 8/16/24/32-bit or IEEE float32) for 30 fps timeline synchronization.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "name": "get_audio_envelope",
            "description": "Return per-frame 30 fps RMS and peak amplitude energy from the loaded WAV track for lip-sync or beat-synced keyframes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "start_frame": { "type": "integer", "minimum": 0 },
                    "end_frame": { "type": "integer", "minimum": 0 }
                }
            }
        },
        {
            "name": "set_camera",
            "description": "Configure viewport camera (target, distance, yaw_deg, pitch_deg, fov_deg, width, height) and IK toggle.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "distance": { "type": "number" },
                    "yaw_deg": { "type": "number" },
                    "pitch_deg": { "type": "number" },
                    "fov_deg": { "type": "number" },
                    "width": { "type": "integer", "minimum": 64, "maximum": 2048 },
                    "height": { "type": "integer", "minimum": 64, "maximum": 2048 },
                    "enable_ik": { "type": "boolean" }
                }
            }
        },
        {
            "name": "render_frame",
            "description": "Render the active posed MMD scene to a single PNG image file.",
            "inputSchema": {
                "type": "object",
                "properties": { "output_path": { "type": "string" } },
                "required": ["output_path"]
            }
        },
        {
            "name": "render_sequence",
            "description": "Render a 30 fps PNG image sequence from start_frame..=end_frame into output_dir and return a ready-to-run ffmpeg MP4 mux command.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "output_dir": { "type": "string" },
                    "start_frame": { "type": "integer", "minimum": 0 },
                    "end_frame": { "type": "integer", "minimum": 0 },
                    "step": { "type": "integer", "minimum": 1 }
                },
                "required": ["output_dir", "start_frame", "end_frame"]
            }
        }
    ])
}

fn req_finite_f32(args: &Value, key: &str) -> Result<f32> {
    let raw = args
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow::anyhow!("missing or invalid number '{key}'"))?;
    let val = raw as f32;
    if !val.is_finite() {
        bail!("number '{key}' is out of finite f32 range");
    }
    Ok(val)
}

fn opt_finite_f32(args: &Value, key: &str) -> Result<Option<f32>> {
    let Some(v) = args.get(key) else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let raw = v
        .as_f64()
        .ok_or_else(|| anyhow::anyhow!("expected number for '{key}'"))?;
    let val = raw as f32;
    if !val.is_finite() {
        bail!("number '{key}' is out of finite f32 range");
    }
    Ok(Some(val))
}

fn opt_vec3(v: &Value, key: &str) -> Result<Option<[f32; 3]>> {
    let Some(field) = v.get(key) else {
        return Ok(None);
    };
    if field.is_null() {
        return Ok(None);
    }
    let arr = field
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected 3-element number array for '{key}'"))?;
    if arr.len() != 3 {
        bail!("expected 3 numbers for '{key}', got {}", arr.len());
    }
    let mut out = [0.0f32; 3];
    for (i, item) in arr.iter().enumerate() {
        let f = item
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("non-numeric element in '{key}'"))?
            as f32;
        if !f.is_finite() {
            bail!("non-finite number in '{key}'");
        }
        out[i] = f;
    }
    Ok(Some(out))
}

fn opt_vec4(v: &Value, key: &str) -> Result<Option<[f32; 4]>> {
    let Some(field) = v.get(key) else {
        return Ok(None);
    };
    if field.is_null() {
        return Ok(None);
    }
    let arr = field
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected 4-element number array for '{key}'"))?;
    if arr.len() != 4 {
        bail!("expected 4 numbers for '{key}', got {}", arr.len());
    }
    let mut out = [0.0f32; 4];
    for (i, item) in arr.iter().enumerate() {
        let f = item
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("non-numeric element in '{key}'"))?
            as f32;
        if !f.is_finite() {
            bail!("non-finite number in '{key}'");
        }
        out[i] = f;
    }
    Ok(Some(out))
}

fn opt_bezier4(v: &Value, key: &str) -> Result<Option<[u8; 4]>> {
    let Some(field) = v.get(key) else {
        return Ok(None);
    };
    if field.is_null() {
        return Ok(None);
    }
    let arr = field
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected 4-element integer array for '{key}'"))?;
    if arr.len() != 4 {
        bail!("expected 4 integers for '{key}', got {}", arr.len());
    }
    let mut out = [0u8; 4];
    for (i, item) in arr.iter().enumerate() {
        let u = item
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("expected integer in 0..=127 for '{key}'"))?;
        out[i] = u.min(127) as u8;
    }
    Ok(Some(out))
}

pub fn dispatch_tool(scene: &mut Scene, name: &str, args: &Value) -> Result<Value> {
    match name {
        "load_model" => {
            let path_str = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'path'"))?;
            let model = scene.load_model(Path::new(path_str))?;
            let (bmin, bmax) = model.bounding_box();
            Ok(json!({
                "status": "loaded",
                "format": model.format,
                "name": model.name,
                "name_en": model.name_en,
                "vertices": model.vertices.len(),
                "triangles": model.indices.len() / 3,
                "materials": model.materials.len(),
                "textures_loaded": model.textures.len(),
                "bones": model.bones.len(),
                "ik_chains": model.ik_chains.len(),
                "morphs": model.morphs.len(),
                "bounds_min": bmin.to_array(),
                "bounds_max": bmax.to_array(),
                "camera": scene.camera
            }))
        }
        "get_scene_info" => {
            let model_info = scene.model.as_ref().map(|m| {
                json!({
                    "path": m.source_path,
                    "format": m.format,
                    "name": m.name,
                    "name_en": m.name_en,
                    "vertices": m.vertices.len(),
                    "materials": m.materials.len(),
                    "bones": m.bones.len(),
                    "morphs": m.morphs.len(),
                    "ik_chains": m.ik_chains.len()
                })
            });
            Ok(json!({
                "model": model_info,
                "active_bone_overrides": scene.bone_poses.len(),
                "active_morph_overrides": scene.morph_weights.len(),
                "timeline": {
                    "bone_tracks": scene.timeline.bone_tracks.len(),
                    "bone_keyframes": scene.timeline.total_bone_keyframes(),
                    "morph_tracks": scene.timeline.morph_tracks.len(),
                    "morph_keyframes": scene.timeline.total_morph_keyframes(),
                    "camera_keyframes": scene.timeline.camera_track.len(),
                    "max_frame": scene.timeline.max_frame()
                },
                "audio": scene.audio.as_ref().map(|a| a.info()),
                "current_frame": scene.current_frame,
                "enable_ik": scene.enable_ik,
                "camera": scene.camera,
                "light": scene.light
            }))
        }
        "list_bones" => {
            let model = scene.require_model()?;
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 200) as usize;

            let filtered: Vec<_> = model
                .bones
                .iter()
                .filter(|b| {
                    q.is_empty()
                        || b.name.to_ascii_lowercase().contains(&q)
                        || b.name_en
                            .as_deref()
                            .is_some_and(|e| e.to_ascii_lowercase().contains(&q))
                })
                .collect();
            let total = filtered.len();
            let page: Vec<_> = filtered
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|b| {
                    json!({
                        "index": b.index,
                        "name": b.name,
                        "name_en": b.name_en,
                        "parent": b.parent,
                        "rest_pos": b.rest_pos.to_array(),
                        "is_ik": b.is_ik
                    })
                })
                .collect();
            Ok(json!({ "total": total, "offset": offset, "count": page.len(), "bones": page }))
        }
        "list_morphs" => {
            let model = scene.require_model()?;
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 200) as usize;

            let filtered: Vec<_> = model
                .morphs
                .iter()
                .filter(|m| {
                    q.is_empty()
                        || m.name.to_ascii_lowercase().contains(&q)
                        || m.name_en
                            .as_deref()
                            .is_some_and(|e| e.to_ascii_lowercase().contains(&q))
                })
                .collect();
            let total = filtered.len();
            let page: Vec<_> = filtered
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|m| {
                    json!({
                        "index": m.index,
                        "name": m.name,
                        "name_en": m.name_en,
                        "category": m.category,
                        "vertex_count": m.vertex_offsets.len(),
                        "group_count": m.group_offsets.len(),
                        "bone_count": m.bone_offsets.len(),
                        "weight": scene.morph_weights.get(&m.index).copied().unwrap_or(0.0)
                    })
                })
                .collect();
            Ok(json!({ "total": total, "offset": offset, "count": page.len(), "morphs": page }))
        }
        "list_materials" => {
            let model = scene.require_model()?;
            let mats: Vec<_> = model
                .materials
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    json!({
                        "index": i,
                        "name": m.name,
                        "diffuse": m.diffuse.to_array(),
                        "specular": m.specular.to_array(),
                        "specularity": m.specularity,
                        "both_faces": m.both_faces,
                        "triangles": m.index_count / 3,
                        "texture": m.texture_path.as_ref().map(|p| p.display().to_string())
                    })
                })
                .collect();
            Ok(json!({ "total": mats.len(), "materials": mats }))
        }
        "set_bone_pose" => {
            let bone = args
                .get("bone")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'bone'"))?;
            let (idx, canonical) = scene.set_bone_pose(
                bone,
                opt_vec3(args, "translation")?,
                opt_vec3(args, "euler_deg")?,
                opt_vec4(args, "quaternion")?,
            )?;
            Ok(json!({ "status": "ok", "bone_index": idx, "bone_name": canonical }))
        }
        "set_morph" => {
            let morph = args
                .get("morph")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'morph'"))?;
            let weight = req_finite_f32(args, "weight")?;
            let (idx, canonical) = scene.set_morph(morph, weight)?;
            Ok(
                json!({ "status": "ok", "morph_index": idx, "morph_name": canonical, "weight": weight }),
            )
        }
        "reset_pose" => {
            scene.reset_pose();
            Ok(json!({ "status": "reset" }))
        }
        "load_vpd" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'path'"))?;
            let (matched, total) = scene.load_vpd(Path::new(path))?;
            Ok(json!({ "status": "loaded", "matched_bones": matched, "total_vpd_bones": total }))
        }
        "export_vpd" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'path'"))?;
            let count = scene.export_vpd(Path::new(path))?;
            Ok(json!({ "status": "exported", "path": path, "bones_written": count }))
        }
        "load_vmd" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'path'"))?;
            let replace = args.get("replace").and_then(Value::as_bool).unwrap_or(true);
            let (b, m, c, max_f) = scene.load_vmd(Path::new(path), replace)?;
            Ok(json!({
                "status": "loaded",
                "bone_keyframes": b,
                "morph_keyframes": m,
                "camera_keyframes": c,
                "max_frame": max_f
            }))
        }
        "export_vmd" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'path'"))?;
            let frame = args.get("frame").and_then(Value::as_u64).unwrap_or(0) as u32;
            let (b, m, c) = scene.export_vmd(Path::new(path), frame)?;
            Ok(json!({
                "status": "exported",
                "path": path,
                "bone_keyframes": b,
                "morph_keyframes": m,
                "camera_keyframes": c
            }))
        }
        "set_frame" => {
            let frame = req_finite_f32(args, "frame")?;
            let (b, m, cam) = scene.set_frame(frame)?;
            Ok(json!({
                "status": "ok",
                "frame": frame,
                "bones_updated": b,
                "morphs_updated": m,
                "camera_applied": cam
            }))
        }
        "insert_bone_keyframe" => {
            let bone = args
                .get("bone")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'bone'"))?;
            let frame = args
                .get("frame")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("missing required integer 'frame'"))?
                as u32;
            let bez = opt_bezier4(args, "bezier")?.map(|b| [b; 4]);
            let canonical = scene.insert_bone_keyframe(
                bone,
                frame,
                opt_vec3(args, "translation")?,
                opt_vec3(args, "euler_deg")?,
                opt_vec4(args, "quaternion")?,
                bez,
            )?;
            Ok(json!({
                "status": "ok",
                "bone_name": canonical,
                "frame": frame,
                "bezier": bez.unwrap_or([LINEAR_BEZIER; 4])[0]
            }))
        }
        "insert_morph_keyframe" => {
            let morph = args
                .get("morph")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'morph'"))?;
            let frame = args
                .get("frame")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("missing required integer 'frame'"))?
                as u32;
            let weight = req_finite_f32(args, "weight")?;
            let canonical = scene.insert_morph_keyframe(morph, frame, weight)?;
            Ok(json!({ "status": "ok", "morph_name": canonical, "frame": frame, "weight": weight }))
        }
        "insert_camera_keyframe" => {
            let frame = args
                .get("frame")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("missing required integer 'frame'"))?
                as u32;
            let bez = opt_bezier4(args, "bezier")?.map(|b| [b; 6]);
            scene.insert_camera_keyframe(CameraKeyframeInput {
                frame,
                target: opt_vec3(args, "target")?,
                distance: opt_finite_f32(args, "distance")?,
                yaw_deg: opt_finite_f32(args, "yaw_deg")?,
                pitch_deg: opt_finite_f32(args, "pitch_deg")?,
                fov_deg: opt_finite_f32(args, "fov_deg")?,
                bezier: bez,
            });
            Ok(json!({
                "status": "ok",
                "frame": frame,
                "camera_keyframes": scene.timeline.camera_track.len()
            }))
        }
        "delete_keyframe" => {
            let track = args
                .get("track")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'track'"))?;
            let frame = args
                .get("frame")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("missing required integer 'frame'"))?
                as u32;
            let removed = match track {
                "bone" => {
                    let bname = args
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("missing 'name' for bone track"))?;
                    let canonical = scene
                        .model
                        .as_ref()
                        .and_then(|m| m.find_bone(bname).map(|i| m.bones[i].name.clone()))
                        .unwrap_or_else(|| bname.to_string());
                    scene.timeline.delete_bone_keyframe(&canonical, frame)
                }
                "morph" => {
                    let mname = args
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("missing 'name' for morph track"))?;
                    let canonical = scene
                        .model
                        .as_ref()
                        .and_then(|m| m.find_morph(mname).map(|i| m.morphs[i].name.clone()))
                        .unwrap_or_else(|| mname.to_string());
                    scene.timeline.delete_morph_keyframe(&canonical, frame)
                }
                "camera" => scene.timeline.delete_camera_keyframe(frame),
                other => bail!("invalid track '{other}' (expected bone, morph, or camera)"),
            };
            Ok(json!({ "status": "ok", "removed": removed, "track": track, "frame": frame }))
        }
        "list_keyframes" => {
            let track_filter = args.get("track").and_then(Value::as_str);
            let name_filter = args.get("name").and_then(Value::as_str);
            let start = args.get("start_frame").and_then(Value::as_u64).unwrap_or(0) as u32;
            let end = args
                .get("end_frame")
                .and_then(Value::as_u64)
                .unwrap_or(u32::MAX as u64) as u32;
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(200)
                .clamp(1, 500) as usize;

            let resolved_bone_filter = name_filter.map(|nf| {
                scene
                    .model
                    .as_ref()
                    .and_then(|m| m.find_bone(nf).map(|i| m.bones[i].name.as_str()))
                    .unwrap_or(nf)
            });
            let resolved_morph_filter = name_filter.map(|nf| {
                scene
                    .model
                    .as_ref()
                    .and_then(|m| m.find_morph(nf).map(|i| m.morphs[i].name.as_str()))
                    .unwrap_or(nf)
            });

            let mut items = Vec::new();
            if track_filter.is_none() || track_filter == Some("bone") {
                for (bname, kfs) in &scene.timeline.bone_tracks {
                    if let (Some(raw_nf), Some(res_nf)) = (name_filter, resolved_bone_filter) {
                        if bname != res_nf && bname != raw_nf {
                            continue;
                        }
                    }
                    for kf in kfs {
                        if kf.frame >= start && kf.frame <= end && items.len() < limit {
                            items.push(json!({
                                "track": "bone",
                                "name": bname,
                                "frame": kf.frame,
                                "translation": kf.translation,
                                "rotation": kf.rotation
                            }));
                        }
                    }
                }
            }
            if track_filter.is_none() || track_filter == Some("morph") {
                for (mname, kfs) in &scene.timeline.morph_tracks {
                    if let (Some(raw_nf), Some(res_nf)) = (name_filter, resolved_morph_filter) {
                        if mname != res_nf && mname != raw_nf {
                            continue;
                        }
                    }
                    for kf in kfs {
                        if kf.frame >= start && kf.frame <= end && items.len() < limit {
                            items.push(json!({
                                "track": "morph",
                                "name": mname,
                                "frame": kf.frame,
                                "weight": kf.weight
                            }));
                        }
                    }
                }
            }
            if track_filter.is_none() || track_filter == Some("camera") {
                for cf in &scene.timeline.camera_track {
                    if cf.frame >= start && cf.frame <= end && items.len() < limit {
                        items.push(json!({
                            "track": "camera",
                            "frame": cf.frame,
                            "target": cf.target,
                            "distance": cf.distance,
                            "fov_deg": cf.fov_deg
                        }));
                    }
                }
            }
            Ok(
                json!({ "count": items.len(), "max_frame": scene.timeline.max_frame(), "keyframes": items }),
            )
        }
        "load_audio" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'path'"))?;
            let info = scene.load_audio(Path::new(path))?;
            Ok(serde_json::to_value(info)?)
        }
        "get_audio_envelope" => {
            let audio = scene
                .audio
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no audio track loaded; call load_audio first"))?;
            let total_frames = audio.total_frames_30fps();
            if total_frames == 0 {
                return Ok(json!({
                    "sample_rate": audio.sample_rate,
                    "duration_sec": 0.0,
                    "total_frames_30fps": 0,
                    "count": 0,
                    "frames": []
                }));
            }
            let last_frame = total_frames - 1;
            let start = args.get("start_frame").and_then(Value::as_u64).unwrap_or(0) as u32;
            let default_end = start.saturating_add(119).min(last_frame);
            let end = args
                .get("end_frame")
                .and_then(Value::as_u64)
                .map_or(default_end, |v| {
                    (v as u32).min(start.saturating_add(599)).min(last_frame)
                });
            let env = audio.frame_envelope(start, end);
            Ok(json!({
                "sample_rate": audio.sample_rate,
                "duration_sec": audio.duration_sec(),
                "total_frames_30fps": total_frames,
                "count": env.len(),
                "frames": env
            }))
        }
        "set_camera" => {
            if let Some(t) = opt_vec3(args, "target")? {
                scene.camera.target = t;
            }
            if let Some(d) = opt_finite_f32(args, "distance")? {
                scene.camera.distance = d.clamp(1.0, 500.0);
            }
            if let Some(y) = opt_finite_f32(args, "yaw_deg")? {
                scene.camera.yaw_deg = y;
            }
            if let Some(p) = opt_finite_f32(args, "pitch_deg")? {
                scene.camera.pitch_deg = p.clamp(-85.0, 85.0);
            }
            if let Some(f) = opt_finite_f32(args, "fov_deg")? {
                scene.camera.fov_deg = f.clamp(10.0, 120.0);
            }
            if let Some(w) = args.get("width").and_then(Value::as_u64) {
                scene.camera.width = (w as u32).clamp(64, 2048);
            }
            if let Some(h) = args.get("height").and_then(Value::as_u64) {
                scene.camera.height = (h as u32).clamp(64, 2048);
            }
            if let Some(ik) = args.get("enable_ik").and_then(Value::as_bool) {
                scene.enable_ik = ik;
            }
            Ok(json!({ "status": "ok", "camera": scene.camera, "enable_ik": scene.enable_ik }))
        }
        "render_frame" => {
            let out = args
                .get("output_path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'output_path'"))?;
            let stats = render_scene_to_png(scene, Path::new(out))?;
            Ok(serde_json::to_value(stats)?)
        }
        "render_sequence" => {
            let out_dir = args
                .get("output_dir")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing required string 'output_dir'"))?;
            let start = args
                .get("start_frame")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("missing required integer 'start_frame'"))?
                as u32;
            let end = args
                .get("end_frame")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("missing required integer 'end_frame'"))?
                as u32;
            let step = args.get("step").and_then(Value::as_u64).unwrap_or(1) as u32;
            let stats = render_sequence(scene, Path::new(out_dir), start, end, step)?;
            Ok(serde_json::to_value(stats)?)
        }
        other => bail!("unknown tool '{other}'"),
    }
}
