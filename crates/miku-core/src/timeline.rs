//! Editable multi-keyframe animation timeline (30 fps MMD standard).
//!
//! Stores sorted bone, morph, and camera keyframes with MMD cubic Bezier curves,
//! supports VMD import/export, and evaluates deterministic poses at fractional frames.

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::formats::vmd::{
    eval_mmd_bezier, pack_bone_bezier, pack_camera_bezier, unpack_bone_bezier,
    unpack_camera_bezier, VmdBoneKeyframe, VmdCameraKeyframe, VmdFile, VmdMorphKeyframe,
};
use crate::model::BoneLocalPose;

pub const LINEAR_BEZIER: [u8; 4] = [20, 20, 107, 107];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoneKeyframe {
    pub frame: u32,
    pub translation: [f32; 3],
    pub rotation: [f32; 4], // [x, y, z, w]
    /// Four channels [X, Y, Z, Rot], each `[x1, y1, x2, y2]` in 0..=127.
    pub bezier: [[u8; 4]; 4],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MorphKeyframe {
    pub frame: u32,
    pub weight: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraKeyframe {
    pub frame: u32,
    pub target: [f32; 3],
    pub distance: f32,
    pub rotation_rad: [f32; 3],
    pub fov_deg: f32,
    pub orthographic: bool,
    /// Six channels [X, Y, Z, Rot, Dist, Fov], each `[x1, y1, x2, y2]` in 0..=127.
    pub bezier: [[u8; 4]; 6],
}

#[derive(Debug, Clone)]
pub struct EvaluatedCamera {
    pub target: [f32; 3],
    pub distance: f32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub fov_deg: f32,
}

#[derive(Debug, Clone, Default)]
pub struct EvaluatedTimeline {
    pub bones: BTreeMap<String, BoneLocalPose>,
    pub morphs: BTreeMap<String, f32>,
    pub camera: Option<EvaluatedCamera>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Timeline {
    /// Keyed by canonical bone name -> sorted keyframes by `frame` (unique per frame).
    pub bone_tracks: BTreeMap<String, Vec<BoneKeyframe>>,
    /// Keyed by canonical morph name -> sorted keyframes by `frame` (unique per frame).
    pub morph_tracks: BTreeMap<String, Vec<MorphKeyframe>>,
    /// Sorted camera keyframes by `frame` (unique per frame).
    pub camera_track: Vec<CameraKeyframe>,
}

impl Timeline {
    pub fn clear(&mut self) {
        self.bone_tracks.clear();
        self.morph_tracks.clear();
        self.camera_track.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.bone_tracks.is_empty() && self.morph_tracks.is_empty() && self.camera_track.is_empty()
    }

    pub fn total_bone_keyframes(&self) -> usize {
        self.bone_tracks.values().map(Vec::len).sum()
    }

    pub fn total_morph_keyframes(&self) -> usize {
        self.morph_tracks.values().map(Vec::len).sum()
    }

    pub fn max_frame(&self) -> u32 {
        let b = self
            .bone_tracks
            .values()
            .filter_map(|v| v.last().map(|k| k.frame))
            .max()
            .unwrap_or(0);
        let m = self
            .morph_tracks
            .values()
            .filter_map(|v| v.last().map(|k| k.frame))
            .max()
            .unwrap_or(0);
        let c = self.camera_track.last().map_or(0, |k| k.frame);
        b.max(m).max(c)
    }

    pub fn upsert_bone_keyframe(&mut self, bone_name: String, kf: BoneKeyframe) {
        let track = self.bone_tracks.entry(bone_name).or_default();
        match track.binary_search_by_key(&kf.frame, |k| k.frame) {
            Ok(idx) => track[idx] = kf,
            Err(idx) => track.insert(idx, kf),
        }
    }

    pub fn delete_bone_keyframe(&mut self, bone_name: &str, frame: u32) -> bool {
        if let Some(track) = self.bone_tracks.get_mut(bone_name) {
            if let Ok(idx) = track.binary_search_by_key(&frame, |k| k.frame) {
                track.remove(idx);
                if track.is_empty() {
                    self.bone_tracks.remove(bone_name);
                }
                return true;
            }
        }
        false
    }

    pub fn upsert_morph_keyframe(&mut self, morph_name: String, kf: MorphKeyframe) {
        let track = self.morph_tracks.entry(morph_name).or_default();
        match track.binary_search_by_key(&kf.frame, |k| k.frame) {
            Ok(idx) => track[idx] = kf,
            Err(idx) => track.insert(idx, kf),
        }
    }

    pub fn delete_morph_keyframe(&mut self, morph_name: &str, frame: u32) -> bool {
        if let Some(track) = self.morph_tracks.get_mut(morph_name) {
            if let Ok(idx) = track.binary_search_by_key(&frame, |k| k.frame) {
                track.remove(idx);
                if track.is_empty() {
                    self.morph_tracks.remove(morph_name);
                }
                return true;
            }
        }
        false
    }

    pub fn upsert_camera_keyframe(&mut self, kf: CameraKeyframe) {
        match self
            .camera_track
            .binary_search_by_key(&kf.frame, |k| k.frame)
        {
            Ok(idx) => self.camera_track[idx] = kf,
            Err(idx) => self.camera_track.insert(idx, kf),
        }
    }

    pub fn delete_camera_keyframe(&mut self, frame: u32) -> bool {
        if let Ok(idx) = self.camera_track.binary_search_by_key(&frame, |k| k.frame) {
            self.camera_track.remove(idx);
            return true;
        }
        false
    }

    pub fn import_vmd(&mut self, vmd: &VmdFile, replace: bool) {
        if replace {
            self.clear();
        }
        for kf in &vmd.bone_frames {
            self.upsert_bone_keyframe(
                kf.bone_name.clone(),
                BoneKeyframe {
                    frame: kf.frame,
                    translation: kf.position,
                    rotation: kf.rotation,
                    bezier: unpack_bone_bezier(&kf.interpolation),
                },
            );
        }
        for mf in &vmd.morph_frames {
            self.upsert_morph_keyframe(
                mf.morph_name.clone(),
                MorphKeyframe {
                    frame: mf.frame,
                    weight: mf.weight,
                },
            );
        }
        for cf in &vmd.camera_frames {
            self.upsert_camera_keyframe(CameraKeyframe {
                frame: cf.frame,
                target: cf.position,
                distance: cf.distance,
                rotation_rad: cf.rotation,
                fov_deg: cf.fov_deg as f32,
                orthographic: cf.orthographic,
                bezier: unpack_camera_bezier(&cf.interpolation),
            });
        }
    }

    pub fn to_vmd(&self, model_name: &str) -> VmdFile {
        let mut bone_frames = Vec::with_capacity(self.total_bone_keyframes());
        for (bone_name, kfs) in &self.bone_tracks {
            for kf in kfs {
                bone_frames.push(VmdBoneKeyframe {
                    bone_name: bone_name.clone(),
                    frame: kf.frame,
                    position: kf.translation,
                    rotation: kf.rotation,
                    interpolation: pack_bone_bezier(kf.bezier),
                });
            }
        }
        let mut morph_frames = Vec::with_capacity(self.total_morph_keyframes());
        for (morph_name, kfs) in &self.morph_tracks {
            for mf in kfs {
                morph_frames.push(VmdMorphKeyframe {
                    morph_name: morph_name.clone(),
                    frame: mf.frame,
                    weight: mf.weight,
                });
            }
        }
        let camera_frames: Vec<VmdCameraKeyframe> = self
            .camera_track
            .iter()
            .map(|cf| VmdCameraKeyframe {
                frame: cf.frame,
                distance: cf.distance,
                position: cf.target,
                rotation: cf.rotation_rad,
                interpolation: pack_camera_bezier(cf.bezier),
                fov_deg: cf.fov_deg.round().clamp(1.0, 179.0) as u32,
                orthographic: cf.orthographic,
            })
            .collect();

        VmdFile {
            model_name: model_name.to_string(),
            bone_frames,
            morph_frames,
            camera_frames,
        }
    }

    pub fn evaluate(&self, frame: f32) -> EvaluatedTimeline {
        let frame = frame.max(0.0);
        let mut out = EvaluatedTimeline::default();

        for (bone_name, kfs) in &self.bone_tracks {
            if !kfs.is_empty() {
                out.bones
                    .insert(bone_name.clone(), eval_bone_track(kfs, frame));
            }
        }
        for (morph_name, kfs) in &self.morph_tracks {
            if !kfs.is_empty() {
                out.morphs
                    .insert(morph_name.clone(), eval_morph_track(kfs, frame));
            }
        }
        if !self.camera_track.is_empty() {
            out.camera = Some(eval_camera_track(&self.camera_track, frame));
        }
        out
    }
}

fn norm_quat(q: [f32; 4]) -> Quat {
    let raw = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn eval_bone_track(kfs: &[BoneKeyframe], frame: f32) -> BoneLocalPose {
    if frame <= kfs[0].frame as f32 || kfs.len() == 1 {
        let k = &kfs[0];
        return BoneLocalPose {
            translation: Vec3::from_array(k.translation),
            rotation: norm_quat(k.rotation),
        };
    }
    let last = &kfs[kfs.len() - 1];
    if frame >= last.frame as f32 {
        return BoneLocalPose {
            translation: Vec3::from_array(last.translation),
            rotation: norm_quat(last.rotation),
        };
    }
    let idx = kfs
        .partition_point(|k| (k.frame as f32) <= frame)
        .saturating_sub(1);
    let a = &kfs[idx];
    let b = &kfs[idx + 1];
    let span = b.frame.saturating_sub(a.frame).max(1) as f32;
    let t = ((frame - a.frame as f32) / span).clamp(0.0, 1.0);

    let bx = eval_mmd_bezier(
        t,
        b.bezier[0][0],
        b.bezier[0][1],
        b.bezier[0][2],
        b.bezier[0][3],
    );
    let by = eval_mmd_bezier(
        t,
        b.bezier[1][0],
        b.bezier[1][1],
        b.bezier[1][2],
        b.bezier[1][3],
    );
    let bz = eval_mmd_bezier(
        t,
        b.bezier[2][0],
        b.bezier[2][1],
        b.bezier[2][2],
        b.bezier[2][3],
    );
    let br = eval_mmd_bezier(
        t,
        b.bezier[3][0],
        b.bezier[3][1],
        b.bezier[3][2],
        b.bezier[3][3],
    );

    let pa = Vec3::from_array(a.translation);
    let pb = Vec3::from_array(b.translation);
    let translation = Vec3::new(
        pa.x + (pb.x - pa.x) * bx,
        pa.y + (pb.y - pa.y) * by,
        pa.z + (pb.z - pa.z) * bz,
    );
    let qa = norm_quat(a.rotation);
    let qb = norm_quat(b.rotation);
    BoneLocalPose {
        translation,
        rotation: qa.slerp(qb, br).normalize(),
    }
}

fn eval_morph_track(kfs: &[MorphKeyframe], frame: f32) -> f32 {
    if frame <= kfs[0].frame as f32 || kfs.len() == 1 {
        return kfs[0].weight;
    }
    let last = &kfs[kfs.len() - 1];
    if frame >= last.frame as f32 {
        return last.weight;
    }
    let idx = kfs
        .partition_point(|k| (k.frame as f32) <= frame)
        .saturating_sub(1);
    let a = &kfs[idx];
    let b = &kfs[idx + 1];
    let span = b.frame.saturating_sub(a.frame).max(1) as f32;
    let t = ((frame - a.frame as f32) / span).clamp(0.0, 1.0);
    a.weight + (b.weight - a.weight) * t
}

fn eval_camera_track(kfs: &[CameraKeyframe], frame: f32) -> EvaluatedCamera {
    let to_eval = |c: &CameraKeyframe| EvaluatedCamera {
        target: c.target,
        distance: c.distance.abs().clamp(1.0, 500.0),
        yaw_deg: c.rotation_rad[1].to_degrees(),
        pitch_deg: (-c.rotation_rad[0]).to_degrees().clamp(-85.0, 85.0),
        fov_deg: c.fov_deg.clamp(10.0, 120.0),
    };
    if frame <= kfs[0].frame as f32 || kfs.len() == 1 {
        return to_eval(&kfs[0]);
    }
    let last = &kfs[kfs.len() - 1];
    if frame >= last.frame as f32 {
        return to_eval(last);
    }
    let idx = kfs
        .partition_point(|k| (k.frame as f32) <= frame)
        .saturating_sub(1);
    let a = &kfs[idx];
    let b = &kfs[idx + 1];
    // MMD convention: adjacent frames (span == 1) cut immediately without blending
    let span_u = b.frame.saturating_sub(a.frame);
    if span_u <= 1 {
        return to_eval(a);
    }
    let t = ((frame - a.frame as f32) / span_u as f32).clamp(0.0, 1.0);
    let bx = eval_mmd_bezier(
        t,
        b.bezier[0][0],
        b.bezier[0][1],
        b.bezier[0][2],
        b.bezier[0][3],
    );
    let by = eval_mmd_bezier(
        t,
        b.bezier[1][0],
        b.bezier[1][1],
        b.bezier[1][2],
        b.bezier[1][3],
    );
    let bz = eval_mmd_bezier(
        t,
        b.bezier[2][0],
        b.bezier[2][1],
        b.bezier[2][2],
        b.bezier[2][3],
    );
    let br = eval_mmd_bezier(
        t,
        b.bezier[3][0],
        b.bezier[3][1],
        b.bezier[3][2],
        b.bezier[3][3],
    );
    let bd = eval_mmd_bezier(
        t,
        b.bezier[4][0],
        b.bezier[4][1],
        b.bezier[4][2],
        b.bezier[4][3],
    );
    let bf = eval_mmd_bezier(
        t,
        b.bezier[5][0],
        b.bezier[5][1],
        b.bezier[5][2],
        b.bezier[5][3],
    );

    let target = [
        a.target[0] + (b.target[0] - a.target[0]) * bx,
        a.target[1] + (b.target[1] - a.target[1]) * by,
        a.target[2] + (b.target[2] - a.target[2]) * bz,
    ];
    let distance =
        (a.distance.abs() + (b.distance.abs() - a.distance.abs()) * bd).clamp(1.0, 500.0);
    let rx = a.rotation_rad[0] + (b.rotation_rad[0] - a.rotation_rad[0]) * br;
    let ry = a.rotation_rad[1] + (b.rotation_rad[1] - a.rotation_rad[1]) * br;
    let fov = (a.fov_deg + (b.fov_deg - a.fov_deg) * bf).clamp(10.0, 120.0);

    EvaluatedCamera {
        target,
        distance,
        yaw_deg: ry.to_degrees(),
        pitch_deg: (-rx).to_degrees().clamp(-85.0, 85.0),
        fov_deg: fov,
    }
}
