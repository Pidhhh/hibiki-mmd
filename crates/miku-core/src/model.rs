#![allow(dead_code)]
//! Unified MMD model representation (normalized from PMD v1.0 or PMX 2.0/2.1).
//!
//! Coordinate system (matching MMD / Direct3D9 verified via REA):
//! - Left-handed, Y-up: +X right (viewer's right when facing -Z), +Y up, +Z into screen (model faces -Z).
//! - Units: MMD units (~1 unit ≈ 8 cm; Hatsune Miku stands ~19.5 units tall).
//! - Angles: Radians internally; MCP/CLI interfaces expose degrees where named `_deg`.

use anyhow::{bail, Result};
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::formats::pmd::{load_pmd, PmdFile};
use crate::formats::pmx::{load_pmx, PmxFile};

#[derive(Debug, Clone)]
pub struct ModelVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub bones: [i32; 4],
    pub weights: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct ModelMaterial {
    pub name: String,
    pub diffuse: Vec4,
    pub specular: Vec3,
    pub specularity: f32,
    pub ambient: Vec3,
    pub both_faces: bool,
    pub index_start: usize,
    pub index_count: usize,
    pub texture_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ModelBone {
    pub index: usize,
    pub name: String,
    pub name_en: Option<String>,
    pub parent: Option<usize>,
    pub rest_pos: Vec3,
    pub append_parent: Option<usize>,
    pub append_rate: f32,
    pub append_rotate: bool,
    pub append_translate: bool,
    /// True only when this bone is an actual IK effector bone.
    pub is_ik: bool,
}

#[derive(Debug, Clone)]
pub struct ModelIkLink {
    pub bone_index: usize,
    pub has_limit: bool,
    pub limit_min: Vec3,
    pub limit_max: Vec3,
}

#[derive(Debug, Clone)]
pub struct ModelIkChain {
    pub ik_bone: usize,
    pub target_bone: usize,
    pub iterations: usize,
    pub angle_limit_rad: f32,
    pub links: Vec<ModelIkLink>,
}

#[derive(Debug, Clone)]
pub struct ModelBoneMorphOffset {
    pub bone_index: usize,
    pub translation: Vec3,
    pub rotation: Quat,
}

#[derive(Debug, Clone)]
pub struct ModelMorph {
    pub index: usize,
    pub name: String,
    pub name_en: Option<String>,
    pub category: u8,
    pub vertex_offsets: Vec<(u32, Vec3)>,
    pub group_offsets: Vec<(usize, f32)>,
    pub bone_offsets: Vec<ModelBoneMorphOffset>,
}

#[derive(Debug, Clone)]
pub struct BoneLocalPose {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Default for BoneLocalPose {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MmdModel {
    pub source_path: PathBuf,
    pub format: String,
    pub name: String,
    pub name_en: Option<String>,
    pub comment: String,
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
    pub materials: Vec<ModelMaterial>,
    pub bones: Vec<ModelBone>,
    pub ik_chains: Vec<ModelIkChain>,
    pub morphs: Vec<ModelMorph>,
    pub textures: HashMap<PathBuf, RgbaImage>,
    /// Topological bone evaluation order (parents strictly before children, even on out-of-order PMX rigs).
    bone_eval_order: Vec<usize>,
    bone_by_name: HashMap<String, usize>,
    morph_by_name: HashMap<String, usize>,
}

impl MmdModel {
    pub fn load(path: &Path) -> Result<Self> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut model = match ext.as_str() {
            "pmd" => Self::from_pmd(path, load_pmd(path)?),
            "pmx" => Self::from_pmx(path, load_pmx(path)?),
            other => bail!("unsupported model extension '.{other}' (expected .pmd or .pmx)"),
        };
        model.load_textures();
        Ok(model)
    }

    pub fn from_pmd(source_path: &Path, pmd: PmdFile) -> Self {
        let base_dir = source_path.parent().unwrap_or_else(|| Path::new("."));

        let vertices: Vec<ModelVertex> = pmd
            .vertices
            .into_iter()
            .map(|v| {
                let w0 = (v.bone_weight as f32 / 100.0).clamp(0.0, 1.0);
                ModelVertex {
                    pos: Vec3::from_array(v.pos),
                    normal: Vec3::from_array(v.normal).normalize_or_zero(),
                    uv: Vec2::from_array(v.uv),
                    bones: [v.bone_num[0] as i32, v.bone_num[1] as i32, -1, -1],
                    weights: [w0, 1.0 - w0, 0.0, 0.0],
                }
            })
            .collect();

        let indices: Vec<u32> = pmd.indices.into_iter().map(u32::from).collect();

        let mut materials = Vec::with_capacity(pmd.materials.len());
        let mut cursor = 0usize;
        for (i, m) in pmd.materials.into_iter().enumerate() {
            let count = m.face_vert_count as usize;
            let texture_path = m
                .texture_file_name
                .split('*')
                .map(str::trim)
                .find(|part| {
                    let lower = part.to_ascii_lowercase();
                    !part.is_empty() && !lower.ends_with(".sph") && !lower.ends_with(".spa")
                })
                .map(|rel| base_dir.join(rel.replace('\\', "/")));
            materials.push(ModelMaterial {
                name: format!("Material_{i}"),
                diffuse: Vec4::from_array(m.diffuse),
                specular: Vec3::from_array(m.specular),
                specularity: m.specularity,
                ambient: Vec3::from_array(m.ambient),
                // PMD convention: alpha < 1.0 materials are rendered double-sided
                both_faces: m.diffuse[3] < 0.999,
                index_start: cursor,
                index_count: count,
                texture_path,
            });
            cursor = cursor.saturating_add(count);
        }

        // Only actual IK effector bones (not PMD bone_type == 4 IK-influenced child links)
        let ik_bones: HashSet<usize> = pmd.iks.iter().map(|ik| ik.bone_index).collect();

        let bones: Vec<ModelBone> = pmd
            .bones
            .into_iter()
            .enumerate()
            .map(|(index, b)| ModelBone {
                index,
                name: b.name,
                name_en: b.name_en,
                parent: b.parent_index,
                rest_pos: Vec3::from_array(b.head_pos),
                append_parent: None,
                append_rate: 0.0,
                append_rotate: false,
                append_translate: false,
                is_ik: ik_bones.contains(&index) || b.bone_type == 2,
            })
            .collect();

        let ik_chains: Vec<ModelIkChain> = pmd
            .iks
            .into_iter()
            .map(|ik| {
                let links = ik
                    .child_bones
                    .into_iter()
                    .map(|bi| {
                        let is_knee = bones.get(bi).is_some_and(|b| b.name.contains("ひざ"));
                        ModelIkLink {
                            bone_index: bi,
                            has_limit: is_knee,
                            limit_min: if is_knee {
                                Vec3::new(-std::f32::consts::PI, 0.0, 0.0)
                            } else {
                                Vec3::ZERO
                            },
                            limit_max: if is_knee {
                                Vec3::new(-0.0087, 0.0, 0.0)
                            } else {
                                Vec3::ZERO
                            },
                        }
                    })
                    .collect();
                ModelIkChain {
                    ik_bone: ik.bone_index,
                    target_bone: ik.target_index,
                    iterations: ik.iterations.clamp(1, 64) as usize,
                    angle_limit_rad: ik.control_weight * std::f32::consts::PI,
                    links,
                }
            })
            .collect();

        let mut morphs = Vec::new();
        let base_indices: Vec<u32> = pmd
            .morphs
            .first()
            .filter(|m| m.skin_type == 0)
            .map(|base| base.vertices.iter().map(|v| v.index).collect())
            .unwrap_or_default();

        for (i, m) in pmd.morphs.into_iter().enumerate() {
            if i == 0 && m.skin_type == 0 {
                continue;
            }
            let mut offsets = Vec::with_capacity(m.vertices.len());
            for mv in m.vertices {
                let actual_idx = if !base_indices.is_empty() {
                    base_indices
                        .get(mv.index as usize)
                        .copied()
                        .unwrap_or(mv.index)
                } else {
                    mv.index
                };
                offsets.push((actual_idx, Vec3::from_array(mv.offset)));
            }
            morphs.push(ModelMorph {
                index: morphs.len(),
                name: m.name,
                name_en: m.name_en,
                category: m.skin_type,
                vertex_offsets: offsets,
                group_offsets: Vec::new(),
                bone_offsets: Vec::new(),
            });
        }

        let mut model = Self {
            source_path: source_path.to_path_buf(),
            format: format!("PMD {:.1}", pmd.version),
            name: pmd.name,
            name_en: pmd.name_en,
            comment: pmd.comment,
            vertices,
            indices,
            materials,
            bones,
            ik_chains,
            morphs,
            textures: HashMap::new(),
            bone_eval_order: Vec::new(),
            bone_by_name: HashMap::new(),
            morph_by_name: HashMap::new(),
        };
        model.rebuild_tables();
        model
    }

    pub fn from_pmx(source_path: &Path, pmx: PmxFile) -> Self {
        let base_dir = source_path.parent().unwrap_or_else(|| Path::new("."));

        let vertices: Vec<ModelVertex> = pmx
            .vertices
            .into_iter()
            .map(|v| ModelVertex {
                pos: Vec3::from_array(v.pos),
                normal: Vec3::from_array(v.normal).normalize_or_zero(),
                uv: Vec2::from_array(v.uv),
                bones: v.bones,
                weights: v.weights,
            })
            .collect();

        let mut materials = Vec::with_capacity(pmx.materials.len());
        let mut cursor = 0usize;
        for m in pmx.materials {
            let count = m.index_count as usize;
            let texture_path = if m.texture_index >= 0 {
                pmx.textures
                    .get(m.texture_index as usize)
                    .map(|rel| base_dir.join(rel.replace('\\', "/")))
            } else {
                None
            };
            materials.push(ModelMaterial {
                name: if m.name.is_empty() { m.name_en } else { m.name },
                diffuse: Vec4::from_array(m.diffuse),
                specular: Vec3::from_array(m.specular),
                specularity: m.specularity,
                ambient: Vec3::from_array(m.ambient),
                both_faces: (m.bit_flag & 0x01) != 0,
                index_start: cursor,
                index_count: count,
                texture_path,
            });
            cursor = cursor.saturating_add(count);
        }

        let mut ik_chains = Vec::new();
        let bones: Vec<ModelBone> = pmx
            .bones
            .into_iter()
            .enumerate()
            .map(|(index, b)| {
                let is_ik = b.ik.is_some();
                if let Some(ik) = b.ik {
                    ik_chains.push(ModelIkChain {
                        ik_bone: index,
                        target_bone: ik.target_index,
                        iterations: ik.iterations.clamp(1, 64) as usize,
                        angle_limit_rad: ik.angle_limit,
                        links: ik
                            .links
                            .into_iter()
                            .map(|l| ModelIkLink {
                                bone_index: l.bone_index,
                                has_limit: l.has_limit,
                                limit_min: Vec3::from_array(l.limit_min),
                                limit_max: Vec3::from_array(l.limit_max),
                            })
                            .collect(),
                    });
                }
                ModelBone {
                    index,
                    name: b.name,
                    name_en: (!b.name_en.is_empty()).then_some(b.name_en),
                    parent: b.parent_index,
                    rest_pos: Vec3::from_array(b.pos),
                    append_parent: b.append_parent,
                    append_rate: b.append_rate,
                    append_rotate: b.append_rotate,
                    append_translate: b.append_translate,
                    is_ik,
                }
            })
            .collect();

        let morphs: Vec<ModelMorph> = pmx
            .morphs
            .into_iter()
            .enumerate()
            .map(|(index, m)| ModelMorph {
                index,
                name: m.name,
                name_en: (!m.name_en.is_empty()).then_some(m.name_en),
                category: m.panel,
                vertex_offsets: m
                    .vertex_offsets
                    .into_iter()
                    .map(|o| (o.vertex_index, Vec3::from_array(o.offset)))
                    .collect(),
                group_offsets: m
                    .group_offsets
                    .into_iter()
                    .map(|g| (g.morph_index, g.rate))
                    .collect(),
                bone_offsets: m
                    .bone_offsets
                    .into_iter()
                    .map(|bo| {
                        let q = Quat::from_xyzw(
                            bo.rotation[0],
                            bo.rotation[1],
                            bo.rotation[2],
                            bo.rotation[3],
                        );
                        ModelBoneMorphOffset {
                            bone_index: bo.bone_index,
                            translation: Vec3::from_array(bo.translation),
                            rotation: if q.length_squared() > 1e-8 {
                                q.normalize()
                            } else {
                                Quat::IDENTITY
                            },
                        }
                    })
                    .collect(),
            })
            .collect();

        let mut model = Self {
            source_path: source_path.to_path_buf(),
            format: format!("PMX {:.1}", pmx.version),
            name: pmx.name,
            name_en: (!pmx.name_en.is_empty()).then_some(pmx.name_en),
            comment: pmx.comment,
            vertices,
            indices: pmx.indices,
            materials,
            bones,
            ik_chains,
            morphs,
            textures: HashMap::new(),
            bone_eval_order: Vec::new(),
            bone_by_name: HashMap::new(),
            morph_by_name: HashMap::new(),
        };
        model.rebuild_tables();
        model
    }

    fn rebuild_tables(&mut self) {
        self.bone_by_name.clear();
        for b in &self.bones {
            self.bone_by_name.entry(b.name.clone()).or_insert(b.index);
            if let Some(en) = &b.name_en {
                self.bone_by_name
                    .entry(en.to_ascii_lowercase())
                    .or_insert(b.index);
            }
        }
        self.morph_by_name.clear();
        for m in &self.morphs {
            self.morph_by_name.entry(m.name.clone()).or_insert(m.index);
            if let Some(en) = &m.name_en {
                self.morph_by_name
                    .entry(en.to_ascii_lowercase())
                    .or_insert(m.index);
            }
        }
        self.bone_eval_order = compute_topological_bone_order(&self.bones);
    }

    fn load_textures(&mut self) {
        for mat in &self.materials {
            if let Some(path) = &mat.texture_path {
                if !self.textures.contains_key(path) && path.is_file() {
                    if let Ok(img) = image::open(path) {
                        self.textures.insert(path.clone(), img.to_rgba8());
                    }
                }
            }
        }
    }

    pub fn find_bone(&self, name: &str) -> Option<usize> {
        self.bone_by_name
            .get(name)
            .or_else(|| self.bone_by_name.get(&name.to_ascii_lowercase()))
            .copied()
    }

    pub fn find_morph(&self, name: &str) -> Option<usize> {
        self.morph_by_name
            .get(name)
            .or_else(|| self.morph_by_name.get(&name.to_ascii_lowercase()))
            .copied()
    }

    pub fn bounding_box(&self) -> (Vec3, Vec3) {
        if self.vertices.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for v in &self.vertices {
            min = min.min(v.pos);
            max = max.max(v.pos);
        }
        (min, max)
    }

    /// Expand Group morph weights into effective per-morph weights (bounded depth to prevent cycles).
    fn resolve_morph_weights(&self, input: &HashMap<usize, f32>) -> HashMap<usize, f32> {
        let mut resolved = HashMap::new();
        fn accumulate(
            morphs: &[ModelMorph],
            idx: usize,
            weight: f32,
            depth: usize,
            out: &mut HashMap<usize, f32>,
        ) {
            if depth > 4 || weight.abs() < 1e-6 {
                return;
            }
            let Some(m) = morphs.get(idx) else {
                return;
            };
            *out.entry(idx).or_insert(0.0) += weight;
            for &(sub_idx, rate) in &m.group_offsets {
                if sub_idx != idx {
                    accumulate(morphs, sub_idx, weight * rate, depth + 1, out);
                }
            }
        }
        for (&idx, &w) in input {
            accumulate(&self.morphs, idx, w, 0, &mut resolved);
        }
        resolved
    }

    /// Evaluate topological Forward Kinematics + CCD IK and return per-bone world matrices.
    pub fn evaluate_world_matrices(
        &self,
        local_poses: &HashMap<usize, BoneLocalPose>,
        morph_weights: &HashMap<usize, f32>,
        enable_ik: bool,
    ) -> Vec<Mat4> {
        let n = self.bones.len();
        if n == 0 {
            return Vec::new();
        }

        let mut local_rot = vec![Quat::IDENTITY; n];
        let mut local_trans = vec![Vec3::ZERO; n];
        for (&idx, pose) in local_poses {
            if idx < n {
                local_rot[idx] = pose.rotation.normalize();
                local_trans[idx] = pose.translation;
            }
        }

        // Apply PMX bone morphs before append inheritance and IK
        let resolved_morphs = self.resolve_morph_weights(morph_weights);
        for (&mi, &w) in &resolved_morphs {
            if w.abs() < 1e-6 {
                continue;
            }
            if let Some(m) = self.morphs.get(mi) {
                for bo in &m.bone_offsets {
                    if bo.bone_index < n {
                        local_trans[bo.bone_index] += bo.translation * w;
                        let delta_q = if w >= 0.0 {
                            Quat::IDENTITY.slerp(bo.rotation, w.min(1.0))
                        } else {
                            Quat::IDENTITY.slerp(bo.rotation.conjugate(), (-w).min(1.0))
                        };
                        local_rot[bo.bone_index] = (local_rot[bo.bone_index] * delta_q).normalize();
                    }
                }
            }
        }

        // Apply PMX append/grant inheritance (rotate & translate) in topological order
        for &bi in &self.bone_eval_order {
            let b = &self.bones[bi];
            if let Some(ap) = b.append_parent {
                if ap < n && ap != bi && b.append_rate != 0.0 {
                    if b.append_rotate {
                        let rate = b.append_rate.clamp(-1.0, 1.0);
                        let inherited = if rate >= 0.0 {
                            Quat::IDENTITY.slerp(local_rot[ap], rate)
                        } else {
                            Quat::IDENTITY.slerp(local_rot[ap].conjugate(), -rate)
                        };
                        local_rot[bi] = (local_rot[bi] * inherited).normalize();
                    }
                    if b.append_translate {
                        let delta_t = local_trans[ap] * b.append_rate;
                        local_trans[bi] += delta_t;
                    }
                }
            }
        }

        let mut world_mats = vec![Mat4::IDENTITY; n];
        self.compute_world_matrices(&local_trans, &local_rot, &mut world_mats);

        if enable_ik {
            for chain in &self.ik_chains {
                if chain.ik_bone >= n || chain.target_bone >= n {
                    continue;
                }
                let goal_pos = world_mats[chain.ik_bone].transform_point3(Vec3::ZERO);
                for _ in 0..chain.iterations {
                    let eff_pos = world_mats[chain.target_bone].transform_point3(Vec3::ZERO);
                    if (goal_pos - eff_pos).length_squared() < 1e-5 {
                        break;
                    }
                    for link in &chain.links {
                        let bi = link.bone_index;
                        if bi >= n {
                            continue;
                        }
                        let inv_link = world_mats[bi].inverse();
                        let eff_local = inv_link.transform_point3(
                            world_mats[chain.target_bone].transform_point3(Vec3::ZERO),
                        );
                        let goal_local = inv_link.transform_point3(goal_pos);
                        let eff_dir = eff_local.normalize_or_zero();
                        let goal_dir = goal_local.normalize_or_zero();
                        if eff_dir.length_squared() < 1e-6 || goal_dir.length_squared() < 1e-6 {
                            continue;
                        }
                        let dot = eff_dir.dot(goal_dir).clamp(-1.0, 1.0);
                        let angle = dot.acos().min(chain.angle_limit_rad);
                        if angle < 1e-4 {
                            continue;
                        }
                        let axis = eff_dir.cross(goal_dir).normalize_or_zero();
                        if axis.length_squared() < 1e-6 {
                            continue;
                        }
                        let delta = Quat::from_axis_angle(axis, angle);
                        let mut new_rot = (local_rot[bi] * delta).normalize();
                        if link.has_limit {
                            let (mut ex, mut ey, mut ez) = new_rot.to_euler(glam::EulerRot::XYZ);
                            ex = ex.clamp(link.limit_min.x, link.limit_max.x);
                            ey = ey.clamp(link.limit_min.y, link.limit_max.y);
                            ez = ez.clamp(link.limit_min.z, link.limit_max.z);
                            new_rot = Quat::from_euler(glam::EulerRot::XYZ, ex, ey, ez).normalize();
                        }
                        local_rot[bi] = new_rot;
                        self.compute_world_matrices(&local_trans, &local_rot, &mut world_mats);
                    }
                }
            }
        }

        world_mats
    }

    pub fn evaluate_bone_matrices(
        &self,
        local_poses: &HashMap<usize, BoneLocalPose>,
        morph_weights: &HashMap<usize, f32>,
        enable_ik: bool,
    ) -> Vec<Mat4> {
        let world_mats = self.evaluate_world_matrices(local_poses, morph_weights, enable_ik);
        let mut skin_mats = Vec::with_capacity(self.bones.len());
        for (i, b) in self.bones.iter().enumerate() {
            skin_mats.push(world_mats[i] * Mat4::from_translation(-b.rest_pos));
        }
        skin_mats
    }

    fn compute_world_matrices(
        &self,
        local_trans: &[Vec3],
        local_rot: &[Quat],
        world_mats: &mut [Mat4],
    ) {
        for &i in &self.bone_eval_order {
            let b = &self.bones[i];
            let parent_rest = b
                .parent
                .and_then(|p| self.bones.get(p))
                .map_or(Vec3::ZERO, |pb| pb.rest_pos);
            let rel_rest = b.rest_pos - parent_rest;
            let local_mat =
                Mat4::from_translation(rel_rest + local_trans[i]) * Mat4::from_quat(local_rot[i]);
            world_mats[i] = match b.parent {
                Some(p) if p < world_mats.len() && p != i => world_mats[p] * local_mat,
                _ => local_mat,
            };
        }
    }

    /// Apply vertex/group/bone morphs + Linear Blend Skinning and return world-space (positions, normals).
    pub fn evaluate_mesh(
        &self,
        local_poses: &HashMap<usize, BoneLocalPose>,
        morph_weights: &HashMap<usize, f32>,
        enable_ik: bool,
    ) -> (Vec<Vec3>, Vec<Vec3>) {
        let resolved_morphs = self.resolve_morph_weights(morph_weights);
        let mut morphed_pos: Vec<Vec3> = self.vertices.iter().map(|v| v.pos).collect();
        for (&morph_idx, &weight) in &resolved_morphs {
            if weight.abs() < 1e-6 {
                continue;
            }
            if let Some(m) = self.morphs.get(morph_idx) {
                for &(vi, delta) in &m.vertex_offsets {
                    if let Some(p) = morphed_pos.get_mut(vi as usize) {
                        *p += delta * weight;
                    }
                }
            }
        }

        let skin_mats = self.evaluate_bone_matrices(local_poses, morph_weights, enable_ik);
        let mut out_pos = Vec::with_capacity(self.vertices.len());
        let mut out_norm = Vec::with_capacity(self.vertices.len());

        for (i, v) in self.vertices.iter().enumerate() {
            let p0 = morphed_pos[i];
            let n0 = v.normal;
            let mut acc_p = Vec3::ZERO;
            let mut acc_n = Vec3::ZERO;
            let mut w_sum = 0.0f32;

            for slot in 0..4 {
                let w = v.weights[slot];
                let bi = v.bones[slot];
                if w > 0.0 && bi >= 0 && (bi as usize) < skin_mats.len() {
                    let m = skin_mats[bi as usize];
                    acc_p += m.transform_point3(p0) * w;
                    acc_n += m.transform_vector3(n0) * w;
                    w_sum += w;
                }
            }

            if w_sum > 1e-5 {
                out_pos.push(acc_p / w_sum);
                out_norm.push(acc_n.normalize_or_zero());
            } else {
                out_pos.push(p0);
                out_norm.push(n0);
            }
        }

        (out_pos, out_norm)
    }
}

/// Topological sort guaranteeing parents precede children even when `parent_index > child_index`
/// (breaking any malformed cycle safely by falling back to index order).
fn compute_topological_bone_order(bones: &[ModelBone]) -> Vec<usize> {
    let n = bones.len();
    let mut state = vec![0u8; n]; // 0=unvisited, 1=visiting, 2=done
    let mut order = Vec::with_capacity(n);

    fn visit(idx: usize, bones: &[ModelBone], state: &mut [u8], order: &mut Vec<usize>) {
        if state[idx] != 0 {
            return;
        }
        state[idx] = 1;
        if let Some(p) = bones[idx].parent {
            if p < bones.len() && p != idx && state[p] == 0 {
                visit(p, bones, state, order);
            }
        }
        if let Some(ap) = bones[idx].append_parent {
            if ap < bones.len() && ap != idx && state[ap] == 0 {
                visit(ap, bones, state, order);
            }
        }
        state[idx] = 2;
        order.push(idx);
    }

    for i in 0..n {
        if state[i] == 0 {
            visit(i, bones, &mut state, &mut order);
        }
    }
    order
}
