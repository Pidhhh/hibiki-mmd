use anyhow::{bail, Context, Result};
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

use crate::audio::{AudioInfo, AudioTrack};
use crate::formats::vmd::{load_vmd, save_vmd};
use crate::formats::vpd::{load_vpd, save_vpd, VpdBonePose, VpdFile};
use crate::model::{BoneLocalPose, MmdModel};
use crate::timeline::{BoneKeyframe, CameraKeyframe, MorphKeyframe, Timeline, LINEAR_BEZIER};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraState {
    pub target: [f32; 3],
    pub distance: f32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub fov_deg: f32,
    pub width: u32,
    pub height: u32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            target: [0.0, 10.5, 0.0],
            distance: 38.0,
            yaw_deg: 0.0,
            pitch_deg: 5.0,
            fov_deg: 35.0,
            width: 640,
            height: 640,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightState {
    pub direction: [f32; 3],
    pub color: [f32; 3],
    pub ambient: f32,
}

impl Default for LightState {
    fn default() -> Self {
        Self {
            direction: [-0.45, -0.75, 0.48],
            color: [1.0, 1.0, 1.0],
            ambient: 0.42,
        }
    }
}

pub struct Scene {
    pub model: Option<MmdModel>,
    pub bone_poses: HashMap<usize, BoneLocalPose>,
    pub morph_weights: HashMap<usize, f32>,
    pub timeline: Timeline,
    pub audio: Option<AudioTrack>,
    pub current_frame: f32,
    pub enable_ik: bool,
    pub camera: CameraState,
    pub light: LightState,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            model: None,
            bone_poses: HashMap::new(),
            morph_weights: HashMap::new(),
            timeline: Timeline::default(),
            audio: None,
            current_frame: 0.0,
            enable_ik: true,
            camera: CameraState::default(),
            light: LightState::default(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CameraKeyframeInput {
    pub frame: u32,
    pub target: Option<[f32; 3]>,
    pub distance: Option<f32>,
    pub yaw_deg: Option<f32>,
    pub pitch_deg: Option<f32>,
    pub fov_deg: Option<f32>,
    pub bezier: Option<[[u8; 4]; 6]>,
}

impl Scene {
    pub fn load_model(&mut self, path: &Path) -> Result<&MmdModel> {
        let model = MmdModel::load(path)?;
        let (min, max) = model.bounding_box();
        let center = (min + max) * 0.5;
        let height = (max.y - min.y).max(1.0);
        self.camera.target = [center.x, center.y, center.z];
        self.camera.distance = (height * 1.95).clamp(5.0, 200.0);
        self.bone_poses.clear();
        self.morph_weights.clear();
        self.timeline.clear();
        self.current_frame = 0.0;
        self.model = Some(model);
        Ok(self.model.as_ref().expect("model just set"))
    }

    pub fn require_model(&self) -> Result<&MmdModel> {
        self.model
            .as_ref()
            .context("no model is loaded; call load_model first")
    }

    pub fn reset_pose(&mut self) {
        self.bone_poses.clear();
        self.morph_weights.clear();
        self.current_frame = 0.0;
    }

    pub fn load_audio(&mut self, path: &Path) -> Result<AudioInfo> {
        let track = AudioTrack::load_wav(path)?;
        let info = track.info();
        self.audio = Some(track);
        Ok(info)
    }

    pub fn set_bone_pose(
        &mut self,
        bone_name: &str,
        translation: Option<[f32; 3]>,
        euler_deg: Option<[f32; 3]>,
        quaternion: Option<[f32; 4]>,
    ) -> Result<(usize, String)> {
        let model = self
            .model
            .as_ref()
            .context("no model is loaded; call load_model first")?;
        let idx = model
            .find_bone(bone_name)
            .with_context(|| format!("bone '{bone_name}' not found in loaded model"))?;
        let canonical_name = model.bones[idx].name.clone();

        let entry = self.bone_poses.entry(idx).or_default();
        if let Some(t) = translation {
            entry.translation = Vec3::from_array(t);
        }
        if let Some(q) = quaternion {
            let quat = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
            if quat.length_squared() < 1e-8 {
                bail!("quaternion has zero length");
            }
            entry.rotation = quat.normalize();
        } else if let Some(deg) = euler_deg {
            entry.rotation = Quat::from_euler(
                EulerRot::YXZ,
                deg[1].to_radians(),
                deg[0].to_radians(),
                deg[2].to_radians(),
            )
            .normalize();
        }
        Ok((idx, canonical_name))
    }

    pub fn set_morph(&mut self, morph_name: &str, weight: f32) -> Result<(usize, String)> {
        let model = self
            .model
            .as_ref()
            .context("no model is loaded; call load_model first")?;
        let idx = model
            .find_morph(morph_name)
            .with_context(|| format!("morph '{morph_name}' not found in loaded model"))?;
        let canonical = model.morphs[idx].name.clone();
        self.morph_weights.insert(idx, weight.clamp(0.0, 2.0));
        Ok((idx, canonical))
    }

    pub fn insert_bone_keyframe(
        &mut self,
        bone_name: &str,
        frame: u32,
        translation: Option<[f32; 3]>,
        euler_deg: Option<[f32; 3]>,
        quaternion: Option<[f32; 4]>,
        bezier: Option<[[u8; 4]; 4]>,
    ) -> Result<String> {
        let model = self
            .model
            .as_ref()
            .context("no model is loaded; call load_model first")?;
        let idx = model
            .find_bone(bone_name)
            .with_context(|| format!("bone '{bone_name}' not found in loaded model"))?;
        let canonical = model.bones[idx].name.clone();

        let current = self.bone_poses.get(&idx).cloned().unwrap_or_default();
        let trans = translation.unwrap_or_else(|| current.translation.to_array());
        let rot = if let Some(q) = quaternion {
            let quat = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
            if quat.length_squared() < 1e-8 {
                bail!("quaternion has zero length");
            }
            quat.normalize()
        } else if let Some(deg) = euler_deg {
            Quat::from_euler(
                EulerRot::YXZ,
                deg[1].to_radians(),
                deg[0].to_radians(),
                deg[2].to_radians(),
            )
            .normalize()
        } else {
            current.rotation
        };

        self.timeline.upsert_bone_keyframe(
            canonical.clone(),
            BoneKeyframe {
                frame,
                translation: trans,
                rotation: [rot.x, rot.y, rot.z, rot.w],
                bezier: bezier.unwrap_or([LINEAR_BEZIER; 4]),
            },
        );
        Ok(canonical)
    }

    pub fn insert_morph_keyframe(
        &mut self,
        morph_name: &str,
        frame: u32,
        weight: f32,
    ) -> Result<String> {
        let model = self
            .model
            .as_ref()
            .context("no model is loaded; call load_model first")?;
        let idx = model
            .find_morph(morph_name)
            .with_context(|| format!("morph '{morph_name}' not found in loaded model"))?;
        let canonical = model.morphs[idx].name.clone();
        self.timeline.upsert_morph_keyframe(
            canonical.clone(),
            MorphKeyframe {
                frame,
                weight: weight.clamp(0.0, 2.0),
            },
        );
        Ok(canonical)
    }

    pub fn insert_camera_keyframe(&mut self, input: CameraKeyframeInput) {
        let tgt = input.target.unwrap_or(self.camera.target);
        let dist = input
            .distance
            .unwrap_or(self.camera.distance)
            .clamp(1.0, 500.0);
        let yaw = input.yaw_deg.unwrap_or(self.camera.yaw_deg).to_radians();
        let pitch = input
            .pitch_deg
            .unwrap_or(self.camera.pitch_deg)
            .clamp(-85.0, 85.0)
            .to_radians();
        let fov = input
            .fov_deg
            .unwrap_or(self.camera.fov_deg)
            .clamp(10.0, 120.0);
        self.timeline.upsert_camera_keyframe(CameraKeyframe {
            frame: input.frame,
            target: tgt,
            distance: -dist, // MMD VMD stores negative distance convention
            rotation_rad: [-pitch, yaw, 0.0],
            fov_deg: fov,
            orthographic: false,
            bezier: input.bezier.unwrap_or([LINEAR_BEZIER; 6]),
        });
    }

    pub fn load_vpd(&mut self, path: &Path) -> Result<(usize, usize)> {
        let vpd = load_vpd(path)?;
        let model = self
            .model
            .as_ref()
            .context("no model is loaded; call load_model first")?;
        let total = vpd.bones.len();
        let mut matched = 0usize;
        for b in &vpd.bones {
            if let Some(idx) = model.find_bone(&b.bone_name) {
                let q = Quat::from_xyzw(
                    b.quaternion[0],
                    b.quaternion[1],
                    b.quaternion[2],
                    b.quaternion[3],
                );
                let rot = if q.length_squared() > 1e-8 {
                    q.normalize()
                } else {
                    Quat::IDENTITY
                };
                self.bone_poses.insert(
                    idx,
                    BoneLocalPose {
                        translation: Vec3::from_array(b.translation),
                        rotation: rot,
                    },
                );
                matched += 1;
            }
        }
        Ok((matched, total))
    }

    pub fn export_vpd(&self, path: &Path) -> Result<usize> {
        let model = self.require_model()?;
        let mut indices: Vec<usize> = self.bone_poses.keys().copied().collect();
        indices.sort_unstable();
        let mut bones = Vec::with_capacity(indices.len());
        for idx in indices {
            if let (Some(b), Some(pose)) = (model.bones.get(idx), self.bone_poses.get(&idx)) {
                bones.push(VpdBonePose {
                    bone_name: b.name.clone(),
                    translation: pose.translation.to_array(),
                    quaternion: [
                        pose.rotation.x,
                        pose.rotation.y,
                        pose.rotation.z,
                        pose.rotation.w,
                    ],
                });
            }
        }
        let count = bones.len();
        let parent_model = model
            .source_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("model.pmd")
            .to_string();
        save_vpd(
            path,
            &VpdFile {
                parent_model,
                bones,
            },
        )?;
        Ok(count)
    }

    pub fn load_vmd(&mut self, path: &Path, replace: bool) -> Result<(usize, usize, usize, u32)> {
        let vmd = load_vmd(path)?;
        self.timeline.import_vmd(&vmd, replace);
        let b = self.timeline.total_bone_keyframes();
        let m = self.timeline.total_morph_keyframes();
        let c = self.timeline.camera_track.len();
        let max_f = self.timeline.max_frame();
        if self.model.is_some() {
            self.set_frame(0.0)?;
        }
        Ok((b, m, c, max_f))
    }

    /// Evaluate the timeline at `frame`, clearing stale overrides from bones/morphs not in the timeline.
    pub fn set_frame(&mut self, frame: f32) -> Result<(usize, usize, bool)> {
        self.current_frame = frame.max(0.0);
        if self.timeline.is_empty() {
            return Ok((0, 0, false));
        }

        let eval = self.timeline.evaluate(self.current_frame);

        let mut updated_bones = 0usize;
        let mut updated_morphs = 0usize;
        if let Some(model) = self.model.as_ref() {
            self.bone_poses.clear();
            for (name, pose) in eval.bones {
                if let Some(idx) = model.find_bone(&name) {
                    self.bone_poses.insert(idx, pose);
                    updated_bones += 1;
                }
            }
            self.morph_weights.clear();
            for (name, weight) in eval.morphs {
                if let Some(idx) = model.find_morph(&name) {
                    self.morph_weights.insert(idx, weight);
                    updated_morphs += 1;
                }
            }
        }

        let mut camera_applied = false;
        if let Some(cam) = eval.camera {
            self.camera.target = cam.target;
            self.camera.distance = cam.distance;
            self.camera.yaw_deg = cam.yaw_deg;
            self.camera.pitch_deg = cam.pitch_deg;
            self.camera.fov_deg = cam.fov_deg;
            camera_applied = true;
        }

        Ok((updated_bones, updated_morphs, camera_applied))
    }

    /// Export full multi-keyframe timeline to VMD (or current pose snapshot at `snapshot_frame` if timeline is empty).
    pub fn export_vmd(&self, path: &Path, snapshot_frame: u32) -> Result<(usize, usize, usize)> {
        let model = self.require_model()?;
        let vmd = if !self.timeline.is_empty() {
            self.timeline.to_vmd(&model.name)
        } else {
            let mut snap = Timeline::default();
            for (&idx, pose) in &self.bone_poses {
                if let Some(b) = model.bones.get(idx) {
                    snap.upsert_bone_keyframe(
                        b.name.clone(),
                        BoneKeyframe {
                            frame: snapshot_frame,
                            translation: pose.translation.to_array(),
                            rotation: [
                                pose.rotation.x,
                                pose.rotation.y,
                                pose.rotation.z,
                                pose.rotation.w,
                            ],
                            bezier: [LINEAR_BEZIER; 4],
                        },
                    );
                }
            }
            for (&idx, &weight) in &self.morph_weights {
                if let Some(m) = model.morphs.get(idx) {
                    snap.upsert_morph_keyframe(
                        m.name.clone(),
                        MorphKeyframe {
                            frame: snapshot_frame,
                            weight,
                        },
                    );
                }
            }
            snap.to_vmd(&model.name)
        };

        let counts = (
            vmd.bone_frames.len(),
            vmd.morph_frames.len(),
            vmd.camera_frames.len(),
        );
        save_vmd(path, &vmd)?;
        Ok(counts)
    }
}
