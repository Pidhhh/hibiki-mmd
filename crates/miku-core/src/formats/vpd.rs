use anyhow::{bail, Context, Result};
use encoding_rs::SHIFT_JIS;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VpdBonePose {
    pub bone_name: String,
    pub translation: [f32; 3],
    pub quaternion: [f32; 4], // [x, y, z, w]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VpdFile {
    pub parent_model: String,
    pub bones: Vec<VpdBonePose>,
}

pub fn load_vpd(path: &Path) -> Result<VpdFile> {
    let raw = std::fs::read(path)
        .with_context(|| format!("failed to read VPD file {}", path.display()))?;
    let text = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&raw[3..]).into_owned()
    } else if let Ok(s) = std::str::from_utf8(&raw) {
        s.to_string()
    } else {
        let (decoded, _, _) = SHIFT_JIS.decode(&raw);
        decoded.into_owned()
    };
    parse_vpd(&text).with_context(|| format!("failed to parse VPD file {}", path.display()))
}

fn strip_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or("").trim()
}

fn parse_floats(line: &str, expected: usize) -> Result<Vec<f32>> {
    let trimmed = strip_comment(line).trim_end_matches(';').trim();
    let vals: Vec<f32> = trimmed
        .split(',')
        .map(|part| part.trim().parse::<f32>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("invalid float list in VPD line: {line}"))?;
    if vals.len() != expected {
        bail!("expected {expected} floats in VPD line, got {}", vals.len());
    }
    if vals.iter().any(|v| !v.is_finite()) {
        bail!("non-finite float in VPD line: {line}");
    }
    Ok(vals)
}

pub fn parse_vpd(text: &str) -> Result<VpdFile> {
    let mut lines = text
        .lines()
        .map(strip_comment)
        .filter(|l| !l.is_empty())
        .peekable();

    let header = lines.next().context("empty VPD file")?;
    if !header.starts_with("Vocaloid Pose Data file") {
        bail!("unexpected VPD header: {header}");
    }

    let parent_model = lines
        .next()
        .context("missing parent model line in VPD")?
        .trim_end_matches(';')
        .trim()
        .to_string();

    let _declared_count: usize = lines
        .next()
        .context("missing bone count line in VPD")?
        .trim_end_matches(';')
        .trim()
        .parse()
        .context("invalid VPD bone count")?;

    let mut bones = Vec::new();
    while let Some(line) = lines.next() {
        if let Some(brace_pos) = line.find('{') {
            let bone_name = line[brace_pos + 1..].trim().to_string();
            let trans_line = lines
                .next()
                .context("missing translation line in VPD bone block")?;
            let quat_line = lines
                .next()
                .context("missing quaternion line in VPD bone block")?;
            let close_line = lines
                .next()
                .context("missing closing '}' in VPD bone block")?;
            if close_line != "}" {
                bail!("expected '}}' closing VPD bone block, got '{close_line}'");
            }
            let t = parse_floats(trans_line, 3)?;
            let q = parse_floats(quat_line, 4)?;
            bones.push(VpdBonePose {
                bone_name,
                translation: [t[0], t[1], t[2]],
                quaternion: [q[0], q[1], q[2], q[3]],
            });
        }
    }

    Ok(VpdFile {
        parent_model,
        bones,
    })
}

pub fn save_vpd(path: &Path, vpd: &VpdFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut out = String::new();
    out.push_str("Vocaloid Pose Data file\r\n\r\n");
    out.push_str(&format!("{};\t\t// parent model\r\n", vpd.parent_model));
    out.push_str(&format!(
        "{};\t\t\t// total pose bones\r\n\r\n",
        vpd.bones.len()
    ));
    for (idx, b) in vpd.bones.iter().enumerate() {
        out.push_str(&format!("Bone{}{{{}\r\n", idx, b.bone_name));
        out.push_str(&format!(
            "  {:.6},{:.6},{:.6};\t\t// trans x,y,z\r\n",
            b.translation[0], b.translation[1], b.translation[2]
        ));
        out.push_str(&format!(
            "  {:.6},{:.6},{:.6},{:.6};\t// Quaternion x,y,z,w\r\n",
            b.quaternion[0], b.quaternion[1], b.quaternion[2], b.quaternion[3]
        ));
        out.push_str("}\r\n\r\n");
    }
    let (encoded, _, _) = SHIFT_JIS.encode(&out);
    std::fs::write(path, encoded.as_ref())
        .with_context(|| format!("failed to write VPD file {}", path.display()))
}
