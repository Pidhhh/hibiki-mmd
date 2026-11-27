//! Pure-Rust headless CPU software rasterizer for MMD scenes.
//!
//! Coordinate convention: Left-handed Y-up (matching MMD Direct3D9).
//! Supports two-pass alpha blending (opaque pass + translucent pass), Blinn-Phong specular
//! highlights on top of MMD toon shading, texture sampling, floor grid, and batch PNG sequences.

use anyhow::{bail, Context, Result};
use glam::{Mat4, Vec2, Vec3, Vec4};
use image::{Rgba, RgbaImage};
use serde::Serialize;
use std::path::Path;
use std::time::Instant;

use crate::scene::Scene;

#[derive(Debug, Clone, Serialize)]
pub struct RenderStats {
    pub output_path: String,
    pub width: u32,
    pub height: u32,
    pub triangles_total: usize,
    pub triangles_drawn: usize,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct SequenceRenderStats {
    pub output_dir: String,
    pub start_frame: u32,
    pub end_frame: u32,
    pub step: u32,
    pub frames_rendered: usize,
    pub width: u32,
    pub height: u32,
    pub elapsed_ms: u128,
    pub sample_files: Vec<String>,
    pub ffmpeg_command: String,
}

fn build_view_proj(scene: &Scene) -> (Mat4, Vec3) {
    let cam = &scene.camera;
    let target = Vec3::from_array(cam.target);
    let yaw = cam.yaw_deg.to_radians();
    let pitch = cam.pitch_deg.clamp(-85.0, 85.0).to_radians();
    let dist = cam.distance.max(1.0);

    let offset = Vec3::new(
        dist * pitch.cos() * yaw.sin(),
        dist * pitch.sin(),
        -dist * pitch.cos() * yaw.cos(),
    );
    let eye = target + offset;

    let view = Mat4::look_at_lh(eye, target, Vec3::Y);
    let aspect = (cam.width.max(1) as f32) / (cam.height.max(1) as f32);
    let proj = Mat4::perspective_lh(
        cam.fov_deg.clamp(10.0, 120.0).to_radians(),
        aspect,
        0.2,
        500.0,
    );
    (proj * view, eye)
}

fn project_point(vp: &Mat4, p: Vec3, w: f32, h: f32) -> Option<(Vec3, f32)> {
    let clip: Vec4 = *vp * Vec4::new(p.x, p.y, p.z, 1.0);
    if clip.w <= 0.1 {
        return None;
    }
    let inv_w = 1.0 / clip.w;
    let ndc_x = clip.x * inv_w;
    let ndc_y = clip.y * inv_w;
    let ndc_z = clip.z * inv_w;
    if !(0.0..=1.0).contains(&ndc_z) {
        return None;
    }
    let sx = (ndc_x * 0.5 + 0.5) * w;
    let sy = (1.0 - (ndc_y * 0.5 + 0.5)) * h;
    Some((Vec3::new(sx, sy, ndc_z), inv_w))
}

fn draw_line(img: &mut RgbaImage, zbuf: &mut [f32], a: Vec3, b: Vec3, color: [u8; 4]) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let steps = ((b.x - a.x).abs().max((b.y - a.y).abs())).ceil() as i32;
    if steps <= 0 || steps > 4096 {
        return;
    }
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (a.x + (b.x - a.x) * t).round() as i32;
        let y = (a.y + (b.y - a.y) * t).round() as i32;
        let z = a.z + (b.z - a.z) * t;
        if x >= 0 && x < w && y >= 0 && y < h {
            let idx = (y as usize) * (w as usize) + (x as usize);
            if z < zbuf[idx] {
                zbuf[idx] = z;
                img.put_pixel(x as u32, y as u32, Rgba(color));
            }
        }
    }
}

fn sample_texture(tex: &RgbaImage, uv: Vec2) -> Vec4 {
    let u = uv.x.rem_euclid(1.0);
    let v = uv.y.rem_euclid(1.0);
    let tx = ((u * (tex.width().saturating_sub(1) as f32)).round() as u32).min(tex.width() - 1);
    let ty = ((v * (tex.height().saturating_sub(1) as f32)).round() as u32).min(tex.height() - 1);
    let p = tex.get_pixel(tx, ty).0;
    Vec4::new(
        p[0] as f32 / 255.0,
        p[1] as f32 / 255.0,
        p[2] as f32 / 255.0,
        p[3] as f32 / 255.0,
    )
}

fn blend_pixel(dst: [u8; 4], src_rgb: Vec3, alpha: f32) -> [u8; 4] {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let sr = (src_rgb.x.clamp(0.0, 1.0) * 255.0) * a + dst[0] as f32 * inv;
    let sg = (src_rgb.y.clamp(0.0, 1.0) * 255.0) * a + dst[1] as f32 * inv;
    let sb = (src_rgb.z.clamp(0.0, 1.0) * 255.0) * a + dst[2] as f32 * inv;
    [sr as u8, sg as u8, sb as u8, 255]
}

pub fn render_scene_to_png(scene: &Scene, output_path: &Path) -> Result<RenderStats> {
    let started = Instant::now();
    let model = scene.require_model()?;

    let width = scene.camera.width.clamp(64, 2048);
    let height = scene.camera.height.clamp(64, 2048);
    let wf = width as f32;
    let hf = height as f32;

    let mut img = RgbaImage::new(width, height);
    for y in 0..height {
        let t = y as f32 / height.max(1) as f32;
        let r = (232.0 - 28.0 * t) as u8;
        let g = (238.0 - 24.0 * t) as u8;
        let b = (248.0 - 16.0 * t) as u8;
        for x in 0..width {
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    let mut zbuf = vec![1.0f32; (width as usize) * (height as usize)];

    let (vp, eye) = build_view_proj(scene);

    // MMD reference floor grid at Y = 0
    for i in -10..=10 {
        let c = i as f32 * 2.0;
        let color = if i == 0 {
            [140, 150, 175, 255]
        } else {
            [185, 192, 205, 255]
        };
        if let (Some((a, _)), Some((b, _))) = (
            project_point(&vp, Vec3::new(c, 0.0, -20.0), wf, hf),
            project_point(&vp, Vec3::new(c, 0.0, 20.0), wf, hf),
        ) {
            draw_line(&mut img, &mut zbuf, a, b, color);
        }
        if let (Some((a, _)), Some((b, _))) = (
            project_point(&vp, Vec3::new(-20.0, 0.0, c), wf, hf),
            project_point(&vp, Vec3::new(20.0, 0.0, c), wf, hf),
        ) {
            draw_line(&mut img, &mut zbuf, a, b, color);
        }
    }

    let (positions, normals) =
        model.evaluate_mesh(&scene.bone_poses, &scene.morph_weights, scene.enable_ik);
    let light_dir = (-Vec3::from_array(scene.light.direction)).normalize_or_zero();
    let light_col = Vec3::from_array(scene.light.color);
    let ambient = scene.light.ambient.clamp(0.0, 1.0);

    let mut triangles_total = 0usize;
    let mut triangles_drawn = 0usize;

    // Two-pass rasterization: pass 0 = opaque (Z-write), pass 1 = translucent (alpha blend, no Z-write)
    for pass in 0..2 {
        let translucent_pass = pass == 1;
        for mat in &model.materials {
            if mat.diffuse.w < 0.05 {
                continue;
            }
            let is_translucent = mat.diffuse.w < 0.98;
            if is_translucent != translucent_pass {
                continue;
            }

            let tex = mat
                .texture_path
                .as_ref()
                .and_then(|p| model.textures.get(p));
            let end = (mat.index_start + mat.index_count).min(model.indices.len());
            let slice = &model.indices[mat.index_start..end];

            for tri in slice.as_chunks::<3>().0 {
                triangles_total += 1;
                let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
                    continue;
                }
                let (Some((p0, w0)), Some((p1, w1)), Some((p2, w2))) = (
                    project_point(&vp, positions[i0], wf, hf),
                    project_point(&vp, positions[i1], wf, hf),
                    project_point(&vp, positions[i2], wf, hf),
                ) else {
                    continue;
                };

                let area = (p1.x - p0.x) * (p2.y - p0.y) - (p2.x - p0.x) * (p1.y - p0.y);
                if area.abs() < 1e-4 {
                    continue;
                }

                let min_x = p0.x.min(p1.x).min(p2.x).floor().max(0.0) as i32;
                let max_x = p0.x.max(p1.x).max(p2.x).ceil().min(wf - 1.0) as i32;
                let min_y = p0.y.min(p1.y).min(p2.y).floor().max(0.0) as i32;
                let max_y = p0.y.max(p1.y).max(p2.y).ceil().min(hf - 1.0) as i32;
                if min_x > max_x || min_y > max_y {
                    continue;
                }

                let wp0 = positions[i0];
                let wp1 = positions[i1];
                let wp2 = positions[i2];
                let n0 = normals[i0];
                let n1 = normals[i1];
                let n2 = normals[i2];
                let uv0 = model.vertices[i0].uv;
                let uv1 = model.vertices[i1].uv;
                let uv2 = model.vertices[i2].uv;
                let inv_area = 1.0 / area;

                triangles_drawn += 1;

                for y in min_y..=max_y {
                    let py = y as f32 + 0.5;
                    for x in min_x..=max_x {
                        let px = x as f32 + 0.5;
                        let e0 =
                            ((p2.x - p1.x) * (py - p1.y) - (p2.y - p1.y) * (px - p1.x)) * inv_area;
                        let e1 =
                            ((p0.x - p2.x) * (py - p2.y) - (p0.y - p2.y) * (px - p2.x)) * inv_area;
                        let e2 = 1.0 - e0 - e1;

                        if e0 < 0.0 || e1 < 0.0 || e2 < 0.0 {
                            continue;
                        }

                        let z = e0 * p0.z + e1 * p1.z + e2 * p2.z;
                        let idx = (y as usize) * (width as usize) + (x as usize);
                        if z >= zbuf[idx] {
                            continue;
                        }

                        let w_interp = e0 * w0 + e1 * w1 + e2 * w2;
                        let uv = if w_interp > 1e-8 {
                            (uv0 * (e0 * w0) + uv1 * (e1 * w1) + uv2 * (e2 * w2)) / w_interp
                        } else {
                            uv0 * e0 + uv1 * e1 + uv2 * e2
                        };

                        let mut base_rgb = Vec3::new(mat.diffuse.x, mat.diffuse.y, mat.diffuse.z);
                        let mut alpha = mat.diffuse.w;
                        if let Some(t) = tex {
                            let tc = sample_texture(t, uv);
                            base_rgb *= Vec3::new(tc.x, tc.y, tc.z);
                            alpha *= tc.w;
                        }
                        if alpha < 0.05 {
                            continue;
                        }

                        let n = (n0 * e0 + n1 * e1 + n2 * e2).normalize_or_zero();
                        let ndl = n.dot(light_dir) * 0.5 + 0.5;
                        let toon = if ndl > 0.55 {
                            1.0
                        } else if ndl > 0.35 {
                            0.82
                        } else {
                            0.62
                        };

                        // Soft Blinn-Phong specular highlight (bounded to avoid clipping toon shading)
                        let mut spec_term = Vec3::ZERO;
                        if mat.specularity > 0.5 && mat.specular.length_squared() > 1e-4 {
                            let world_p = wp0 * e0 + wp1 * e1 + wp2 * e2;
                            let view_dir = (eye - world_p).normalize_or_zero();
                            let half_v = (light_dir + view_dir).normalize_or_zero();
                            let ndh = n.dot(half_v).max(0.0);
                            let shine = ndh.powf(mat.specularity.clamp(1.0, 64.0));
                            spec_term = mat.specular * (shine * 0.28);
                        }

                        let lit = base_rgb
                            * (Vec3::splat(ambient) + light_col * (1.0 - ambient) * toon)
                            + mat.ambient * 0.25
                            + spec_term;

                        if alpha >= 0.98 && !translucent_pass {
                            zbuf[idx] = z;
                            img.put_pixel(
                                x as u32,
                                y as u32,
                                Rgba([
                                    (lit.x.clamp(0.0, 1.0) * 255.0) as u8,
                                    (lit.y.clamp(0.0, 1.0) * 255.0) as u8,
                                    (lit.z.clamp(0.0, 1.0) * 255.0) as u8,
                                    255,
                                ]),
                            );
                        } else {
                            let dst = img.get_pixel(x as u32, y as u32).0;
                            img.put_pixel(x as u32, y as u32, Rgba(blend_pixel(dst, lit, alpha)));
                        }
                    }
                }
            }
        }
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    img.save(output_path)
        .with_context(|| format!("failed to save PNG to {}", output_path.display()))?;

    Ok(RenderStats {
        output_path: output_path.display().to_string(),
        width,
        height,
        triangles_total,
        triangles_drawn,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// Render frames `[start_frame..=end_frame]` stepping by `step` into `out_dir/frame_00000.png`.
pub fn render_sequence(
    scene: &mut Scene,
    out_dir: &Path,
    start_frame: u32,
    end_frame: u32,
    step: u32,
) -> Result<SequenceRenderStats> {
    let step = step.max(1);
    if start_frame > end_frame {
        bail!("start_frame ({start_frame}) must be <= end_frame ({end_frame})");
    }
    let total_to_render = ((end_frame - start_frame) / step) + 1;
    if total_to_render > 1800 {
        bail!("requested {total_to_render} frames exceeds safety cap of 1800 frames per batch");
    }
    scene.require_model()?;
    std::fs::create_dir_all(out_dir)
        .with_context(|| format!("failed to create output directory {}", out_dir.display()))?;

    let started = Instant::now();
    let mut seq_index = 0usize;
    let mut sample_files = Vec::new();
    let mut f = start_frame;

    loop {
        scene.set_frame(f as f32)?;
        let file_name = format!("frame_{seq_index:05}.png");
        let dest = out_dir.join(&file_name);
        render_scene_to_png(scene, &dest)?;
        if sample_files.len() < 5 {
            sample_files.push(dest.display().to_string());
        }
        seq_index += 1;
        match f.checked_add(step) {
            Some(next) if next <= end_frame => f = next,
            _ => break,
        }
    }

    let fps = 30.0 / (step as f32);
    let pattern = out_dir.join("frame_%05d.png");
    let mp4 = out_dir.join("output.mp4");
    let ffmpeg_command = if let Some(audio) = &scene.audio {
        format!(
            "ffmpeg -y -framerate {fps:.2} -i \"{}\" -i \"{}\" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest \"{}\"",
            pattern.display(),
            audio.path.display(),
            mp4.display()
        )
    } else {
        format!(
            "ffmpeg -y -framerate {fps:.2} -i \"{}\" -c:v libx264 -pix_fmt yuv420p \"{}\"",
            pattern.display(),
            mp4.display()
        )
    };

    Ok(SequenceRenderStats {
        output_dir: out_dir.display().to_string(),
        start_frame,
        end_frame,
        step,
        frames_rendered: seq_index,
        width: scene.camera.width.clamp(64, 2048),
        height: scene.camera.height.clamp(64, 2048),
        elapsed_ms: started.elapsed().as_millis(),
        sample_files,
        ffmpeg_command,
    })
}
