//! MK-300 built-in model catalog (359 models) and their knob names/defaults.
//!
//! Data derived from M-EFCS dropdowns and defaults read from the pedal; see the
//! reference project `jpfaria/mvave` (MIT) for provenance.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
pub struct Catalog {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Deserialize)]
pub struct Block {
    pub id: usize,
    #[allow(dead_code)]
    pub name: String,
    #[serde(default)]
    pub models: Vec<Model>,
}

#[derive(Debug, Deserialize)]
pub struct Model {
    pub index: u8,
    pub name: String,
    #[serde(default)]
    pub knobs: Vec<String>,
    #[serde(default)]
    pub defaults: Vec<i16>,
}

impl Model {
    pub fn knob_name(&self, i: usize) -> String {
        self.knobs
            .get(i)
            .cloned()
            .unwrap_or_else(|| format!("Knob {}", i + 1))
    }

    pub fn default_value(&self, i: usize) -> i16 {
        self.defaults.get(i).copied().unwrap_or_else(|| {
            // The catalog lists one fewer default for some "Speed"-style knobs.
            if self.knobs.get(i).map(|n| n == "Sync").unwrap_or(false) {
                0
            } else {
                50
            }
        })
    }
}

impl Block {
    pub fn model(&self, index: u8) -> Option<&Model> {
        self.models.iter().find(|m| m.index == index)
    }
}

impl Catalog {
    pub fn block(&self, id: usize) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn model(&self, block: usize, index: u8) -> Option<&Model> {
        self.block(block).and_then(|b| b.model(index))
    }

    pub fn model_name(&self, block: usize, index: u8) -> String {
        self.model(block, index)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("Model {index}"))
    }
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

pub fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/mk300_catalog.json"))
            .expect("embedded mk300_catalog.json is valid")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_eleven_blocks_and_models() {
        let c = catalog();
        assert_eq!(c.blocks.len(), 11);
        assert_eq!(c.blocks[4].name, "AMP");
        assert!(c.blocks.iter().map(|b| b.models.len()).sum::<usize>() >= 300);
    }

    #[test]
    fn knob_labels() {
        let c = catalog();
        let wah = c.model(0, 4).unwrap();
        assert_eq!(wah.name, "Wah-Wah");
        assert_eq!(wah.knob_name(0), "Speed");
    }
}
