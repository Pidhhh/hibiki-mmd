use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

use super::{encode_sjis_fixed, BinReader};

const MAX_KEYFRAMES: usize = 2_000_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmdBoneKeyframe {
    pub bone_name: String,
    pub frame: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 4],     // [x, y, z, w]
    pub interpolation: Vec<u8>, // 64 bytes
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmdMorphKeyframe {
    pub morph_name: String,
    pub frame: u32,
    pub weight: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmdCameraKeyframe {
    pub frame: u32,
    pub distance: f32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],     // Euler radians
    pub interpolation: Vec<u8>, // 24 bytes
    pub fov_deg: u32,
    pub orthographic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmdFile {
    pub model_name: String,
    pub bone_frames: Vec<VmdBoneKeyframe>,
    pub morph_frames: Vec<VmdMorphKeyframe>,
    pub camera_frames: Vec<VmdCameraKeyframe>,
}

/// Evaluate an MMD cubic Bezier easing curve defined by control points (x1, y1), (x2, y2) in 0..=127.
pub fn eval_mmd_bezier(t: f32, x1_byte: u8, y1_byte: u8, x2_byte: u8, y2_byte: u8) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let x1 = (x1_byte.min(127) as f32) / 127.0;
    let y1 = (y1_byte.min(127) as f32) / 127.0;
    let x2 = (x2_byte.min(127) as f32) / 127.0;
    let y2 = (y2_byte.min(127) as f32) / 127.0;

    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    let mut u = t;
    for _ in 0..16 {
        u = 0.5 * (lo + hi);
        let inv = 1.0 - u;
        let x = 3.0 * inv * inv * u * x1 + 3.0 * inv * u * u * x2 + u * u * u;
        if x < t {
            lo = u;
        } else {
            hi = u;
        }
    }
    let inv = 1.0 - u;
    3.0 * inv * inv * u * y1 + 3.0 * inv * u * u * y2 + u * u * u
}

/// Pack four channels `[X, Y, Z, Rot]` of `[x1, y1, x2, y2]` into a 64-byte MMD bone interpolation block.
///
/// MMD reads channel `c` from `buf[c * 16 + {0, 4, 8, 12}]`, so rows 1..4 are left-shifted views of row 0.
pub fn pack_bone_bezier(channels: [[u8; 4]; 4]) -> Vec<u8> {
    let mut row0 = [0u8; 16];
    for c in 0..4 {
        row0[c] = channels[c][0].min(127);
        row0[4 + c] = channels[c][1].min(127);
        row0[8 + c] = channels[c][2].min(127);
        row0[12 + c] = channels[c][3].min(127);
    }
    let mut buf = vec![0u8; 64];
    for r in 0..4 {
        for i in 0..16 {
            buf[r * 16 + i] = if r + i < 16 { row0[r + i] } else { 0 };
        }
    }
    buf
}

/// Extract four channels `[X, Y, Z, Rot]` of `[x1, y1, x2, y2]` from a 64-byte MMD bone interpolation block.
pub fn unpack_bone_bezier(interp: &[u8]) -> [[u8; 4]; 4] {
    if interp.len() < 16 {
        return [[20, 20, 107, 107]; 4];
    }
    let mut out = [[20, 20, 107, 107]; 4];
    for c in 0..4 {
        let mut ch = [
            interp[c].min(127),
            interp[4 + c].min(127),
            interp[8 + c].min(127),
            interp[12 + c].min(127),
        ];
        if c > 0 && ch == [0, 0, 0, 0] && interp.len() >= 64 {
            let base = c * 16;
            if interp[base + 8] != 0 || interp[base + 12] != 0 {
                ch = [
                    interp[base].min(127),
                    interp[base + 4].min(127),
                    interp[base + 8].min(127),
                    interp[base + 12].min(127),
                ];
            }
        }
        out[c] = ch;
    }
    out
}

/// Pack six camera channels `[X, Y, Z, Rot, Dist, Fov]` of `[x1, y1, x2, y2]` into a 24-byte VMD camera interpolation block.
pub fn pack_camera_bezier(channels: [[u8; 4]; 6]) -> Vec<u8> {
    let mut buf = vec![0u8; 24];
    for (c, ch) in channels.iter().enumerate() {
        let base = c * 4;
        // VMD camera stores [x1, x2, y1, y2] per channel
        buf[base] = ch[0].min(127);
        buf[base + 1] = ch[2].min(127);
        buf[base + 2] = ch[1].min(127);
        buf[base + 3] = ch[3].min(127);
    }
    buf
}

/// Unpack six camera channels `[X, Y, Z, Rot, Dist, Fov]` into `[x1, y1, x2, y2]`.
pub fn unpack_camera_bezier(interp: &[u8]) -> [[u8; 4]; 6] {
    if interp.len() < 24 {
        return [[20, 20, 107, 107]; 6];
    }
    let mut out = [[20, 20, 107, 107]; 6];
    for (c, slot) in out.iter_mut().enumerate() {
        let base = c * 4;
        *slot = [
            interp[base].min(127),
            interp[base + 2].min(127),
            interp[base + 1].min(127),
            interp[base + 3].min(127),
        ];
    }
    out
}

pub fn load_vmd(path: &Path) -> Result<VmdFile> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read VMD file {}", path.display()))?;
    parse_vmd(&bytes).with_context(|| format!("failed to parse VMD file {}", path.display()))
}

pub fn parse_vmd(data: &[u8]) -> Result<VmdFile> {
    let mut r = BinReader::new(data);
    let sig = r.read_sjis_fixed(30)?;
    if !sig.starts_with("Vocaloid Motion Data 0002") {
        bail!("unsupported VMD header '{sig}'");
    }
    let model_name = r.read_sjis_fixed(20)?;

    let bone_count = r.read_u32()? as usize;
    if bone_count > MAX_KEYFRAMES {
        bail!("VMD bone keyframe count {bone_count} exceeds bound");
    }
    let mut bone_frames = Vec::with_capacity(bone_count);
    for _ in 0..bone_count {
        let bone_name = r.read_sjis_fixed(15)?;
        let frame = r.read_u32()?;
        let position = r.read_vec3()?;
        let rotation = r.read_vec4()?;
        let interpolation = r.read_bytes(64)?.to_vec();
        bone_frames.push(VmdBoneKeyframe {
            bone_name,
            frame,
            position,
            rotation,
            interpolation,
        });
    }

    let mut morph_frames = Vec::new();
    if r.remaining() >= 4 {
        let morph_count = r.read_u32()? as usize;
        if morph_count > MAX_KEYFRAMES {
            bail!("VMD morph keyframe count {morph_count} exceeds bound");
        }
        morph_frames.reserve(morph_count);
        for _ in 0..morph_count {
            let morph_name = r.read_sjis_fixed(15)?;
            let frame = r.read_u32()?;
            let weight = r.read_f32()?;
            morph_frames.push(VmdMorphKeyframe {
                morph_name,
                frame,
                weight,
            });
        }
    }

    let mut camera_frames = Vec::new();
    if r.remaining() >= 4 {
        let cam_count = r.read_u32()? as usize;
        if cam_count > MAX_KEYFRAMES {
            bail!("VMD camera keyframe count {cam_count} exceeds bound");
        }
        camera_frames.reserve(cam_count);
        for _ in 0..cam_count {
            let frame = r.read_u32()?;
            let distance = r.read_f32()?;
            let position = r.read_vec3()?;
            let rotation = r.read_vec3()?;
            let interpolation = r.read_bytes(24)?.to_vec();
            let fov_deg = r.read_u32()?;
            let orthographic = r.read_u8()? != 0;
            camera_frames.push(VmdCameraKeyframe {
                frame,
                distance,
                position,
                rotation,
                interpolation,
                fov_deg,
                orthographic,
            });
        }
    }

    Ok(VmdFile {
        model_name,
        bone_frames,
        morph_frames,
        camera_frames,
    })
}

pub fn save_vmd(path: &Path, vmd: &VmdFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut buf = Vec::new();
    buf.extend_from_slice(&encode_sjis_fixed("Vocaloid Motion Data 0002", 30));
    buf.extend_from_slice(&encode_sjis_fixed(&vmd.model_name, 20));

    buf.extend_from_slice(&(vmd.bone_frames.len() as u32).to_le_bytes());
    for kf in &vmd.bone_frames {
        buf.extend_from_slice(&encode_sjis_fixed(&kf.bone_name, 15));
        buf.extend_from_slice(&kf.frame.to_le_bytes());
        for v in kf.position {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        for v in kf.rotation {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        let mut interp = [0u8; 64];
        let copy_len = kf.interpolation.len().min(64);
        interp[..copy_len].copy_from_slice(&kf.interpolation[..copy_len]);
        buf.extend_from_slice(&interp);
    }

    buf.extend_from_slice(&(vmd.morph_frames.len() as u32).to_le_bytes());
    for mf in &vmd.morph_frames {
        buf.extend_from_slice(&encode_sjis_fixed(&mf.morph_name, 15));
        buf.extend_from_slice(&mf.frame.to_le_bytes());
        buf.extend_from_slice(&mf.weight.to_le_bytes());
    }

    buf.extend_from_slice(&(vmd.camera_frames.len() as u32).to_le_bytes());
    for cf in &vmd.camera_frames {
        buf.extend_from_slice(&cf.frame.to_le_bytes());
        buf.extend_from_slice(&cf.distance.to_le_bytes());
        for v in cf.position {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        for v in cf.rotation {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        let mut interp = [0u8; 24];
        let copy_len = cf.interpolation.len().min(24);
        interp[..copy_len].copy_from_slice(&cf.interpolation[..copy_len]);
        buf.extend_from_slice(&interp);
        buf.extend_from_slice(&cf.fov_deg.to_le_bytes());
        buf.push(u8::from(cf.orthographic));
    }

    // Light (0), Self-Shadow (0), IK (0) counts
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    std::fs::write(path, &buf)
        .with_context(|| format!("failed to write VMD file {}", path.display()))
}
