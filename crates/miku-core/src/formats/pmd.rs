#![allow(dead_code)]
use anyhow::{bail, Context, Result};
use std::path::Path;

use super::BinReader;

const MAX_VERTICES: usize = 2_000_000;
const MAX_INDICES: usize = 6_000_000;
const MAX_MATERIALS: usize = 65_536;
const MAX_BONES: usize = 65_536;
const MAX_IKS: usize = 16_384;
const MAX_MORPHS: usize = 16_384;

#[derive(Debug, Clone)]
pub struct PmdVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub bone_num: [u16; 2],
    pub bone_weight: u8,
    pub edge_flag: u8,
}

#[derive(Debug, Clone)]
pub struct PmdMaterial {
    pub diffuse: [f32; 4],
    pub specularity: f32,
    pub specular: [f32; 3],
    pub ambient: [f32; 3],
    pub toon_index: u8,
    pub edge_flag: u8,
    pub face_vert_count: u32,
    pub texture_file_name: String,
}

#[derive(Debug, Clone)]
pub struct PmdBone {
    pub name: String,
    pub name_en: Option<String>,
    pub parent_index: Option<usize>,
    pub tail_index: Option<usize>,
    pub bone_type: u8,
    pub ik_parent_index: Option<usize>,
    pub head_pos: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct PmdIk {
    pub bone_index: usize,
    pub target_index: usize,
    pub iterations: u16,
    pub control_weight: f32,
    pub child_bones: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct PmdMorphVertex {
    pub index: u32,
    pub offset: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct PmdMorph {
    pub name: String,
    pub name_en: Option<String>,
    pub skin_type: u8,
    pub vertices: Vec<PmdMorphVertex>,
}

#[derive(Debug, Clone)]
pub struct PmdFile {
    pub version: f32,
    pub name: String,
    pub name_en: Option<String>,
    pub comment: String,
    pub comment_en: Option<String>,
    pub vertices: Vec<PmdVertex>,
    pub indices: Vec<u16>,
    pub materials: Vec<PmdMaterial>,
    pub bones: Vec<PmdBone>,
    pub iks: Vec<PmdIk>,
    pub morphs: Vec<PmdMorph>,
    pub toon_names: Vec<String>,
}

pub fn load_pmd(path: &Path) -> Result<PmdFile> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read PMD file {}", path.display()))?;
    parse_pmd(&bytes).with_context(|| format!("failed to parse PMD file {}", path.display()))
}

pub fn parse_pmd(data: &[u8]) -> Result<PmdFile> {
    let mut r = BinReader::new(data);
    let magic = r.read_bytes(3)?;
    if magic != b"Pmd" {
        bail!("invalid PMD magic {:?}", magic);
    }
    let version = r.read_f32()?;
    if (version - 1.0).abs() > 0.01 {
        bail!("unsupported PMD version {version}");
    }
    let name = r.read_sjis_fixed(20)?;
    let comment = r.read_sjis_fixed(256)?;

    let vert_count = r.read_u32()? as usize;
    if vert_count > MAX_VERTICES {
        bail!("PMD vertex count {vert_count} exceeds safety bound");
    }
    let mut vertices = Vec::with_capacity(vert_count);
    for _ in 0..vert_count {
        let pos = r.read_vec3()?;
        let normal = r.read_vec3()?;
        let uv = r.read_vec2()?;
        let b0 = r.read_u16()?;
        let b1 = r.read_u16()?;
        let bone_weight = r.read_u8()?;
        let edge_flag = r.read_u8()?;
        vertices.push(PmdVertex {
            pos,
            normal,
            uv,
            bone_num: [b0, b1],
            bone_weight,
            edge_flag,
        });
    }

    let index_count = r.read_u32()? as usize;
    if index_count > MAX_INDICES {
        bail!("PMD index count {index_count} exceeds safety bound");
    }
    let mut indices = Vec::with_capacity(index_count);
    for _ in 0..index_count {
        indices.push(r.read_u16()?);
    }

    let mat_count = r.read_u32()? as usize;
    if mat_count > MAX_MATERIALS {
        bail!("PMD material count {mat_count} exceeds safety bound");
    }
    let mut materials = Vec::with_capacity(mat_count);
    for _ in 0..mat_count {
        let diffuse = r.read_vec4()?;
        let specularity = r.read_f32()?;
        let specular = r.read_vec3()?;
        let ambient = r.read_vec3()?;
        let toon_index = r.read_u8()?;
        let edge_flag = r.read_u8()?;
        let face_vert_count = r.read_u32()?;
        let texture_file_name = r.read_sjis_fixed(20)?;
        materials.push(PmdMaterial {
            diffuse,
            specularity,
            specular,
            ambient,
            toon_index,
            edge_flag,
            face_vert_count,
            texture_file_name,
        });
    }

    let bone_count = r.read_u16()? as usize;
    if bone_count > MAX_BONES {
        bail!("PMD bone count {bone_count} exceeds safety bound");
    }
    let mut bones = Vec::with_capacity(bone_count);
    for _ in 0..bone_count {
        let bone_name = r.read_sjis_fixed(20)?;
        let parent_raw = r.read_u16()?;
        let tail_raw = r.read_u16()?;
        let bone_type = r.read_u8()?;
        let ik_parent_raw = r.read_u16()?;
        let head_pos = r.read_vec3()?;
        bones.push(PmdBone {
            name: bone_name,
            name_en: None,
            parent_index: (parent_raw != 0xFFFF).then_some(parent_raw as usize),
            tail_index: (tail_raw != 0 && tail_raw != 0xFFFF).then_some(tail_raw as usize),
            bone_type,
            ik_parent_index: (ik_parent_raw != 0 && ik_parent_raw != 0xFFFF)
                .then_some(ik_parent_raw as usize),
            head_pos,
        });
    }

    let ik_count = r.read_u16()? as usize;
    if ik_count > MAX_IKS {
        bail!("PMD IK count {ik_count} exceeds safety bound");
    }
    let mut iks = Vec::with_capacity(ik_count);
    for _ in 0..ik_count {
        let bone_index = r.read_u16()? as usize;
        let target_index = r.read_u16()? as usize;
        let chain_len = r.read_u8()? as usize;
        let iterations = r.read_u16()?;
        let control_weight = r.read_f32()?;
        let mut child_bones = Vec::with_capacity(chain_len);
        for _ in 0..chain_len {
            child_bones.push(r.read_u16()? as usize);
        }
        iks.push(PmdIk {
            bone_index,
            target_index,
            iterations,
            control_weight,
            child_bones,
        });
    }

    let morph_count = r.read_u16()? as usize;
    if morph_count > MAX_MORPHS {
        bail!("PMD morph count {morph_count} exceeds safety bound");
    }
    let mut morphs = Vec::with_capacity(morph_count);
    for _ in 0..morph_count {
        let morph_name = r.read_sjis_fixed(20)?;
        let morph_vert_count = r.read_u32()? as usize;
        if morph_vert_count > MAX_VERTICES {
            bail!("PMD morph vertex count {morph_vert_count} exceeds bound");
        }
        let skin_type = r.read_u8()?;
        let mut mv = Vec::with_capacity(morph_vert_count);
        for _ in 0..morph_vert_count {
            let index = r.read_u32()?;
            let offset = r.read_vec3()?;
            mv.push(PmdMorphVertex { index, offset });
        }
        morphs.push(PmdMorph {
            name: morph_name,
            name_en: None,
            skin_type,
            vertices: mv,
        });
    }

    let mut name_en = None;
    let mut comment_en = None;
    let mut toon_names = Vec::new();

    // Optional PMD extension sections (display frames, English names, custom toon filenames).
    // Truncation inside optional extension sections should not invalidate core geometry/rig data.
    let _ = (|| -> Result<()> {
        if r.remaining() == 0 {
            return Ok(());
        }
        let skin_disp_count = r.read_u8()? as usize;
        let _ = r.read_bytes(skin_disp_count * 2)?;

        let bone_group_count = if r.remaining() > 0 {
            r.read_u8()? as usize
        } else {
            0
        };
        let _ = r.read_bytes(bone_group_count * 50)?;

        if r.remaining() >= 4 {
            let bone_disp_count = r.read_u32()? as usize;
            if bone_disp_count > MAX_BONES {
                bail!("PMD bone_disp_count {bone_disp_count} exceeds bound");
            }
            let _ = r.read_bytes(bone_disp_count * 3)?;
        }

        if r.remaining() >= 1 {
            let english_flag = r.read_u8()?;
            if english_flag == 1 && r.remaining() >= 276 {
                name_en = Some(r.read_sjis_fixed(20)?);
                comment_en = Some(r.read_sjis_fixed(256)?);
                for bone in &mut bones {
                    if r.remaining() < 20 {
                        break;
                    }
                    let en = r.read_sjis_fixed(20)?;
                    if !en.is_empty() {
                        bone.name_en = Some(en);
                    }
                }
                let start = if morphs.first().is_some_and(|m| m.skin_type == 0) {
                    1
                } else {
                    0
                };
                for morph in morphs.iter_mut().skip(start) {
                    if r.remaining() < 20 {
                        break;
                    }
                    let en = r.read_sjis_fixed(20)?;
                    if !en.is_empty() {
                        morph.name_en = Some(en);
                    }
                }
                let group_bytes = bone_group_count * 50;
                if r.remaining() >= group_bytes {
                    let _ = r.read_bytes(group_bytes)?;
                }
            }
        }

        if r.remaining() >= 1000 {
            for _ in 0..10 {
                toon_names.push(r.read_sjis_fixed(100)?);
            }
        }
        Ok(())
    })();

    Ok(PmdFile {
        version,
        name,
        name_en,
        comment,
        comment_en,
        vertices,
        indices,
        materials,
        bones,
        iks,
        morphs,
        toon_names,
    })
}
