//! Zero-dependency RIFF/WAV audio parser & 30 fps frame-envelope analyzer.
//!
//! Supports PCM (8/16/24/32-bit) and IEEE 32-bit float WAV files, downmixing
//! multi-channel audio to normalized mono floats in [-1.0, 1.0] for timeline sync.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MMD_FPS: f32 = 30.0;
const MAX_WAV_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioFrameEnergy {
    pub frame: u32,
    pub time_sec: f32,
    pub rms: f32,
    pub peak: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioInfo {
    pub path: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub format_tag: u16,
    pub sample_frames: usize,
    pub duration_sec: f32,
    pub total_frames_30fps: u32,
}

#[derive(Debug, Clone)]
pub struct AudioTrack {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub format_tag: u16,
    /// Downmixed mono samples in [-1.0, 1.0]
    pub mono_samples: Vec<f32>,
}

impl AudioTrack {
    pub fn load_wav(path: &Path) -> Result<Self> {
        let meta = std::fs::metadata(path)
            .with_context(|| format!("failed to stat WAV file {}", path.display()))?;
        if meta.len() as usize > MAX_WAV_BYTES {
            bail!("WAV file exceeds {} byte safety bound", MAX_WAV_BYTES);
        }
        let bytes = std::fs::read(path)
            .with_context(|| format!("failed to read WAV file {}", path.display()))?;
        parse_wav(path, &bytes)
            .with_context(|| format!("failed to parse WAV file {}", path.display()))
    }

    pub fn duration_sec(&self) -> f32 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        self.mono_samples.len() as f32 / self.sample_rate as f32
    }

    pub fn total_frames_30fps(&self) -> u32 {
        (self.duration_sec() * MMD_FPS).ceil().max(0.0) as u32
    }

    pub fn info(&self) -> AudioInfo {
        AudioInfo {
            path: self.path.display().to_string(),
            sample_rate: self.sample_rate,
            channels: self.channels,
            bits_per_sample: self.bits_per_sample,
            format_tag: self.format_tag,
            sample_frames: self.mono_samples.len(),
            duration_sec: self.duration_sec(),
            total_frames_30fps: self.total_frames_30fps(),
        }
    }

    pub fn frame_to_time_sec(frame: f32) -> f32 {
        frame.max(0.0) / MMD_FPS
    }

    pub fn time_sec_to_frame(time_sec: f32) -> f32 {
        time_sec.max(0.0) * MMD_FPS
    }

    /// Compute per-frame RMS and peak amplitude for frames `[start_frame..=end_frame]` at 30 fps.
    pub fn frame_envelope(&self, start_frame: u32, end_frame: u32) -> Vec<AudioFrameEnergy> {
        if self.mono_samples.is_empty() || self.sample_rate == 0 {
            return Vec::new();
        }
        let last_frame = self.total_frames_30fps().saturating_sub(1);
        let hi = end_frame.min(last_frame);
        if start_frame > hi {
            return Vec::new();
        }
        let samples_per_frame = self.sample_rate as f64 / MMD_FPS as f64;
        let mut out = Vec::with_capacity((hi - start_frame + 1) as usize);

        for frame in start_frame..=hi {
            let s0 = ((frame as f64) * samples_per_frame).floor() as usize;
            let s1 = (((frame + 1) as f64) * samples_per_frame)
                .ceil()
                .max(s0 as f64 + 1.0) as usize;
            let s0 = s0.min(self.mono_samples.len());
            let s1 = s1.min(self.mono_samples.len());

            if s0 >= s1 {
                out.push(AudioFrameEnergy {
                    frame,
                    time_sec: Self::frame_to_time_sec(frame as f32),
                    rms: 0.0,
                    peak: 0.0,
                });
                continue;
            }
            let slice = &self.mono_samples[s0..s1];
            let mut sum_sq = 0.0f64;
            let mut peak = 0.0f32;
            for &v in slice {
                let a = v.abs();
                if a > peak {
                    peak = a;
                }
                sum_sq += (v as f64) * (v as f64);
            }
            let rms = (sum_sq / slice.len() as f64).sqrt() as f32;
            out.push(AudioFrameEnergy {
                frame,
                time_sec: Self::frame_to_time_sec(frame as f32),
                rms,
                peak,
            });
        }
        out
    }
}

pub fn parse_wav(path: &Path, data: &[u8]) -> Result<AudioTrack> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        bail!("not a valid RIFF/WAVE file");
    }

    let mut pos = 12usize;
    let mut format_tag: Option<u16> = None;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut pcm_bytes: Option<&[u8]> = None;

    while pos + 8 <= data.len() {
        let chunk_id = &data[pos..pos + 4];
        let chunk_size =
            u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
                as usize;
        pos += 8;
        if pos + chunk_size > data.len() {
            bail!("truncated WAV chunk {:?}", chunk_id);
        }
        let body = &data[pos..pos + chunk_size];

        if chunk_id == b"fmt " {
            if body.len() < 16 {
                bail!("WAV fmt chunk too small ({} bytes)", body.len());
            }
            let raw_tag = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]);
            sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits_per_sample = u16::from_le_bytes([body[14], body[15]]);
            // Handle WAVE_FORMAT_EXTENSIBLE (0xFFFE) subformat tag
            let resolved_tag = if raw_tag == 0xFFFE && body.len() >= 26 {
                u16::from_le_bytes([body[24], body[25]])
            } else {
                raw_tag
            };
            format_tag = Some(resolved_tag);
        } else if chunk_id == b"data" {
            pcm_bytes = Some(body);
        }

        // RIFF chunks are word-aligned (2 bytes)
        pos += chunk_size + (chunk_size & 1);
    }

    let format_tag = format_tag.context("WAV missing fmt chunk")?;
    let pcm = pcm_bytes.context("WAV missing data chunk")?;
    if channels == 0 || sample_rate == 0 {
        bail!("invalid WAV channels={channels} or sample_rate={sample_rate}");
    }

    let bytes_per_sample = (bits_per_sample / 8) as usize;
    if bytes_per_sample == 0 {
        bail!("invalid WAV bits_per_sample={bits_per_sample}");
    }
    let frame_stride = bytes_per_sample * (channels as usize);
    let sample_frames = pcm.len() / frame_stride;
    let mut mono_samples = Vec::with_capacity(sample_frames);

    for f in 0..sample_frames {
        let base = f * frame_stride;
        let mut acc = 0.0f32;
        for ch in 0..(channels as usize) {
            let off = base + ch * bytes_per_sample;
            let s = match (format_tag, bits_per_sample) {
                (1, 8) => (pcm[off] as f32 - 128.0) / 128.0,
                (1, 16) => i16::from_le_bytes([pcm[off], pcm[off + 1]]) as f32 / 32768.0,
                (1, 24) => {
                    let sign = if pcm[off + 2] & 0x80 != 0 { 0xFF } else { 0x00 };
                    let val = i32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], sign]);
                    val as f32 / 8_388_608.0
                }
                (1, 32) => {
                    let val =
                        i32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], pcm[off + 3]]);
                    (val as f64 / 2_147_483_648.0) as f32
                }
                (3, 32) => {
                    let val =
                        f32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], pcm[off + 3]]);
                    if val.is_finite() {
                        val.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }
                }
                (tag, bits) => bail!("unsupported WAV format tag={tag}, bits={bits}"),
            };
            acc += s;
        }
        mono_samples.push(acc / channels as f32);
    }

    Ok(AudioTrack {
        path: path.to_path_buf(),
        sample_rate,
        channels,
        bits_per_sample,
        format_tag,
        mono_samples,
    })
}

/// Write a 16-bit PCM mono WAV file (useful for tests & audio utilities).
pub fn write_pcm16_wav(path: &Path, sample_rate: u32, samples: &[f32]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut buf = Vec::with_capacity((44 + data_bytes) as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        buf.extend_from_slice(&q.to_le_bytes());
    }
    std::fs::write(path, &buf)
        .with_context(|| format!("failed to write WAV file {}", path.display()))
}
