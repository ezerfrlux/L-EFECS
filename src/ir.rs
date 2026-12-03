//! WAV / impulse-response handling for the CAB block.
//!
//! The pedal stores 2048 int24 samples at 44.1 kHz, independently of the
//! source WAV. M-EFCS resamples with a Kaiser-windowed sinc (beta 8.6, ±24
//! taps, cutoff `min(1, dst/src)`, normalised by the sum of the in-range
//! weights), rounds to int24 and keeps the first 2048 samples. This mirrors
//! `WaveUtils.resample` and `upload.py::ir_to_pedal` byte for byte.

use anyhow::{bail, Context, Result};
use std::path::Path;

pub const IR_RATE: u32 = 44_100;
pub const IR_LEN: usize = 2048;
const KAISER_BETA: f64 = 8.6;
const KAISER_HALF: i64 = 24;
const INT24_SCALE: f64 = 8_388_608.0; // 2^23

/// A decoded WAV: mono samples in 24-bit integer units plus the source rate.
#[derive(Debug, Clone)]
pub struct Wav {
    pub samples: Vec<i32>,
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
}

impl Wav {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("no se pudo leer {}", path.display()))?;
        Self::parse(&bytes).with_context(|| format!("{} no es un WAV válido", path.display()))
    }

    /// PCM 16/24/32-bit or float 32/64-bit (also WAVE_FORMAT_EXTENSIBLE).
    /// Multi-channel files are averaged to mono.
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            bail!("no es un archivo RIFF/WAVE");
        }

        let mut i = 12usize;
        let mut fmt: Option<&[u8]> = None;
        let mut data: Option<&[u8]> = None;
        while i + 8 <= b.len() {
            let id = &b[i..i + 4];
            let n = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
            let start = i + 8;
            let end = start
                .checked_add(n)
                .ok_or_else(|| anyhow::anyhow!("chunk enorme"))?;
            if end > b.len() {
                bail!("chunk truncado");
            }
            if id == b"fmt " {
                fmt = Some(&b[start..end]);
            } else if id == b"data" {
                data = Some(&b[start..end]);
            }
            i = end + (n & 1);
        }

        let fmt = fmt.ok_or_else(|| anyhow::anyhow!("falta el chunk fmt"))?;
        let data = data.ok_or_else(|| anyhow::anyhow!("falta el chunk data"))?;
        if fmt.len() < 16 {
            bail!("fmt demasiado corto");
        }

        let mut tag = u16::from_le_bytes([fmt[0], fmt[1]]);
        let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
        let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
        let block_align = u16::from_le_bytes([fmt[12], fmt[13]]) as usize;
        let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
        if tag == 0xFFFE {
            if fmt.len() < 26 {
                bail!("fmt extensible truncado");
            }
            tag = u16::from_le_bytes([fmt[24], fmt[25]]);
        }
        if channels == 0 || block_align == 0 || rate == 0 {
            bail!("fmt inválido (channels/rate/block_align en cero)");
        }

        let width = bits as usize / 8;
        if width == 0 || block_align < width * channels as usize {
            bail!("ancho de muestra inválido ({bits} bits)");
        }
        let frames = data.len() / block_align;
        let mut samples = Vec::with_capacity(frames);

        for f in 0..frames {
            let mut acc = 0.0f64;
            for c in 0..channels as usize {
                let o = f * block_align + c * width;
                let s = &data[o..o + width];
                let v = match tag {
                    1 => match width {
                        2 => i16::from_le_bytes([s[0], s[1]]) as f64 * 256.0,
                        3 => i24_le(s) as f64,
                        4 => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 / 256.0,
                        _ => bail!("PCM de {bits} bits no soportado"),
                    },
                    3 => match width {
                        4 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 * INT24_SCALE,
                        8 => {
                            f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
                                * INT24_SCALE
                        }
                        _ => bail!("float de {bits} bits no soportado"),
                    },
                    _ => bail!("formato WAV {tag}/{bits} no soportado"),
                };
                acc += v;
            }
            let v = acc / channels as f64;
            samples.push(clamp_int24(v.round_ties_even()));
        }

        Ok(Self {
            samples,
            rate,
            channels,
            bits,
        })
    }
}

fn i24_le(s: &[u8]) -> i32 {
    let v = (s[0] as i32) | ((s[1] as i32) << 8) | ((s[2] as i32) << 16);
    if v & 0x0080_0000 != 0 {
        v | !0x00FF_FFFF
    } else {
        v
    }
}

fn clamp_int24(v: f64) -> i32 {
    v.clamp(-INT24_SCALE, INT24_SCALE - 1.0) as i32
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        let p = std::f64::consts::PI * x;
        p.sin() / p
    }
}

/// Modified Bessel function of the first kind, order 0 (`numpy.i0`).
fn bessel_i0(x: f64) -> f64 {
    let y = x * x / 4.0;
    let mut term = 1.0f64;
    let mut sum = 1.0f64;
    let mut k = 1.0f64;
    while term.abs() > 1e-18 * sum.abs() && k < 200.0 {
        term *= y / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Resample mono int24 samples to 44.1 kHz and keep the first 2048.
pub fn resample_to_pedal(samples: &[i32], rate: u32) -> Result<Vec<i32>> {
    if rate == 0 {
        bail!("frecuencia de muestreo inválida");
    }
    let x: Vec<f64> = samples.iter().map(|&v| v as f64 / INT24_SCALE).collect();
    let ratio = rate as f64 / IR_RATE as f64;
    let fc = (IR_RATE as f64 / rate as f64).min(1.0);
    let i0_beta = bessel_i0(KAISER_BETA);
    let w = KAISER_HALF as f64;

    let mut out = Vec::with_capacity(IR_LEN);
    for n in 0..IR_LEN {
        let t = n as f64 * ratio;
        let base = t.floor() as i64;
        let mut num = 0.0f64;
        let mut den = 0.0f64;

        for k in -KAISER_HALF..=KAISER_HALF + 1 {
            let ks = base + k;
            let d = t - ks as f64;
            if d.abs() >= w {
                continue;
            }
            let a = d / w;
            let win = bessel_i0(KAISER_BETA * (1.0 - a * a).max(0.0).sqrt()) / i0_beta;
            let h = sinc(fc * d) * win;
            if ks >= 0 && (ks as usize) < x.len() {
                num += x[ks as usize] * h;
                den += h;
            }
        }

        let y = if den != 0.0 { num / den } else { 0.0 };
        out.push(clamp_int24((y * INT24_SCALE).round_ties_even()));
    }
    Ok(out)
}

/// The 20-byte CAB header (`CAB\0` + name + `01` + level).
pub fn cab_header(name: &str, level: u8) -> Result<Vec<u8>> {
    if level > 100 {
        bail!("CAB Level debe estar entre 0 y 100");
    }
    let name = crate::nam::name_field(name)?;
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(b"CAB\0");
    out.extend_from_slice(&name);
    out.push(1);
    out.push(level);
    Ok(out)
}

/// Full CAB blob: 20-byte header + 2048 int24 LE samples.
pub fn cab_blob(pcm: &[i32], name: &str, level: u8) -> Result<Vec<u8>> {
    if pcm.len() != IR_LEN {
        bail!("el IR debe tener {IR_LEN} muestras, tiene {}", pcm.len());
    }
    let mut out = cab_header(name, level)?;
    out.reserve(IR_LEN * 3);
    for &v in pcm {
        let v = v.clamp(-8_388_608, 8_388_607);
        out.push((v & 0xFF) as u8);
        out.push(((v >> 8) & 0xFF) as u8);
        out.push(((v >> 16) & 0xFF) as u8);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(fmt_tag: u16, bits: u16, ch: u16, rate: u32, frames: &[Vec<u8>]) -> Vec<u8> {
        let data: Vec<u8> = frames.iter().flatten().copied().collect();
        let blk = ch * bits / 8;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&fmt_tag.to_le_bytes());
        out.extend_from_slice(&ch.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * blk as u32).to_le_bytes());
        out.extend_from_slice(&blk.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn reads_float_stereo_as_mono_int24() {
        let f = wav(
            3,
            32,
            2,
            48_000,
            &[
                [0.5f32, 0.25]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect(),
                [-1.0f32, -1.0]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect(),
            ],
        );
        let w = Wav::parse(&f).unwrap();
        assert_eq!(w.rate, 48_000);
        assert_eq!(w.samples[0], (0.375 * INT24_SCALE).round_ties_even() as i32);
        assert_eq!(w.samples[1], -8_388_608);
    }

    #[test]
    fn reads_int16_and_scales_to_int24() {
        let f = wav(1, 16, 1, 48_000, &[16384i16.to_le_bytes().to_vec()]);
        assert_eq!(Wav::parse(&f).unwrap().samples, vec![16384 << 8]);
    }

    #[test]
    fn cab_blob_is_header_plus_6144_bytes() {
        let pcm = vec![0i32; IR_LEN];
        let blob = cab_blob(&pcm, "V30_ev_mix_b", 50).unwrap();
        assert_eq!(blob.len(), 20 + IR_LEN * 3);
        assert_eq!(&blob[..4], b"CAB\0");
        assert_eq!(&blob[18..20], &[1, 50]);
    }

    #[test]
    fn resamples_to_exactly_2048() {
        let pcm: Vec<i32> = (0..3000).map(|i| ((i % 100) - 50) * 1000).collect();
        let out = resample_to_pedal(&pcm, 48_000).unwrap();
        assert_eq!(out.len(), IR_LEN);
        assert!(out.iter().any(|&v| v != 0));
    }
}
