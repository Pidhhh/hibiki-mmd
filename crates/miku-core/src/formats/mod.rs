pub mod pmd;
pub mod pmx;
pub mod vmd;
pub mod vpd;

use anyhow::{bail, Result};
use encoding_rs::SHIFT_JIS;

pub(crate) struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        if len > self.remaining() {
            bail!(
                "unexpected EOF at offset {} (requested {} bytes, {} remaining)",
                self.pos,
                len,
                self.remaining()
            );
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    pub fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    pub fn read_u32(&mut self) -> Result<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_bytes(4)?;
        let val = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if !val.is_finite() {
            return Ok(0.0);
        }
        Ok(val)
    }

    pub fn read_vec2(&mut self) -> Result<[f32; 2]> {
        Ok([self.read_f32()?, self.read_f32()?])
    }

    pub fn read_vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    pub fn read_vec4(&mut self) -> Result<[f32; 4]> {
        Ok([
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ])
    }

    pub fn read_sjis_fixed(&mut self, len: usize) -> Result<String> {
        let raw = self.read_bytes(len)?;
        Ok(decode_sjis_cstr(raw))
    }

    pub fn read_index_signed(&mut self, size: u8) -> Result<i32> {
        match size {
            1 => Ok(self.read_i8()? as i32),
            2 => Ok(self.read_i16()? as i32),
            4 => self.read_i32(),
            other => bail!("invalid signed index size {other}"),
        }
    }

    pub fn read_vertex_index(&mut self, size: u8) -> Result<u32> {
        match size {
            1 => Ok(self.read_u8()? as u32),
            2 => Ok(self.read_u16()? as u32),
            4 => {
                let v = self.read_i32()?;
                if v < 0 {
                    bail!("negative vertex index {v}");
                }
                Ok(v as u32)
            }
            other => bail!("invalid vertex index size {other}"),
        }
    }
}

pub fn decode_sjis_cstr(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let (decoded, _, _) = SHIFT_JIS.decode(&raw[..end]);
    decoded.into_owned()
}

/// Encode `text` into a fixed-length NUL-padded Shift-JIS buffer without splitting
/// multi-byte characters across the byte limit or emitting HTML numeric entities for unmappable chars.
pub fn encode_sjis_fixed(text: &str, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    let mut written = 0usize;
    let mut char_buf = [0u8; 4];

    for ch in text.chars() {
        let s = ch.encode_utf8(&mut char_buf);
        let (encoded, _, had_errors) = SHIFT_JIS.encode(s);
        let bytes: &[u8] = if had_errors { b"?" } else { encoded.as_ref() };
        if written + bytes.len() > len {
            break;
        }
        out[written..written + bytes.len()].copy_from_slice(bytes);
        written += bytes.len();
    }
    out
}
