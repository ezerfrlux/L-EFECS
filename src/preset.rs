//! The 448-byte MK-300 preset struct (edit buffer, memory space 1).
//!
//! Layout (offsets in bytes, little-endian):
//!
//! | offset | size | content |
//! |--------|------|---------|
//! | 0x00   | 20   | name, NUL-padded |
//! | 0x18   | u16  | preset volume (0-100) |
//! | 0x1A   | u16  | BPM |
//! | 0x1C   | i16  | pan (C = 0, R17 = 17) |
//! | 0x20   | 11   | chain order (block ids) |
//! | 0x2B   | 11   | block on/off by block id |
//! | 0x36   | 11   | model index by block id |
//! | 0x42   | 264  | 11 x 12 i16 knobs by block id |

pub const SIZE: usize = 448;
pub const SLOTS: usize = 160;
pub const BLOCKS: [&str; 11] = [
    "WAH", "FX", "GATE", "DS", "AMP", "CAB", "EQ", "MOD", "DLY", "REV", "VOL",
];
#[allow(dead_code)]
pub const BLOCK_IDS: [u8; 11] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
pub const KNOBS_PER_BLOCK: usize = 12;

pub const OFF_NAME: usize = 0x00;
pub const OFF_VOL: usize = 0x18;
pub const OFF_BPM: usize = 0x1A;
pub const OFF_PAN: usize = 0x1C;
pub const OFF_CHAIN: usize = 0x20;
pub const OFF_ENABLED: usize = 0x2B;
pub const OFF_MODEL: usize = 0x36;
pub const OFF_KNOBS: usize = 0x42;

pub const KNOB_BYTES: usize = 2 * KNOBS_PER_BLOCK;

pub fn knob_offset(block: usize, knob: usize) -> usize {
    OFF_KNOBS + KNOB_BYTES * block + 2 * knob
}

pub fn model_offset(block: usize) -> usize {
    OFF_MODEL + block
}

pub fn enabled_offset(block: usize) -> usize {
    OFF_ENABLED + block
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub raw: [u8; SIZE],
}

fn read_i16(raw: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([raw[off], raw[off + 1]])
}

fn write_i16(raw: &mut [u8], off: usize, v: i16) {
    raw[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

impl Preset {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SIZE {
            return None;
        }
        let mut raw = [0u8; SIZE];
        raw.copy_from_slice(bytes);
        Some(Self { raw })
    }

    pub fn empty() -> Self {
        let mut raw = [0u8; SIZE];
        // "Init" preset with a sane chain, like the editor's default.
        raw[OFF_CHAIN..OFF_CHAIN + 11].copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        raw[OFF_ENABLED..OFF_ENABLED + 11].copy_from_slice(&[1; 11]);
        write_i16(&mut raw, OFF_VOL, 50);
        write_i16(&mut raw, OFF_BPM, 120);
        Self { raw }
    }

    pub fn name(&self) -> String {
        let bytes = &self.raw[OFF_NAME..OFF_NAME + 20];
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        // The pedal NUL-pads names, so stop at the first NUL but keep spaces
        // intact: names like "Eres Fiel" are valid and trailing spaces must
        // survive while the name is being typed in the editor.
        String::from_utf8_lossy(&bytes[..end]).to_string()
    }

    pub fn set_name(&mut self, name: &str) {
        let mut buf = [0u8; 20];
        for (dst, src) in buf.iter_mut().zip(name.as_bytes().iter().take(19)) {
            *dst = *src;
        }
        self.raw[OFF_NAME..OFF_NAME + 20].copy_from_slice(&buf);
    }

    pub fn volume(&self) -> i16 {
        read_i16(&self.raw, OFF_VOL)
    }
    pub fn set_volume(&mut self, v: i16) {
        write_i16(&mut self.raw, OFF_VOL, v);
    }
    pub fn bpm(&self) -> i16 {
        read_i16(&self.raw, OFF_BPM)
    }
    pub fn set_bpm(&mut self, v: i16) {
        write_i16(&mut self.raw, OFF_BPM, v);
    }
    pub fn pan(&self) -> i16 {
        read_i16(&self.raw, OFF_PAN)
    }
    pub fn set_pan(&mut self, v: i16) {
        write_i16(&mut self.raw, OFF_PAN, v);
    }

    pub fn chain(&self) -> [u8; 11] {
        let mut out = [0u8; 11];
        out.copy_from_slice(&self.raw[OFF_CHAIN..OFF_CHAIN + 11]);
        out
    }

    /// Replace the signal order. The caller must pass a permutation of 0..11.
    pub fn set_chain(&mut self, chain: [u8; 11]) -> bool {
        let mut sorted = chain;
        sorted.sort_unstable();
        if sorted != [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
            return false;
        }
        self.raw[OFF_CHAIN..OFF_CHAIN + 11].copy_from_slice(&chain);
        true
    }

    pub fn enabled(&self, block: usize) -> bool {
        self.raw[enabled_offset(block)] != 0
    }
    pub fn set_enabled(&mut self, block: usize, on: bool) {
        self.raw[enabled_offset(block)] = if on { 1 } else { 0 };
    }

    pub fn model(&self, block: usize) -> u8 {
        self.raw[model_offset(block)]
    }
    pub fn set_model(&mut self, block: usize, model: u8) {
        self.raw[model_offset(block)] = model;
    }

    pub fn knob(&self, block: usize, knob: usize) -> i16 {
        read_i16(&self.raw, knob_offset(block, knob))
    }
    pub fn set_knob(&mut self, block: usize, knob: usize, v: i16) {
        write_i16(&mut self.raw, knob_offset(block, knob), v);
    }
    #[allow(dead_code)]
    pub fn knobs(&self, block: usize) -> [i16; KNOBS_PER_BLOCK] {
        let mut out = [0i16; KNOBS_PER_BLOCK];
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = self.knob(block, k);
        }
        out
    }
}

/// Split a bank file (`mk300_am4_preset.bin` = 160 x 448 + "PATCHEND").
pub fn parse_bank(data: &[u8]) -> Vec<Preset> {
    data.chunks_exact(SIZE)
        .map(|c| Preset::from_bytes(c).unwrap())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets() {
        assert_eq!(knob_offset(0, 0), 0x42);
        assert_eq!(knob_offset(1, 0), 0x5A);
        assert_eq!(model_offset(1), 0x37);
        assert_eq!(enabled_offset(1), 0x2C);
    }

    #[test]
    fn factory_bank_has_160_presets() {
        let bank = include_bytes!("../assets/mk300_am4_preset.bin");
        let presets = parse_bank(bank);
        assert_eq!(presets.len(), 160);
        assert!(!presets[0].name().is_empty());
    }

    #[test]
    fn roundtrip_edits() {
        let mut p = Preset::empty();
        p.set_name("TEST");
        p.set_volume(72);
        p.set_bpm(133);
        p.set_pan(-17);
        p.set_model(4, 0x35);
        p.set_knob(0, 0, -60);
        p.set_enabled(3, false);
        assert_eq!(p.name(), "TEST");
        assert_eq!(p.volume(), 72);
        assert_eq!(p.bpm(), 133);
        assert_eq!(p.pan(), -17);
        assert_eq!(p.model(4), 0x35);
        assert_eq!(p.knob(0, 0), -60);
        assert!(!p.enabled(3));
    }

    #[test]
    fn names_keep_inner_and_trailing_spaces() {
        let mut p = Preset::empty();
        p.set_name("Eres Fiel");
        assert_eq!(p.name(), "Eres Fiel");

        // The inline editor rebuilds its text from the preset on every frame.
        // Emulate typing char by char: the space must survive the round trip,
        // otherwise it is dropped before the next word can be typed.
        let mut typed = Preset::empty();
        for ch in "Eres Fiel".chars() {
            let mut text = typed.name();
            text.push(ch);
            typed.set_name(&text);
        }
        assert_eq!(typed.name(), "Eres Fiel");

        // A trailing space while typing is valid too.
        typed.set_name("Eres ");
        assert_eq!(typed.name(), "Eres ");
    }
}
