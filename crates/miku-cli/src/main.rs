use anyhow::{bail, Context, Result};
use miku_core::model::MmdModel;
use miku_core::renderer::{render_scene_to_png, render_sequence};
use miku_core::scene::Scene;
use serde_json::json;
use std::path::PathBuf;

fn print_usage() {
    eprintln!(
        "miku-rust v{}\n\
         Usage:\n\
           miku-rust mcp                                                    Start built-in stdio MCP server (23 tools)\n\
           miku-rust inspect <model.pmd|model.pmx>                          Print model JSON summary\n\
           miku-rust render <model> --out <img.png> [options]               Render single frame to PNG\n\
             Options: --vpd <pose.vpd> --vmd <motion.vmd> --frame <n>\n\
                      --yaw <deg> --pitch <deg> --distance <n> --width <px> --height <px>\n\
           miku-rust sequence <model> --vmd <motion.vmd> --out-dir <dir>    Render 30 fps PNG sequence\n\
             Options: --start <n> --end <n> --step <n> --wav <audio.wav> --width <px> --height <px>",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        print_usage();
        return Ok(());
    }

    match args[1].as_str() {
        "mcp" => miku_mcp::run_stdio_server(),
        "inspect" => {
            let model_path = args.get(2).context("missing <model.pmd|model.pmx> path")?;
            let model = MmdModel::load(&PathBuf::from(model_path))?;
            let (bmin, bmax) = model.bounding_box();
            let summary = json!({
                "path": model.source_path,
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
                "sample_bones": model.bones.iter().take(12).map(|b| json!({"index": b.index, "name": b.name, "name_en": b.name_en, "is_ik": b.is_ik})).collect::<Vec<_>>(),
                "sample_morphs": model.morphs.iter().take(12).map(|m| json!({"index": m.index, "name": m.name, "name_en": m.name_en})).collect::<Vec<_>>()
            });
            println!("{}", serde_json::to_string_pretty(&summary)?);
            Ok(())
        }
        "render" => {
            let model_path = args.get(2).context("missing <model> path")?;
            let mut out_path = PathBuf::from("render.png");
            let mut vpd_path: Option<PathBuf> = None;
            let mut vmd_path: Option<PathBuf> = None;
            let mut frame: f32 = 0.0;
            let mut yaw: Option<f32> = None;
            let mut pitch: Option<f32> = None;
            let mut distance: Option<f32> = None;
            let mut width: Option<u32> = None;
            let mut height: Option<u32> = None;

            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--out" => {
                        i += 1;
                        out_path = PathBuf::from(args.get(i).context("missing --out value")?);
                    }
                    "--vpd" => {
                        i += 1;
                        vpd_path = Some(PathBuf::from(args.get(i).context("missing --vpd value")?));
                    }
                    "--vmd" => {
                        i += 1;
                        vmd_path = Some(PathBuf::from(args.get(i).context("missing --vmd value")?));
                    }
                    "--frame" => {
                        i += 1;
                        frame = args.get(i).context("missing --frame value")?.parse()?;
                    }
                    "--yaw" => {
                        i += 1;
                        yaw = Some(args.get(i).context("missing --yaw value")?.parse()?);
                    }
                    "--pitch" => {
                        i += 1;
                        pitch = Some(args.get(i).context("missing --pitch value")?.parse()?);
                    }
                    "--distance" => {
                        i += 1;
                        distance = Some(args.get(i).context("missing --distance value")?.parse()?);
                    }
                    "--width" => {
                        i += 1;
                        width = Some(args.get(i).context("missing --width value")?.parse()?);
                    }
                    "--height" => {
                        i += 1;
                        height = Some(args.get(i).context("missing --height value")?.parse()?);
                    }
                    flag => bail!("unknown render flag '{flag}'"),
                }
                i += 1;
            }

            let mut scene = Scene::default();
            scene.load_model(&PathBuf::from(model_path))?;
            if let Some(p) = vpd_path {
                scene.load_vpd(&p)?;
            }
            if let Some(m) = vmd_path {
                scene.load_vmd(&m, true)?;
                scene.set_frame(frame)?;
            }
            if let Some(y) = yaw {
                scene.camera.yaw_deg = y;
            }
            if let Some(p) = pitch {
                scene.camera.pitch_deg = p;
            }
            if let Some(d) = distance {
                scene.camera.distance = d;
            }
            if let Some(w) = width {
                scene.camera.width = w;
            }
            if let Some(h) = height {
                scene.camera.height = h;
            }

            let stats = render_scene_to_png(&scene, &out_path)?;
            println!("{}", serde_json::to_string_pretty(&stats)?);
            Ok(())
        }
        "sequence" => {
            let model_path = args.get(2).context("missing <model> path")?;
            let mut vmd_path: Option<PathBuf> = None;
            let mut wav_path: Option<PathBuf> = None;
            let mut out_dir = PathBuf::from("sequence_out");
            let mut start_frame: u32 = 0;
            let mut end_frame: Option<u32> = None;
            let mut step: u32 = 1;
            let mut width: Option<u32> = None;
            let mut height: Option<u32> = None;

            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--vmd" => {
                        i += 1;
                        vmd_path = Some(PathBuf::from(args.get(i).context("missing --vmd value")?));
                    }
                    "--wav" => {
                        i += 1;
                        wav_path = Some(PathBuf::from(args.get(i).context("missing --wav value")?));
                    }
                    "--out-dir" => {
                        i += 1;
                        out_dir = PathBuf::from(args.get(i).context("missing --out-dir value")?);
                    }
                    "--start" => {
                        i += 1;
                        start_frame = args.get(i).context("missing --start value")?.parse()?;
                    }
                    "--end" => {
                        i += 1;
                        end_frame = Some(args.get(i).context("missing --end value")?.parse()?);
                    }
                    "--step" => {
                        i += 1;
                        step = args.get(i).context("missing --step value")?.parse()?;
                    }
                    "--width" => {
                        i += 1;
                        width = Some(args.get(i).context("missing --width value")?.parse()?);
                    }
                    "--height" => {
                        i += 1;
                        height = Some(args.get(i).context("missing --height value")?.parse()?);
                    }
                    flag => bail!("unknown sequence flag '{flag}'"),
                }
                i += 1;
            }

            let mut scene = Scene::default();
            scene.load_model(&PathBuf::from(model_path))?;
            if let Some(m) = vmd_path {
                scene.load_vmd(&m, true)?;
            }
            if let Some(a) = wav_path {
                scene.load_audio(&a)?;
            }
            if let Some(w) = width {
                scene.camera.width = w;
            }
            if let Some(h) = height {
                scene.camera.height = h;
            }
            let end = end_frame.unwrap_or_else(|| scene.timeline.max_frame());
            let stats = render_sequence(&mut scene, &out_dir, start_frame, end, step)?;
            println!("{}", serde_json::to_string_pretty(&stats)?);
            Ok(())
        }
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => {
            print_usage();
            bail!("unknown subcommand '{other}'");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miku_core::audio::{parse_wav, write_pcm16_wav, AudioTrack};
    use miku_core::formats::pmd::parse_pmd;
    use miku_core::formats::pmx::parse_pmx;
    use miku_core::formats::vmd::{
        eval_mmd_bezier, load_vmd, pack_bone_bezier, parse_vmd, unpack_bone_bezier,
    };
    use miku_core::formats::vpd::{load_vpd, parse_vpd};
    use miku_core::formats::{decode_sjis_cstr, encode_sjis_fixed};
    use miku_core::model::BoneLocalPose;
    use miku_core::timeline::{BoneKeyframe, CameraKeyframe, Timeline, LINEAR_BEZIER};
    use miku_mcp::{handle_jsonrpc_request, process_jsonrpc_line};
    use std::collections::HashMap;
    use std::path::Path;

    #[test]
    fn bezier_endpoints_and_midpoint() {
        assert!((eval_mmd_bezier(0.0, 20, 20, 107, 107) - 0.0).abs() < 1e-3);
        assert!((eval_mmd_bezier(0.5, 20, 20, 107, 107) - 0.5).abs() < 1e-2);
        assert!((eval_mmd_bezier(1.0, 20, 20, 107, 107) - 1.0).abs() < 1e-3);
        // Extreme ease-in / ease-out curves stay bounded in [0, 1]
        let slow_start = eval_mmd_bezier(0.25, 127, 0, 127, 127);
        assert!((0.0..0.25).contains(&slow_start));
    }

    #[test]
    fn sjis_multibyte_safe_truncation_and_unmappable_unicode() {
        // 8 Japanese characters = 16 bytes in Shift-JIS; truncating to 15 bytes fits 7 chars (14 bytes) + 0x00
        let enc = encode_sjis_fixed("初音ミク初音ミク", 15);
        assert_eq!(enc.len(), 15);
        assert_eq!(
            enc[14], 0,
            "last byte must be NUL rather than dangling SJIS lead byte"
        );
        assert_eq!(decode_sjis_cstr(&enc), "初音ミク初音ミ");

        // Unmappable emoji must become '?' (1 byte) rather than HTML numeric entity "&#128512;"
        let emoji_enc = encode_sjis_fixed("初音😀ミク", 15);
        assert_eq!(decode_sjis_cstr(&emoji_enc), "初音?ミク");
    }

    #[test]
    fn vmd_64byte_shifted_bezier_table_and_camera_cut_vs_smooth() {
        let channels = [
            [10, 20, 90, 110],
            [15, 25, 95, 115],
            [30, 40, 100, 120],
            [5, 80, 70, 125],
        ];
        let packed = pack_bone_bezier(channels);
        assert_eq!(packed.len(), 64);
        // Verify MikuMikuDance.exe per-channel row reads at c * 16 + {0, 4, 8, 12}
        for (c, expected) in channels.iter().enumerate() {
            let base = c * 16;
            assert_eq!(
                [
                    packed[base],
                    packed[base + 4],
                    packed[base + 8],
                    packed[base + 12]
                ],
                *expected,
                "MMD shifted row mismatch for channel {c}"
            );
        }
        assert_eq!(unpack_bone_bezier(&packed), channels);

        // Out-of-order keyframe insertion + overwrite + camera cut (span=1) vs smooth (span>1)
        let mut tl = Timeline::default();
        tl.upsert_bone_keyframe(
            "センター".into(),
            BoneKeyframe {
                frame: 30,
                translation: [0.0, 10.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                bezier: [LINEAR_BEZIER; 4],
            },
        );
        tl.upsert_bone_keyframe(
            "センター".into(),
            BoneKeyframe {
                frame: 0,
                translation: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                bezier: [LINEAR_BEZIER; 4],
            },
        );
        tl.upsert_bone_keyframe(
            "センター".into(),
            BoneKeyframe {
                frame: 15,
                translation: [0.0, 99.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                bezier: [LINEAR_BEZIER; 4],
            },
        );
        // Overwrite frame 15
        tl.upsert_bone_keyframe(
            "センター".into(),
            BoneKeyframe {
                frame: 15,
                translation: [0.0, 5.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                bezier: [LINEAR_BEZIER; 4],
            },
        );
        assert_eq!(tl.total_bone_keyframes(), 3);
        let mid = tl.evaluate(7.5);
        assert!((mid.bones["センター"].translation.y - 2.5).abs() < 0.05);

        // Camera: frame 10 -> 11 (adjacent 1-frame cut) vs frame 11 -> 21 (smooth interpolation)
        for (frame, dist) in [(10u32, -40.0f32), (11, -20.0), (21, -30.0)] {
            tl.upsert_camera_keyframe(CameraKeyframe {
                frame,
                target: [0.0, 10.0, 0.0],
                distance: dist,
                rotation_rad: [0.0, 0.0, 0.0],
                fov_deg: 35.0,
                orthographic: false,
                bezier: [LINEAR_BEZIER; 6],
            });
        }
        assert!(
            (tl.evaluate(10.5).camera.unwrap().distance - 40.0).abs() < 1e-3,
            "adjacent camera keyframes (span=1) must hold until cut frame"
        );
        assert!((tl.evaluate(11.0).camera.unwrap().distance - 20.0).abs() < 1e-3);
        assert!((tl.evaluate(16.0).camera.unwrap().distance - 25.0).abs() < 0.2);
    }

    #[test]
    fn out_of_order_pmx_utf16_skinning_morphs_append_and_cycle_safety() {
        // Build synthetic PMX 2.0 with UTF-16LE strings, add_uv=1, BDEF1/BDEF2/BDEF4/SDEF vertices,
        // parent cycle safety, append_rotate + append_translate (0x0300), and Group -> (Vertex + Bone) morphs.
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8u8);
        // text_enc=0 (UTF-16LE), add_uv=1, idx sizes = 1
        buf.extend_from_slice(&[0, 1, 1, 1, 1, 1, 1, 1]);
        let push_u16_str = |b: &mut Vec<u8>, s: &str| {
            let units: Vec<u16> = s.encode_utf16().collect();
            b.extend_from_slice(&((units.len() * 2) as i32).to_le_bytes());
            for u in units {
                b.extend_from_slice(&u.to_le_bytes());
            }
        };
        push_u16_str(&mut buf, "テストPMX");
        push_u16_str(&mut buf, "TestPMX");
        push_u16_str(&mut buf, "コメント");
        push_u16_str(&mut buf, "Comment");

        // 4 vertices testing weight_type 0 (BDEF1), 1 (BDEF2), 2 (BDEF4), 3 (SDEF)
        buf.extend_from_slice(&4i32.to_le_bytes());
        for wtype in 0..=3u8 {
            for f in [1.0f32, 2.0, 0.0] {
                buf.extend_from_slice(&f.to_le_bytes()); // pos
            }
            for f in [0.0f32, 0.0, -1.0] {
                buf.extend_from_slice(&f.to_le_bytes()); // normal
            }
            for f in [0.5f32, 0.5] {
                buf.extend_from_slice(&f.to_le_bytes()); // uv
            }
            for f in [0.0f32; 4] {
                buf.extend_from_slice(&f.to_le_bytes()); // add_uv[0]
            }
            buf.push(wtype);
            match wtype {
                0 => buf.push(2u8), // bone 2 (append follower)
                1 => {
                    buf.extend_from_slice(&[1u8, 2u8]);
                    buf.extend_from_slice(&0.5f32.to_le_bytes());
                }
                2 => {
                    buf.extend_from_slice(&[1u8, 2u8, 0xFF, 0xFF]);
                    for w in [0.25f32, 0.75, 0.0, 0.0] {
                        buf.extend_from_slice(&w.to_le_bytes());
                    }
                }
                3 => {
                    buf.extend_from_slice(&[1u8, 2u8]);
                    buf.extend_from_slice(&0.5f32.to_le_bytes());
                    for _ in 0..9 {
                        buf.extend_from_slice(&0.0f32.to_le_bytes()); // SDEF C, R0, R1
                    }
                }
                _ => unreachable!(),
            }
            buf.extend_from_slice(&1.0f32.to_le_bytes()); // edge_scale
        }

        // 3 indices, 0 textures, 0 materials
        buf.extend_from_slice(&3i32.to_le_bytes());
        buf.extend_from_slice(&[0u8, 1, 2]);
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());

        // 4 bones:
        // bone 0 (child of 1, out-of-order), bone 1 (root), bone 2 (append_rotate+append_translate from 1 @ 0.5),
        // plus cycle bone 3 <-> bone 3 self-parent check
        buf.extend_from_slice(&4i32.to_le_bytes());
        // Bone 0: child of 1
        push_u16_str(&mut buf, "子");
        push_u16_str(&mut buf, "child");
        for f in [0.0f32, 2.0, 0.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf.push(1u8); // parent = 1
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        for f in [0.0f32; 3] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        // Bone 1: root
        push_u16_str(&mut buf, "親");
        push_u16_str(&mut buf, "driver");
        for f in [0.0f32, 0.0, 0.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf.push(0xFFu8); // parent = -1
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        for f in [0.0f32; 3] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        // Bone 2: append_rotate (0x0100) | append_translate (0x0200) from bone 1 with rate 0.5
        push_u16_str(&mut buf, "付与");
        push_u16_str(&mut buf, "follower");
        for f in [0.0f32, 0.0, 0.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf.push(0xFFu8);
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0x0300u16.to_le_bytes());
        for f in [0.0f32; 3] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf.push(1u8); // append_parent = 1
        buf.extend_from_slice(&0.5f32.to_le_bytes()); // append_rate = 0.5
                                                      // Bone 3: malformed self-parent cycle (parent = 3)
        push_u16_str(&mut buf, "循環");
        push_u16_str(&mut buf, "cycle");
        for f in [0.0f32; 3] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf.push(3u8);
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        for f in [0.0f32; 3] {
            buf.extend_from_slice(&f.to_le_bytes());
        }

        // 3 morphs: morph 0 = vertex morph (+2 X on vert 0), morph 1 = bone morph (+4 X on bone 1),
        // morph 2 = group morph driving morph 0 (1.0) and morph 1 (1.0)
        buf.extend_from_slice(&3i32.to_le_bytes());
        // Morph 0: Vertex
        push_u16_str(&mut buf, "頂点モーフ");
        push_u16_str(&mut buf, "vmorph");
        buf.extend_from_slice(&[4u8, 1u8]); // panel=4, type=1 (vertex)
        buf.extend_from_slice(&1i32.to_le_bytes());
        buf.push(0u8); // vert 0
        for f in [2.0f32, 0.0, 0.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        // Morph 1: Bone
        push_u16_str(&mut buf, "ボーンモーフ");
        push_u16_str(&mut buf, "bmorph");
        buf.extend_from_slice(&[4u8, 2u8]); // type=2 (bone)
        buf.extend_from_slice(&1i32.to_le_bytes());
        buf.push(1u8); // bone 1 (driver)
        for f in [4.0f32, 0.0, 0.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        for f in [0.0f32, 0.0, 0.0, 1.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        // Morph 2: Group
        push_u16_str(&mut buf, "グループ");
        push_u16_str(&mut buf, "gmorph");
        buf.extend_from_slice(&[4u8, 0u8]); // type=0 (group)
        buf.extend_from_slice(&2i32.to_le_bytes());
        buf.push(0u8);
        buf.extend_from_slice(&1.0f32.to_le_bytes());
        buf.push(1u8);
        buf.extend_from_slice(&1.0f32.to_le_bytes());

        let pmx = parse_pmx(&buf).expect("parse UTF-16LE PMX");
        let model = MmdModel::from_pmx(Path::new("utf16.pmx"), pmx);
        assert_eq!(model.name, "テストPMX");
        assert_eq!(model.find_bone("driver"), Some(1));
        assert_eq!(model.find_morph("gmorph"), Some(2));

        // Verify out-of-order parent (bone 1 -> child bone 0) FK propagation
        let mut poses = HashMap::new();
        poses.insert(
            1usize,
            BoneLocalPose {
                translation: [5.0, 0.0, 0.0].into(),
                rotation: Default::default(),
            },
        );
        let world = model.evaluate_world_matrices(&poses, &HashMap::new(), false);
        let child_world = world[0].transform_point3([0.0, 0.0, 0.0].into());
        assert!((child_world.x - 5.0).abs() < 1e-4 && (child_world.y - 2.0).abs() < 1e-4);

        // Activate group morph (weight 1.0):
        // - bone 1 gets +4.0 X from bone morph
        // - bone 2 inherits 0.5 * 4.0 = +2.0 X via append_translate!
        // - vertex 0 starts at X=1.0, gets +2.0 X from vertex morph (=3.0), plus +2.0 X from bone 2 skinning = 5.0!
        let mut morphs = HashMap::new();
        morphs.insert(2usize, 1.0f32);
        let (verts, _) = model.evaluate_mesh(&HashMap::new(), &morphs, false);
        assert!(
            (verts[0].x - 5.0).abs() < 1e-4,
            "expected X=5.0 from group(vertex + bone -> append_translate), got {:?}",
            verts[0]
        );

        // Corrupt binary / text format rejections
        assert!(parse_pmd(b"BadMagic").is_err());
        assert!(parse_pmx(b"PMX \x00\x00\x00\x40\x02").is_err());
        assert!(parse_vmd(b"NotAVmdHeader").is_err());
        let nan_vpd = "Vocaloid Pose Data file\r\nm.osm;\r\n1;\r\nBone0{センター\r\n  NaN,0,0;\r\n  0,0,0,1;\r\n}\r\n";
        assert!(parse_vpd(nan_vpd).is_err(), "NaN in VPD must be rejected");
    }

    #[test]
    fn wav_all_pcm_and_float_formats_stereo_empty_and_corrupt() {
        let build_wav = |tag: u16, ch: u16, sr: u32, bits: u16, pcm_data: &[u8], junk: bool| {
            let mut body = Vec::new();
            if junk {
                // Odd-sized 3-byte JUNK chunk requiring 1 pad byte for RIFF word alignment
                body.extend_from_slice(b"JUNK");
                body.extend_from_slice(&3u32.to_le_bytes());
                body.extend_from_slice(&[1, 2, 3, 0]);
            }
            body.extend_from_slice(b"fmt ");
            body.extend_from_slice(&16u32.to_le_bytes());
            body.extend_from_slice(&tag.to_le_bytes());
            body.extend_from_slice(&ch.to_le_bytes());
            body.extend_from_slice(&sr.to_le_bytes());
            let block_align = ch * (bits / 8);
            body.extend_from_slice(&(sr * block_align as u32).to_le_bytes());
            body.extend_from_slice(&block_align.to_le_bytes());
            body.extend_from_slice(&bits.to_le_bytes());
            body.extend_from_slice(b"data");
            body.extend_from_slice(&(pcm_data.len() as u32).to_le_bytes());
            body.extend_from_slice(pcm_data);

            let mut riff = Vec::new();
            riff.extend_from_slice(b"RIFF");
            riff.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
            riff.extend_from_slice(b"WAVE");
            riff.extend_from_slice(&body);
            riff
        };

        // 1. 8-bit unsigned PCM (128 = 0.0, 255 ≈ +1.0)
        let w8 = parse_wav(
            Path::new("u8.wav"),
            &build_wav(1, 1, 8000, 8, &[128, 255], true),
        )
        .unwrap();
        assert!(w8.mono_samples[0].abs() < 1e-4 && w8.mono_samples[1] > 0.98);

        // 2. 24-bit signed PCM (+0.5 = 0x400000, -0.5 = 0xC00000) with stereo downmix -> 0.0!
        let pcm24_stereo = [0x00, 0x00, 0x40, 0x00, 0x00, 0xC0];
        let w24 = parse_wav(
            Path::new("s24.wav"),
            &build_wav(1, 2, 44100, 24, &pcm24_stereo, false),
        )
        .unwrap();
        assert_eq!(w24.mono_samples.len(), 1);
        assert!(
            w24.mono_samples[0].abs() < 1e-5,
            "stereo +0.5/-0.5 must downmix to 0.0"
        );

        // 3. 32-bit signed PCM
        let s32_bytes = (1_073_741_824i32).to_le_bytes(); // +0.5
        let w32 = parse_wav(
            Path::new("s32.wav"),
            &build_wav(1, 1, 48000, 32, &s32_bytes, false),
        )
        .unwrap();
        assert!((w32.mono_samples[0] - 0.5).abs() < 1e-4);

        // 4. 32-bit IEEE float (including NaN safety -> 0.0)
        let mut f32_bytes = Vec::new();
        f32_bytes.extend_from_slice(&0.75f32.to_le_bytes());
        f32_bytes.extend_from_slice(&f32::NAN.to_le_bytes());
        let wf = parse_wav(
            Path::new("f32.wav"),
            &build_wav(3, 1, 48000, 32, &f32_bytes, false),
        )
        .unwrap();
        assert!((wf.mono_samples[0] - 0.75).abs() < 1e-5);
        assert_eq!(wf.mono_samples[1], 0.0);

        // 5. Empty 0-sample WAV -> 0 frames, empty envelope
        let w_empty = parse_wav(
            Path::new("empty.wav"),
            &build_wav(1, 1, 44100, 16, &[], false),
        )
        .unwrap();
        assert_eq!(w_empty.total_frames_30fps(), 0);
        assert!(w_empty.frame_envelope(0, 10).is_empty());

        // 6. 1.0s @ 48000 Hz PCM16 -> exact 30 frames even when requesting end_frame = 999
        let tmp = std::env::temp_dir().join("miku_rust_wav_test");
        let _ = std::fs::create_dir_all(&tmp);
        let wav_path = tmp.join("tone.wav");
        let sr = 48000u32;
        let mut samples = vec![0.0f32; sr as usize];
        for (i, s) in samples.iter_mut().enumerate().skip((sr / 2) as usize) {
            let t = i as f32 / sr as f32;
            *s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.8;
        }
        write_pcm16_wav(&wav_path, sr, &samples).expect("write wav");
        let track = AudioTrack::load_wav(&wav_path).expect("load wav");
        assert_eq!(track.total_frames_30fps(), 30);
        let env = track.frame_envelope(0, 999);
        assert_eq!(
            env.len(),
            30,
            "1.0s WAV must clamp envelope to 30 frames (0..=29)"
        );
        assert!(env[2].rms < 0.01 && env[20].rms > 0.5);
        let _ = std::fs::remove_dir_all(&tmp);

        // 7. Corrupt / truncated RIFF rejection
        assert!(parse_wav(Path::new("bad.wav"), b"RIFF\xFF\x00\x00\x00WAVEfmt ").is_err());
    }

    #[test]
    fn mcp_jsonrpc_adversarial_protocol_and_validation() {
        let mut scene = Scene::default();

        // 1. UTF-8 BOM on line 1 + whitespace/empty line
        let bom_line = "\u{FEFF}{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\"}}";
        let resp = process_jsonrpc_line(&mut scene, bom_line).expect("response");
        assert_eq!(resp["result"]["serverInfo"]["name"], "miku-rust");
        assert!(process_jsonrpc_line(&mut scene, "   \t  ").is_none());

        // 2. Parse error (-32700) & Invalid Request (-32600)
        let bad_json = process_jsonrpc_line(&mut scene, "{not json").unwrap();
        assert_eq!(bad_json["error"]["code"], -32700);
        let bad_arr = process_jsonrpc_line(&mut scene, "[]").unwrap();
        assert_eq!(bad_arr["error"]["code"], -32600);
        let no_method = process_jsonrpc_line(&mut scene, r#"{"jsonrpc":"2.0","id":2}"#).unwrap();
        assert_eq!(no_method["error"]["code"], -32600);

        // 3. Notifications (any message without "id") MUST return None
        assert!(process_jsonrpc_line(
            &mut scene,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .is_none());
        assert!(process_jsonrpc_line(
            &mut scene,
            r#"{"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":99}}"#
        )
        .is_none());

        // 4. Request with explicit "id": null IS a request and receives a response
        let null_id =
            process_jsonrpc_line(&mut scene, r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)
                .unwrap();
        assert!(null_id["result"].is_object());

        // 5. Unknown method (-32601)
        let unk = process_jsonrpc_line(&mut scene, r#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#)
            .unwrap();
        assert_eq!(unk["error"]["code"], -32601);

        // 6. Tool errors before model load & invalid numeric/array inputs
        for (tool, args) in [
            ("unknown_tool", json!({})),
            ("set_bone_pose", json!({"bone": "センター"})),
            ("render_frame", json!({"output_path": "x.png"})),
            ("get_audio_envelope", json!({})),
            ("set_camera", json!({"yaw_deg": 1e100})), // overflows f32 -> rejected!
            ("set_camera", json!({"target": [1, 2]})), // wrong array len -> rejected!
        ] {
            let r = handle_jsonrpc_request(
                &mut scene,
                &json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":tool,"arguments":args}}),
            )
            .unwrap();
            assert_eq!(
                r["result"]["isError"], true,
                "expected isError=true for {tool}({args}), got {r}"
            );
        }
    }

    #[test]
    fn parse_real_vpd_syntax() {
        let sample = "Vocaloid Pose Data file\r\n\r\nmiku.osm;\t// parent\r\n1;\t// count\r\n\r\nBone0{センター\r\n  0.100000,0.200000,-0.300000;\t// trans\r\n  0.000000,0.000000,0.000000,1.000000;\t// quat\r\n}\r\n";
        let vpd = parse_vpd(sample).expect("parse VPD");
        assert_eq!(vpd.parent_model, "miku.osm");
        assert_eq!(vpd.bones.len(), 1);
    }

    #[test]
    fn full_shipped_mmd_multi_character_english_aliases_and_23tool_roundtrip() {
        let mmd_dir = Path::new(r"D:\Pidh-Project\MikuRust\reference\MMD_v932x64");
        let miku_path = mmd_dir.join(r"UserFile\Model\Miku_Hatsune_Ver2.pmd");
        if !miku_path.is_file() {
            return;
        }

        let tmp = std::env::temp_dir().join("miku_rust_v2_audit_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. All 13 shipped PMDs parse cleanly and load 100% of declared diffuse textures
        let mut parsed_pmds = 0usize;
        let mut mesh_pmds = 0usize;
        for entry in std::fs::read_dir(mmd_dir.join(r"UserFile\Model")).unwrap() {
            let p = entry.unwrap().path();
            if p.extension().and_then(|e| e.to_str()) == Some("pmd") {
                let m = MmdModel::load(&p).expect("load shipped PMD");
                assert!(!m.bones.is_empty());
                for mat in &m.materials {
                    if let Some(tp) = &mat.texture_path {
                        assert!(
                            m.textures.contains_key(tp),
                            "missing declared texture {} for {}",
                            tp.display(),
                            p.display()
                        );
                    }
                }
                if !m.vertices.is_empty() {
                    mesh_pmds += 1;
                }
                parsed_pmds += 1;
            }
        }
        assert_eq!(parsed_pmds, 13);
        assert_eq!(mesh_pmds, 12);

        // 2. Render 0-vertex Dammy_Bone.pmd AND multi-texture Luka_Megurine.pmd without panic
        let mut dummy_scene = Scene::default();
        dummy_scene
            .load_model(&mmd_dir.join(r"UserFile\Model\Dammy_Bone.pmd"))
            .unwrap();
        dummy_scene.camera.width = 128;
        dummy_scene.camera.height = 128;
        let dummy_stats = render_scene_to_png(&dummy_scene, &tmp.join("dummy.png")).unwrap();
        assert_eq!(dummy_stats.triangles_total, 0);

        let first_vpd = std::fs::read_dir(mmd_dir.join(r"UserFile\Pose"))
            .unwrap()
            .filter_map(|e| e.ok().map(|d| d.path()))
            .find(|p| p.extension().and_then(|s| s.to_str()) == Some("vpd"))
            .expect("shipped VPD file");
        let mut luka_scene = Scene::default();
        luka_scene
            .load_model(&mmd_dir.join(r"UserFile\Model\Luka_Megurine.pmd"))
            .unwrap();
        assert_eq!(luka_scene.model.as_ref().unwrap().textures.len(), 2);
        luka_scene.load_vpd(&first_vpd).unwrap();
        luka_scene.camera.width = 160;
        luka_scene.camera.height = 160;
        let luka_stats = render_scene_to_png(&luka_scene, &tmp.join("luka.png")).unwrap();
        assert!(luka_stats.triangles_drawn > 5000);

        // 3. Verify fixed is_ik flag: knee_L is NOT effector, leg IK_L IS effector
        let miku = MmdModel::load(&miku_path).unwrap();
        let knee_idx = miku.find_bone("左ひざ").unwrap();
        let leg_ik_idx = miku.find_bone("左足ＩＫ").unwrap();
        assert!(!miku.bones[knee_idx].is_ik);
        assert!(miku.bones[leg_ik_idx].is_ik);

        // 4. Full MCP 23-tool workflow + English alias resolution + zero-quat/bad-range validation
        let mut scene = Scene::default();
        let list = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 23);

        let load = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"load_model","arguments":{"path": miku_path.to_str().unwrap()}}}),
        )
        .unwrap();
        assert_eq!(load["result"]["isError"], false);

        // Zero-length quaternion & start_frame > end_frame must return isError=true
        let zero_q = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":90,"method":"tools/call","params":{"name":"set_bone_pose","arguments":{"bone":"arm_L","quaternion":[0,0,0,0]}}}),
        )
        .unwrap();
        assert_eq!(zero_q["result"]["isError"], true);
        let bad_seq = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":91,"method":"tools/call","params":{"name":"render_sequence","arguments":{"output_dir":tmp.to_str().unwrap(),"start_frame":10,"end_frame":5}}}),
        )
        .unwrap();
        assert_eq!(bad_seq["result"]["isError"], true);

        // Empty-timeline pose snapshot export_vmd + export_vpd round-trip
        scene
            .set_bone_pose("arm_L", None, Some([0.0, 0.0, 25.0]), None)
            .unwrap();
        let snap_vmd = tmp.join("snap.vmd");
        let snap_vpd = tmp.join("snap.vpd");
        assert_eq!(scene.export_vmd(&snap_vmd, 5).unwrap(), (1, 0, 0));
        assert_eq!(scene.export_vpd(&snap_vpd).unwrap(), 1);
        scene.reset_pose();
        assert_eq!(scene.load_vpd(&snap_vpd).unwrap(), (1, 1));
        scene.reset_pose();

        // English alias round-trip: insert_bone_keyframe("arm_L") -> list_keyframes("arm_L") -> delete_keyframe("arm_L")
        for (id, tool, args) in [
            (
                3,
                "insert_bone_keyframe",
                json!({"bone":"arm_L","frame":0,"euler_deg":[0,0,0]}),
            ),
            (
                4,
                "insert_bone_keyframe",
                json!({"bone":"arm_L","frame":20,"euler_deg":[0,0,45],"bezier":[32,0,95,127]}),
            ),
            (
                5,
                "insert_morph_keyframe",
                json!({"morph":"笑い","frame":0,"weight":0.0}),
            ),
            (
                6,
                "insert_morph_keyframe",
                json!({"morph":"笑い","frame":20,"weight":1.0}),
            ),
            (
                7,
                "insert_camera_keyframe",
                json!({"frame":0,"yaw_deg":-10,"pitch_deg":5,"distance":38}),
            ),
            (
                8,
                "insert_camera_keyframe",
                json!({"frame":20,"yaw_deg":15,"pitch_deg":8,"distance":34}),
            ),
        ] {
            let r = handle_jsonrpc_request(
                &mut scene,
                &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}}),
            )
            .unwrap();
            assert_eq!(r["result"]["isError"], false, "tool {tool} failed: {r}");
        }

        let lk_en = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":80,"method":"tools/call","params":{"name":"list_keyframes","arguments":{"track":"bone","name":"arm_L"}}}),
        )
        .unwrap();
        assert_eq!(
            lk_en["result"]["structuredContent"]["count"], 2,
            "list_keyframes must resolve English bone alias 'arm_L' to '左腕'"
        );

        // Verify midpoint evaluation clears stale poses and applies camera track
        let _ = scene.set_bone_pose("右腕", None, Some([0.0, 0.0, -30.0]), None);
        let sf = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"set_frame","arguments":{"frame":10}}}),
        )
        .unwrap();
        assert_eq!(sf["result"]["structuredContent"]["camera_applied"], true);
        let right_arm_idx = scene.model.as_ref().unwrap().find_bone("右腕").unwrap();
        assert!(!scene.bone_poses.contains_key(&right_arm_idx));

        // Export multi-keyframe VMD and verify shifted 64-byte interpolation rows
        let vmd_path = tmp.join("timeline_test.vmd");
        let wav_path = tmp.join("beat.wav");
        let seq_dir = tmp.join("seq");
        write_pcm16_wav(&wav_path, 44100, &vec![0.25f32; 44100]).unwrap();

        let exp = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"export_vmd","arguments":{"path": vmd_path.to_str().unwrap()}}}),
        )
        .unwrap();
        assert_eq!(exp["result"]["isError"], false);
        let vmd_back = load_vmd(&vmd_path).unwrap();
        assert_eq!(vmd_back.bone_frames.len(), 2);
        // Verify row 3 (Rot channel @ offset 48) in exported VMD is populated for MikuMikuDance.exe!
        let f20 = vmd_back.bone_frames.iter().find(|k| k.frame == 20).unwrap();
        assert_eq!(
            [
                f20.interpolation[48],
                f20.interpolation[52],
                f20.interpolation[56],
                f20.interpolation[60]
            ],
            [32, 0, 95, 127]
        );

        // Load audio + verify exact 30-frame envelope + render 3-frame sequence
        let _ = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"load_audio","arguments":{"path": wav_path.to_str().unwrap()}}}),
        )
        .unwrap();
        let env_resp = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":110,"method":"tools/call","params":{"name":"get_audio_envelope","arguments":{}}}),
        )
        .unwrap();
        assert_eq!(env_resp["result"]["structuredContent"]["count"], 30);

        let _ = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"set_camera","arguments":{"width":200,"height":240}}}),
        );
        let seq = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"render_sequence","arguments":{"output_dir": seq_dir.to_str().unwrap(), "start_frame": 0, "end_frame": 20, "step": 10}}}),
        )
        .unwrap();
        assert_eq!(seq["result"]["structuredContent"]["frames_rendered"], 3);
        assert!(seq_dir.join("frame_00002.png").is_file());

        // Delete keyframe via English bone alias
        let del = handle_jsonrpc_request(
            &mut scene,
            &json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"delete_keyframe","arguments":{"track":"bone","name":"arm_L","frame":20}}}),
        )
        .unwrap();
        assert_eq!(del["result"]["structuredContent"]["removed"], true);

        // Verify all 4 shipped VPD files load cleanly
        let mut vpd_count = 0usize;
        for entry in std::fs::read_dir(mmd_dir.join(r"UserFile\Pose")).unwrap() {
            let p = entry.unwrap().path();
            if p.extension().and_then(|e| e.to_str()) == Some("vpd") {
                let vpd = load_vpd(&p).unwrap();
                assert_eq!(vpd.bones.len(), 14);
                vpd_count += 1;
            }
        }
        assert_eq!(vpd_count, 4);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
