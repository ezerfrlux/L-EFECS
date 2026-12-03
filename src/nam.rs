//! NAM A2 (.nam) parsing and the 7836-byte blob the MK-300 accepts.
//!
//! M-EFCS turns an A2 `SlimmableContainer` into the pedal's native NAM blob:
//! it keeps the A2-Lite submodel (`submodels[0]`, 3 channels / 1871 weights),
//! transposes every matrix to tap-major column-major order, appends the
//! `BEND` marker, 12 zero bytes and the 69-float zero-input steady state.
//!
//! The layout is documented in `jpfaria/mvave` (`docs/protocol.md`, `upload.py`)
//! and was decompiled from M-EFCS's `utils/nam_a2_lite_exporter.dart`.

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::Path;

/// Fixed field size of the pedal name tables (13 chars + NUL).
pub const NAME_LEN: usize = 14;
/// Size of a NAM blob for an A2-Lite capture.
pub const BLOB_LEN: usize = 7836;

const WEIGHTS: usize = 1871;
const LAYERS: usize = 23;
const CHANNELS: usize = 3;
const BOTTLENECK: usize = 3;
const HEAD_KERNEL: usize = 16;

/// The 9 float constants of `NamA2LiteExporter._writeHeader`.
const HEADER_BYTES: [u8; 6] = [100, 150, 80, 40, 0, 0];
const HEADER_FLOATS: [f32; 9] = [150.0, -20.0, 20.0, 425.0, -15.0, 15.0, 1800.0, -10.0, 10.0];

#[derive(Debug, Clone)]
struct LayerSplit {
    k: usize,
    conv_w: Vec<usize>,
    conv_b: Vec<usize>,
    mix: Vec<usize>,
    l1: Vec<usize>,
    l1_b: Vec<usize>,
}

#[derive(Debug, Clone)]
struct Split {
    rechannel: Vec<usize>,
    layers: Vec<LayerSplit>,
    head_w: Vec<usize>,
    tail: Vec<usize>,
}

/// A validated A2-Lite capture: the raw JSON weights plus the derived layout.
#[derive(Debug, Clone)]
pub struct NamModel {
    weights: Vec<f64>,
    split: Split,
}

impl NamModel {
    /// Parse and validate a `.nam` file (JSON).
    pub fn parse_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("no se pudo leer {}", path.display()))?;
        Self::parse_json(&text)
            .with_context(|| format!("{} no es un NAM A2 válido", path.display()))
    }

    pub fn parse_json(text: &str) -> Result<Self> {
        let root: Value = serde_json::from_str(text).context("JSON inválido")?;
        Self::from_value(&root)
    }

    fn from_value(root: &Value) -> Result<Self> {
        if root.get("architecture").and_then(Value::as_str) != Some("SlimmableContainer") {
            bail!("no es un SlimmableContainer (¿NAM A1?)");
        }

        let sub = root
            .get("config")
            .and_then(|c| c.get("submodels"))
            .and_then(Value::as_array)
            .and_then(|s| s.first())
            .ok_or_else(|| anyhow::anyhow!("falta config.submodels[0]"))?;
        let sm = sub
            .get("model")
            .ok_or_else(|| anyhow::anyhow!("falta config.submodels[0].model"))?;

        if sm.get("architecture").and_then(Value::as_str) != Some("WaveNet") {
            bail!("el submodelo no es WaveNet");
        }

        let cfg = sm
            .get("config")
            .ok_or_else(|| anyhow::anyhow!("el submodelo no tiene config"))?;
        let layers = cfg
            .get("layers")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("falta config.layers"))?;
        if layers.len() != 1 {
            bail!("A2-Lite espera 1 capa WaveNet, hay {}", layers.len());
        }
        let la = &layers[0];

        let channels = as_usize(la, "channels")?;
        let bottleneck = as_usize(la, "bottleneck")?;
        if channels != CHANNELS || bottleneck != BOTTLENECK {
            bail!("no es A2-Lite: channels={channels}, bottleneck={bottleneck} (esperado 3/3)");
        }

        let kernels = as_u64_array(la.get("kernel_sizes"))?;
        let mut expected: Vec<u64> = vec![6; 14];
        expected.extend([15, 15]);
        expected.extend(vec![6; 7]);
        if kernels != expected {
            bail!("kernel_sizes no coincide con A2-Lite");
        }

        let head_k = la
            .get("head")
            .and_then(|h| h.get("kernel_size"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        if head_k != HEAD_KERNEL {
            bail!("head.kernel_size = {head_k}, esperado {HEAD_KERNEL}");
        }

        // The pedal only knows the plain LeakyReLU(0.01) network without gating.
        if let Some(gating) = la.get("gating_mode").and_then(Value::as_array) {
            if gating.len() != LAYERS || gating.iter().any(|g| g.as_str() != Some("none")) {
                bail!("gating_mode distinto de A2-Lite");
            }
        }
        if let Some(acts) = la.get("activation").and_then(Value::as_array) {
            if acts.len() != LAYERS {
                bail!("activation no tiene {LAYERS} entradas");
            }
            for a in acts {
                let slope = a.get("negative_slope").and_then(Value::as_f64);
                if a.get("type").and_then(Value::as_str) != Some("LeakyReLU")
                    || !matches!(slope, Some(s) if (s - 0.01).abs() < 1e-12)
                {
                    bail!("activación distinta de LeakyReLU(0.01)");
                }
            }
        }

        let weights = sm
            .get("weights")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("falta weights"))?
            .iter()
            .enumerate()
            .map(|(i, w)| {
                w.as_f64()
                    .ok_or_else(|| anyhow::anyhow!("weights[{i}] no es un número"))
            })
            .collect::<Result<Vec<f64>>>()?;
        if weights.len() != WEIGHTS {
            bail!(
                "A2-Lite espera {WEIGHTS} pesos, el archivo tiene {}",
                weights.len()
            );
        }

        let split = split(&kernels, head_k);
        Ok(Self { weights, split })
    }

    /// The save blob with `name` in the 14-byte field.
    pub fn blob(&self, name: &str) -> Result<Vec<u8>> {
        let name = name_field(name)?;
        let mut out = Vec::with_capacity(BLOB_LEN);
        out.extend_from_slice(b"NAM\0");
        out.extend_from_slice(&name);
        out.extend_from_slice(&HEADER_BYTES);
        for f in HEADER_FLOATS {
            out.extend_from_slice(&f.to_le_bytes());
        }

        let order = self.weight_order();
        for &i in &order {
            out.extend_from_slice(&(self.weights[i] as f32).to_le_bytes());
        }

        out.extend_from_slice(b"BEND");
        out.extend_from_slice(&[0u8; 12]);
        for v in self.steady_state() {
            out.extend_from_slice(&v.to_le_bytes());
        }

        debug_assert_eq!(out.len(), BLOB_LEN);
        Ok(out)
    }

    /// JSON weight index for every float slot of the blob (M-EFCS
    /// `_permuteWeights`): conv kernels tap-major `[k][in][out]`, 1x1
    /// transposed `[in][out]`, head `[k][in]`.
    pub fn weight_order(&self) -> Vec<usize> {
        let c = CHANNELS;
        let b = BOTTLENECK;
        let mut idx = self.split.rechannel.clone();
        for layer in &self.split.layers {
            let k = layer.k;
            for t in 0..k {
                for j in 0..c {
                    for o in 0..b {
                        idx.push(layer.conv_w[o * c * k + j * k + t]);
                    }
                }
            }
            idx.extend_from_slice(&layer.conv_b);
            idx.extend_from_slice(&layer.mix);
            for j in 0..b {
                for o in 0..c {
                    idx.push(layer.l1[o * b + j]);
                }
            }
            idx.extend_from_slice(&layer.l1_b);
        }
        let hk = HEAD_KERNEL;
        for t in 0..hk {
            for j in 0..b {
                idx.push(self.split.head_w[j * hk + t]);
            }
        }
        idx.extend_from_slice(&self.split.tail);
        idx
    }

    /// The 69 trailer floats: the network's fixed point for zero input, as
    /// M-EFCS `_simulateSteadyState` computes it (double accumulation with a
    /// float32 rounding after each tap, output and state update).
    pub fn steady_state(&self) -> Vec<f32> {
        let w: Vec<f32> = self.weights.iter().map(|&v| v as f32).collect();
        let c = CHANNELS;

        let mut x = [0.0f64; CHANNELS];
        let mut head = [0.0f64; CHANNELS];
        let mut out: Vec<f64> = Vec::with_capacity(LAYERS * CHANNELS);

        for (n, layer) in self.split.layers.iter().enumerate() {
            let k = layer.k;
            let mut z = [0.0f64; CHANNELS];
            for o in 0..CHANNELS {
                let mut acc = w[layer.conv_b[o]] as f64;
                for t in 0..k {
                    let mut d = 0.0f64;
                    for ch in 0..c {
                        d += w[layer.conv_w[o * c * k + ch * k + t]] as f64 * x[ch];
                    }
                    acc = f32_round(acc + d);
                }
                z[o] = acc;
            }

            let mut a = [0.0f64; CHANNELS];
            for o in 0..CHANNELS {
                let v = z[o];
                a[o] = f32_round(if v > 0.0 { v } else { v * 0.01 });
            }
            for o in 0..CHANNELS {
                head[o] = f32_round(head[o] + a[o]);
            }

            let mut nx = [0.0f64; CHANNELS];
            for o in 0..CHANNELS {
                let mut s = w[layer.l1_b[o]] as f64;
                for j in 0..CHANNELS {
                    s += w[layer.l1[o * CHANNELS + j]] as f64 * a[j];
                }
                nx[o] = f32_round(x[o] + s);
            }
            x = nx;
            if n < self.split.layers.len() - 1 {
                out.extend_from_slice(&x);
            }
        }
        out.extend_from_slice(&head);
        out.into_iter().map(|v| v as f32).collect()
    }
}

fn f32_round(v: f64) -> f64 {
    v as f32 as f64
}

fn as_usize(v: &Value, key: &str) -> Result<usize> {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| anyhow::anyhow!("falta {key}"))
}

fn as_u64_array(v: Option<&Value>) -> Result<Vec<u64>> {
    v.and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("se esperaba una lista"))?
        .iter()
        .map(|x| {
            x.as_u64()
                .ok_or_else(|| anyhow::anyhow!("la lista contiene un valor no entero"))
        })
        .collect()
}

fn take(cursor: &mut usize, n: usize) -> Vec<usize> {
    let r = (*cursor..*cursor + n).collect();
    *cursor += n;
    r
}

/// Split the flat weight vector exactly like `upload.py::_split`.
fn split(kernels: &[u64], head_k: usize) -> Split {
    let c = CHANNELS;
    let b = BOTTLENECK;
    let mut cursor = 0usize;

    let rechannel = take(&mut cursor, c);
    let mut layers = Vec::with_capacity(kernels.len());
    for &k in kernels {
        let k = k as usize;
        layers.push(LayerSplit {
            k,
            conv_w: take(&mut cursor, b * c * k),
            conv_b: take(&mut cursor, b),
            mix: take(&mut cursor, b),
            l1: take(&mut cursor, c * b),
            l1_b: take(&mut cursor, c),
        });
    }
    let head_w = take(&mut cursor, b * head_k);
    let tail = take(&mut cursor, 2);
    debug_assert_eq!(cursor, WEIGHTS);
    Split {
        rechannel,
        layers,
        head_w,
        tail,
    }
}

/// 14-byte NUL-padded ASCII name (13 characters max).
pub fn name_field(name: &str) -> Result<[u8; NAME_LEN]> {
    if !name.is_ascii() {
        bail!("el nombre debe ser ASCII");
    }
    let bytes = name.as_bytes();
    if bytes.len() > NAME_LEN - 1 {
        bail!("el nombre no puede superar {} caracteres", NAME_LEN - 1);
    }
    if bytes.contains(&0) {
        bail!("el nombre no puede contener NUL");
    }
    let mut out = [0u8; NAME_LEN];
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(out)
}

/// Derive a safe 13-character pedal name from a file stem.
pub fn name_from_path(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "NAM".into());
    let mut out = String::new();
    for ch in stem.chars() {
        let ch = if ch.is_ascii_alphanumeric() || " _-.".contains(ch) {
            ch
        } else {
            '_'
        };
        if out.len() + ch.len_utf8() > NAME_LEN - 1 {
            break;
        }
        out.push(ch);
    }
    let trimmed = out.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "NAM".into()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tiny_a2() -> Value {
        // A structurally valid A2-Lite shell with zero weights: enough to
        // exercise validation, ordering and the blob layout.
        json!({
            "architecture": "SlimmableContainer",
            "config": { "submodels": [ { "model": {
                "architecture": "WaveNet",
                "config": { "layers": [ {
                    "channels": 3, "bottleneck": 3,
                    "kernel_sizes": [6,6,6,6,6,6,6,6,6,6,6,6,6,6,15,15,6,6,6,6,6,6,6],
                    "activation": vec![json!({"type":"LeakyReLU","negative_slope":0.01}); 23],
                    "gating_mode": vec!["none"; 23],
                    "head": { "out_channels": 1, "kernel_size": 16, "bias": true }
                } ] }
            } } ] }
        })
    }

    #[test]
    fn blob_has_the_documented_layout() {
        let mut root = tiny_a2();
        root["config"]["submodels"][0]["model"]["weights"] = json!(vec![0.0f64; WEIGHTS]);
        let model = NamModel::from_value(&root).unwrap();
        let blob = model.blob("BJA_high_4").unwrap();
        assert_eq!(blob.len(), BLOB_LEN);
        assert_eq!(&blob[..4], b"NAM\0");
        assert_eq!(&blob[4..18], &name_field("BJA_high_4").unwrap());
        assert_eq!(&blob[7544..7548], b"BEND");
        assert_eq!(&blob[7548..7560], &[0u8; 12]);
    }

    #[test]
    fn rejects_wrong_architecture_and_weight_count() {
        let mut root = tiny_a2();
        root["architecture"] = json!("WaveNet");
        assert!(NamModel::from_value(&root).is_err());

        let mut root = tiny_a2();
        root["config"]["submodels"][0]["model"]["weights"] = json!(vec![0.0f64; 10]);
        assert!(NamModel::from_value(&root).is_err());
    }

    #[test]
    fn weight_order_covers_every_slot_once() {
        let mut root = tiny_a2();
        root["config"]["submodels"][0]["model"]["weights"] = json!(vec![0.0f64; WEIGHTS]);
        let model = NamModel::from_value(&root).unwrap();
        let mut order = model.weight_order();
        assert_eq!(order.len(), WEIGHTS);
        order.sort_unstable();
        order.dedup();
        assert_eq!(order.len(), WEIGHTS);
    }

    #[test]
    fn names_are_padded_and_bounded() {
        assert_eq!(name_field("abc").unwrap(), *b"abc\0\0\0\0\0\0\0\0\0\0\0");
        assert!(name_field("marshall_super").is_err());
        assert_eq!(name_from_path(Path::new("/tmp/VOX AC30.nam")), "VOX AC30");
    }
}
