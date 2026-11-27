#![allow(dead_code)]
use anyhow::{bail, Context, Result};
use std::path::Path;

use super::BinReader;

const MAX_VERTICES: usize = 2_000_000;
const MAX_INDICES: usize = 6_000_000;
const MAX_ITEMS: usize = 65_536;

#[derive(Debug, Clone)]
pub struct PmxVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub bones: [i32; 4],
    pub weights: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct PmxMaterial {
    pub name: String,
    pub name_en: String,
    pub diffuse: [f32; 4],
    pub specular: [f32; 3],
    pub specularity: f32,
    pub ambient: [f32; 3],
    pub bit_flag: u8,
    pub texture_index: i32,
    pub index_count: u32,
}

#[derive(Debug, Clone)]
pub struct PmxIkLink {
    pub bone_index: usize,
    pub has_limit: bool,
    pub limit_min: [f32; 3],
    pub limit_max: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct PmxIkData {
    pub target_index: usize,
    pub iterations: i32,
    pub angle_limit: f32,
    pub links: Vec<PmxIkLink>,
}

#[derive(Debug, Clone)]
pub struct PmxBone {
    pub name: String,
    pub name_en: String,
    pub pos: [f32; 3],
    pub parent_index: Option<usize>,
    pub flags: u16,
    pub append_parent: Option<usize>,
    pub append_rate: f32,
    pub append_rotate: bool,
    pub append_translate: bool,
    pub ik: Option<PmxIkData>,
}

#[derive(Debug, Clone)]
pub struct PmxVertexMorphOffset {
    pub vertex_index: u32,
    pub offset: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct PmxGroupMorphOffset {
    pub morph_index: usize,
    pub rate: f32,
}

#[derive(Debug, Clone)]
pub struct PmxBoneMorphOffset {
    pub bone_index: usize,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct PmxMorph {
    pub name: String,
    pub name_en: String,
    pub panel: u8,
    pub morph_type: u8,
    pub vertex_offsets: Vec<PmxVertexMorphOffset>,
    pub group_offsets: Vec<PmxGroupMorphOffset>,
    pub bone_offsets: Vec<PmxBoneMorphOffset>,
}

#[derive(Debug, Clone)]
pub struct PmxFile {
    pub version: f32,
    pub name: String,
    pub name_en: String,
    pub comment: String,
    pub comment_en: String,
    pub vertices: Vec<PmxVertex>,
    pub indices: Vec<u32>,
    pub textures: Vec<String>,
    pub materials: Vec<PmxMaterial>,
    pub bones: Vec<PmxBone>,
    pub morphs: Vec<PmxMorph>,
}

fn read_pmx_text(r: &mut BinReader<'_>, encoding: u8) -> Result<String> {
    let len = r.read_i32()?;
    if len < 0 || (len as usize) > 16 * 1024 * 1024 {
        bail!("invalid PMX text length {len}");
    }
    let bytes = r.read_bytes(len as usize)?;
    match encoding {
        0 => {
            if bytes.len() % 2 != 0 {
                bail!("odd UTF-16LE byte length {}", bytes.len());
            }
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            Ok(String::from_utf16_lossy(&units))
        }
        1 => Ok(String::from_utf8_lossy(bytes).into_owned()),
        other => bail!("unsupported PMX text encoding {other}"),
    }
}

pub fn load_pmx(path: &Path) -> Result<PmxFile> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read PMX file {}", path.display()))?;
    parse_pmx(&bytes).with_context(|| format!("failed to parse PMX file {}", path.display()))
}

pub fn parse_pmx(data: &[u8]) -> Result<PmxFile> {
    let mut r = BinReader::new(data);
    let sig = r.read_bytes(4)?;
    if sig != b"PMX " {
        bail!("invalid PMX signature {:?}", sig);
    }
    let version = r.read_f32()?;
    if (version - 2.0).abs() > 0.15 {
        bail!("unsupported PMX version {version}");
    }
    let globals_len = r.read_u8()? as usize;
    if globals_len < 8 {
        bail!("PMX globals length {globals_len} < 8");
    }
    let globals = r.read_bytes(globals_len)?;
    let text_enc = globals[0];
    let add_uv = globals[1] as usize;
    let vert_idx_size = globals[2];
    let tex_idx_size = globals[3];
    let mat_idx_size = globals[4];
    let bone_idx_size = globals[5];
    let morph_idx_size = globals[6];
    let rb_idx_size = globals[7];

    let name = read_pmx_text(&mut r, text_enc)?;
    let name_en = read_pmx_text(&mut r, text_enc)?;
    let comment = read_pmx_text(&mut r, text_enc)?;
    let comment_en = read_pmx_text(&mut r, text_enc)?;

    let vert_count = r.read_i32()?;
    if vert_count < 0 || (vert_count as usize) > MAX_VERTICES {
        bail!("PMX vertex count {vert_count} out of range");
    }
    let mut vertices = Vec::with_capacity(vert_count as usize);
    for _ in 0..vert_count {
        let pos = r.read_vec3()?;
        let normal = r.read_vec3()?;
        let uv = r.read_vec2()?;
        for _ in 0..add_uv {
            let _ = r.read_vec4()?;
        }
        let weight_type = r.read_u8()?;
        let (bones, weights) = match weight_type {
            0 => {
                let b0 = r.read_index_signed(bone_idx_size)?;
                ([b0, -1, -1, -1], [1.0, 0.0, 0.0, 0.0])
            }
            1 => {
                let b0 = r.read_index_signed(bone_idx_size)?;
                let b1 = r.read_index_signed(bone_idx_size)?;
                let w0 = r.read_f32()?.clamp(0.0, 1.0);
                ([b0, b1, -1, -1], [w0, 1.0 - w0, 0.0, 0.0])
            }
            2 | 4 => {
                let b0 = r.read_index_signed(bone_idx_size)?;
                let b1 = r.read_index_signed(bone_idx_size)?;
                let b2 = r.read_index_signed(bone_idx_size)?;
                let b3 = r.read_index_signed(bone_idx_size)?;
                let w0 = r.read_f32()?;
                let w1 = r.read_f32()?;
                let w2 = r.read_f32()?;
                let w3 = r.read_f32()?;
                ([b0, b1, b2, b3], [w0, w1, w2, w3])
            }
            3 => {
                let b0 = r.read_index_signed(bone_idx_size)?;
                let b1 = r.read_index_signed(bone_idx_size)?;
                let w0 = r.read_f32()?.clamp(0.0, 1.0);
                let _ = r.read_vec3()?;
                let _ = r.read_vec3()?;
                let _ = r.read_vec3()?;
                ([b0, b1, -1, -1], [w0, 1.0 - w0, 0.0, 0.0])
            }
            other => bail!("unsupported PMX skinning weight type {other}"),
        };
        let _edge_scale = r.read_f32()?;
        vertices.push(PmxVertex {
            pos,
            normal,
            uv,
            bones,
            weights,
        });
    }

    let idx_count = r.read_i32()?;
    if idx_count < 0 || (idx_count as usize) > MAX_INDICES {
        bail!("PMX index count {idx_count} out of range");
    }
    let mut indices = Vec::with_capacity(idx_count as usize);
    for _ in 0..idx_count {
        indices.push(r.read_vertex_index(vert_idx_size)?);
    }

    let tex_count = r.read_i32()?;
    if tex_count < 0 || (tex_count as usize) > MAX_ITEMS {
        bail!("PMX texture count {tex_count} out of range");
    }
    let mut textures = Vec::with_capacity(tex_count as usize);
    for _ in 0..tex_count {
        textures.push(read_pmx_text(&mut r, text_enc)?);
    }

    let mat_count = r.read_i32()?;
    if mat_count < 0 || (mat_count as usize) > MAX_ITEMS {
        bail!("PMX material count {mat_count} out of range");
    }
    let mut materials = Vec::with_capacity(mat_count as usize);
    for _ in 0..mat_count {
        let m_name = read_pmx_text(&mut r, text_enc)?;
        let m_name_en = read_pmx_text(&mut r, text_enc)?;
        let diffuse = r.read_vec4()?;
        let specular = r.read_vec3()?;
        let specularity = r.read_f32()?;
        let ambient = r.read_vec3()?;
        let bit_flag = r.read_u8()?;
        let _edge_color = r.read_vec4()?;
        let _edge_size = r.read_f32()?;
        let texture_index = r.read_index_signed(tex_idx_size)?;
        let _sphere_index = r.read_index_signed(tex_idx_size)?;
        let _sphere_mode = r.read_u8()?;
        let toon_flag = r.read_u8()?;
        if toon_flag == 0 {
            let _ = r.read_index_signed(tex_idx_size)?;
        } else {
            let _ = r.read_u8()?;
        }
        let _memo = read_pmx_text(&mut r, text_enc)?;
        let index_count_raw = r.read_i32()?;
        if index_count_raw < 0 {
            bail!("negative PMX material index_count {index_count_raw}");
        }
        let index_count = index_count_raw as u32;
        materials.push(PmxMaterial {
            name: m_name,
            name_en: m_name_en,
            diffuse,
            specular,
            specularity,
            ambient,
            bit_flag,
            texture_index,
            index_count,
        });
    }

    let bone_count = r.read_i32()?;
    if bone_count < 0 || (bone_count as usize) > MAX_ITEMS {
        bail!("PMX bone count {bone_count} out of range");
    }
    let mut bones = Vec::with_capacity(bone_count as usize);
    for _ in 0..bone_count {
        let b_name = read_pmx_text(&mut r, text_enc)?;
        let b_name_en = read_pmx_text(&mut r, text_enc)?;
        let pos = r.read_vec3()?;
        let parent_raw = r.read_index_signed(bone_idx_size)?;
        let _layer = r.read_i32()?;
        let flags = r.read_u16()?;

        if (flags & 0x0001) != 0 {
            let _ = r.read_index_signed(bone_idx_size)?;
        } else {
            let _ = r.read_vec3()?;
        }

        let append_rotate = (flags & 0x0100) != 0;
        let append_translate = (flags & 0x0200) != 0;
        let mut append_parent = None;
        let mut append_rate = 0.0;
        if append_rotate || append_translate {
            let p = r.read_index_signed(bone_idx_size)?;
            let rate = r.read_f32()?;
            if p >= 0 {
                append_parent = Some(p as usize);
                append_rate = rate;
            }
        }
        if (flags & 0x0400) != 0 {
            let _ = r.read_vec3()?;
        }
        if (flags & 0x0800) != 0 {
            let _ = r.read_vec3()?;
            let _ = r.read_vec3()?;
        }
        if (flags & 0x2000) != 0 {
            let _ = r.read_i32()?;
        }
        let ik = if (flags & 0x0020) != 0 {
            let target_raw = r.read_index_signed(bone_idx_size)?;
            let iterations = r.read_i32()?;
            let angle_limit = r.read_f32()?;
            let link_count = r.read_i32()?.clamp(0, 1024) as usize;
            let mut links = Vec::with_capacity(link_count);
            for _ in 0..link_count {
                let link_raw = r.read_index_signed(bone_idx_size)?;
                let has_limit = r.read_u8()? != 0;
                let (limit_min, limit_max) = if has_limit {
                    (r.read_vec3()?, r.read_vec3()?)
                } else {
                    ([0.0; 3], [0.0; 3])
                };
                if link_raw >= 0 {
                    links.push(PmxIkLink {
                        bone_index: link_raw as usize,
                        has_limit,
                        limit_min,
                        limit_max,
                    });
                }
            }
            if target_raw >= 0 {
                Some(PmxIkData {
                    target_index: target_raw as usize,
                    iterations,
                    angle_limit,
                    links,
                })
            } else {
                None
            }
        } else {
            None
        };

        bones.push(PmxBone {
            name: b_name,
            name_en: b_name_en,
            pos,
            parent_index: (parent_raw >= 0).then_some(parent_raw as usize),
            flags,
            append_parent,
            append_rate,
            append_rotate,
            append_translate,
            ik,
        });
    }

    let mut morphs = Vec::new();
    if r.remaining() >= 4 {
        let morph_count = r.read_i32()?;
        if morph_count < 0 || (morph_count as usize) > MAX_ITEMS {
            bail!("PMX morph count {morph_count} out of range");
        }
        morphs.reserve(morph_count as usize);
        for _ in 0..morph_count {
            let m_name = read_pmx_text(&mut r, text_enc)?;
            let m_name_en = read_pmx_text(&mut r, text_enc)?;
            let panel = r.read_u8()?;
            let morph_type = r.read_u8()?;
            let offset_count = r.read_i32()?;
            if offset_count < 0 || (offset_count as usize) > MAX_VERTICES {
                bail!("PMX morph offset count {offset_count} out of range");
            }
            let mut vertex_offsets = Vec::new();
            let mut group_offsets = Vec::new();
            let mut bone_offsets = Vec::new();
            match morph_type {
                0 => {
                    group_offsets.reserve(offset_count as usize);
                    for _ in 0..offset_count {
                        let mi = r.read_index_signed(morph_idx_size)?;
                        let rate = r.read_f32()?;
                        if mi >= 0 {
                            group_offsets.push(PmxGroupMorphOffset {
                                morph_index: mi as usize,
                                rate,
                            });
                        }
                    }
                }
                1 => {
                    vertex_offsets.reserve(offset_count as usize);
                    for _ in 0..offset_count {
                        let vi = r.read_vertex_index(vert_idx_size)?;
                        let off = r.read_vec3()?;
                        vertex_offsets.push(PmxVertexMorphOffset {
                            vertex_index: vi,
                            offset: off,
                        });
                    }
                }
                2 => {
                    bone_offsets.reserve(offset_count as usize);
                    for _ in 0..offset_count {
                        let bi = r.read_index_signed(bone_idx_size)?;
                        let translation = r.read_vec3()?;
                        let rotation = r.read_vec4()?;
                        if bi >= 0 {
                            bone_offsets.push(PmxBoneMorphOffset {
                                bone_index: bi as usize,
                                translation,
                                rotation,
                            });
                        }
                    }
                }
                3..=7 => {
                    for _ in 0..offset_count {
                        let _ = r.read_vertex_index(vert_idx_size)?;
                        let _ = r.read_vec4()?;
                    }
                }
                8 => {
                    for _ in 0..offset_count {
                        let _ = r.read_index_signed(mat_idx_size)?;
                        let _ = r.read_u8()?;
                        let _ = r.read_bytes(112)?;
                    }
                }
                9 => {
                    for _ in 0..offset_count {
                        let _ = r.read_index_signed(morph_idx_size)?;
                        let _ = r.read_f32()?;
                    }
                }
                10 => {
                    for _ in 0..offset_count {
                        let _ = r.read_index_signed(rb_idx_size)?;
                        let _ = r.read_u8()?;
                        let _ = r.read_vec3()?;
                        let _ = r.read_vec3()?;
                    }
                }
                other => bail!("unsupported PMX morph type {other}"),
            }
            morphs.push(PmxMorph {
                name: m_name,
                name_en: m_name_en,
                panel,
                morph_type,
                vertex_offsets,
                group_offsets,
                bone_offsets,
            });
        }
    }

    Ok(PmxFile {
        version,
        name,
        name_en,
        comment,
        comment_en,
        vertices,
        indices,
        textures,
        materials,
        bones,
        morphs,
    })
}
