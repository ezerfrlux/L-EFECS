//! M-EFCS / M-VAVE SysEx framing for the MK-300.
//!
//! Frame layout (see `docs/protocol.md` in the reference project):
//!
//! ```text
//! F0 00 32 | CLS | CMD(4) | 02 | FIELD(4) | SUB(4) | packed(payload + ck8) | F7
//! ```
//!
//! FIELD is a byte offset, SUB encodes `(len << 4) | space` as four 7-bit digits,
//! and the payload plus one checksum byte are packed LSB-first at 7 bits per byte.

pub const MANUFACTURER: [u8; 2] = [0x00, 0x32];

pub const CLS_WRITE: u8 = 0x09;
pub const CLS_READ: u8 = 0x0D;
#[allow(dead_code)]
pub const CLS_ACK: u8 = 0x01;

pub const CMD_READ: u32 = 0x41;
pub const CMD_WRITE_U8: u32 = 0x49;
pub const CMD_WRITE_U16: u32 = 0x51;

/// Upload frames (NAM / IR import) set bit 27 and use checksum - 1.
pub const FLAG_UPLOAD: u32 = 0x40 << 21;

pub const SPACE_BANK: u32 = 0x0;
pub const SPACE_PRESET: u32 = 0x1;
pub const SPACE_STATUS: u32 = 0x2;
/// On-device model name tables (14-byte NUL-padded entries, read with `FLAG_UPLOAD`).
pub const SPACE_CAB_NAMES: u32 = 0x8;
pub const SPACE_AMP_NAMES: u32 = 0x9;
pub const SPACE_DS_NAMES: u32 = 0xA;
pub const SPACE_COMMAND: u32 = 0xE;
pub const SPACE_COMMIT: u32 = 0xF;

/// Staging buffer for NAM/IR uploads (same space number as the preset bank).
pub const SPACE_UPLOAD: u32 = 0x0;
/// Audition selector: `write_u8` field 0 = 1 (NAM) / 2 (CAB).
pub const SPACE_AUDITION: u32 = 0xA;

pub const MODEL_NAME_STRIDE: usize = 14;

pub const HEADER_LEN: usize = 14;

/// `F0 00 32 01 08 00 00 00 00 7F 01 F7`
pub const ACK: [u8; 12] = [
    0xF0, 0x00, 0x32, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x7F, 0x01, 0xF7,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub cls: u8,
    pub cmd: u32,
    pub field: u32,
    pub length: u32,
    pub space: u32,
    pub payload: Vec<u8>,
}

/// 8-bit bytes -> 7-bit SysEx bytes, LSB first.
pub fn pack7(data: &[u8]) -> Vec<u8> {
    let mut bits: u64 = 0;
    let mut n: u32 = 0;
    let mut out = Vec::with_capacity(data.len() * 8 / 7 + 2);
    for &b in data {
        bits |= (b as u64) << n;
        n += 8;
        while n >= 7 {
            out.push((bits & 0x7F) as u8);
            bits >>= 7;
            n -= 7;
        }
    }
    if n > 0 {
        out.push((bits & 0x7F) as u8);
    }
    out
}

/// Inverse of [`pack7`]; leftover bits (fewer than 8) are dropped.
pub fn unpack7(data: &[u8]) -> Vec<u8> {
    let mut bits: u64 = 0;
    let mut n: u32 = 0;
    let mut out = Vec::with_capacity(data.len() * 7 / 8 + 1);
    for &b in data {
        bits |= ((b & 0x7F) as u64) << n;
        n += 7;
        while n >= 8 {
            out.push((bits & 0xFF) as u8);
            bits >>= 8;
            n -= 8;
        }
    }
    out
}

pub fn u32_7(v: u32) -> [u8; 4] {
    [
        (v & 0x7F) as u8,
        ((v >> 7) & 0x7F) as u8,
        ((v >> 14) & 0x7F) as u8,
        ((v >> 21) & 0x7F) as u8,
    ]
}

pub fn from_u32_7(b: &[u8]) -> u32 {
    b[0] as u32 | (b[1] as u32) << 7 | (b[2] as u32) << 14 | (b[3] as u32) << 21
}

pub fn checksum(field: u32, length: u32, space: u32, payload: &[u8], cmd: u32) -> u8 {
    let sub8: u32 = (length << 8) | (space << 4);
    let mut total: u32 = payload.iter().map(|&b| b as u32).sum();
    total += field.to_le_bytes().iter().map(|&b| b as u32).sum::<u32>();
    total += sub8.to_le_bytes().iter().map(|&b| b as u32).sum::<u32>();
    if cmd & FLAG_UPLOAD != 0 {
        total += 1;
    }
    (0xFBu32.wrapping_sub(total) & 0xFF) as u8
}

/// Encode a frame. `length` is the size of the addressed object (for a read, how
/// many bytes to read; for a write it equals `payload.len()`).
pub fn build(cls: u8, cmd: u32, field: u32, length: u32, space: u32, payload: &[u8]) -> Vec<u8> {
    let ck = checksum(field, length, space, payload, cmd);
    let mut body = Vec::with_capacity(HEADER_LEN + payload.len() + 8);
    body.push(cls);
    body.extend_from_slice(&u32_7(cmd));
    body.push(0x02);
    body.extend_from_slice(&u32_7(field));
    body.extend_from_slice(&u32_7((length << 4) | space));

    let mut packed = payload.to_vec();
    packed.push(ck);

    let mut out = Vec::with_capacity(body.len() + packed.len() + 3);
    out.push(0xF0);
    out.extend_from_slice(&MANUFACTURER);
    out.extend_from_slice(&body);
    out.extend_from_slice(&pack7(&packed));
    out.push(0xF7);
    out
}

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("not an MK-300 frame")]
    NotMk300,
    #[error("short frame")]
    Short,
    #[error("no checksum")]
    NoChecksum,
    #[error("bad checksum {found:02x} != {expected:02x}")]
    BadChecksum { found: u8, expected: u8 },
}

pub fn parse(frame: &[u8], verify: bool) -> Result<Frame, ParseError> {
    if frame.len() < 3
        || frame[0] != 0xF0
        || frame[1..3] != MANUFACTURER
        || frame[frame.len() - 1] != 0xF7
    {
        return Err(ParseError::NotMk300);
    }
    let body = &frame[3..frame.len() - 1];
    if body.len() < HEADER_LEN {
        return Err(ParseError::Short);
    }
    let hdr = &body[..HEADER_LEN];
    let tail = &body[HEADER_LEN..];

    let sub = from_u32_7(&hdr[10..14]);
    let length = sub >> 4;
    let space = sub & 0xF;

    let dec = unpack7(tail);
    if dec.is_empty() {
        return Err(ParseError::NoChecksum);
    }
    let (payload, ck) = dec.split_at(dec.len() - 1);
    let field = from_u32_7(&hdr[6..10]);
    let cmd = from_u32_7(&hdr[1..5]);
    let ck = ck[0];

    if verify {
        let expected = checksum(field, length, space, payload, cmd);
        if ck != expected {
            return Err(ParseError::BadChecksum {
                found: ck,
                expected,
            });
        }
    }

    Ok(Frame {
        cls: hdr[0],
        cmd,
        field,
        length,
        space,
        payload: payload.to_vec(),
    })
}

pub fn is_ack(frame: &[u8]) -> bool {
    frame == ACK
}

// Convenience builders -------------------------------------------------------

pub fn read(field: u32, length: u32, space: u32) -> Vec<u8> {
    build(CLS_READ, CMD_READ, field, length, space, &[])
}

pub fn read_upload(field: u32, length: u32, space: u32) -> Vec<u8> {
    build(CLS_READ, CMD_READ | FLAG_UPLOAD, field, length, space, &[])
}

pub fn write_u8(field: u32, value: u8, space: u32) -> Vec<u8> {
    build(CLS_WRITE, CMD_WRITE_U8, field, 1, space, &[value])
}

pub fn write_u16(field: u32, value: i16, space: u32) -> Vec<u8> {
    build(
        CLS_WRITE,
        CMD_WRITE_U16,
        field,
        2,
        space,
        &value.to_le_bytes(),
    )
}

/// 0-based preset index (editor label `[001]` = 0).
pub fn load_preset(index: u32) -> Vec<u8> {
    build(CLS_WRITE, CMD_WRITE_U8, index, 1, SPACE_COMMAND, &[0x01])
}

/// The editor's "Save to": a preset image into flash slot `slot` (0-based).
pub fn write_preset_image(slot: u32, image: &[u8]) -> Vec<u8> {
    let chunks = (image.len() / 16) as u32;
    build(
        CLS_WRITE,
        CMD_READ | (chunks << 7),
        slot * image.len() as u32,
        image.len() as u32,
        SPACE_BANK,
        image,
    )
}

pub fn commit() -> Vec<u8> {
    build(CLS_WRITE, CMD_READ, 0, 0, SPACE_COMMIT, &[])
}

pub fn poll() -> Vec<u8> {
    read(0, 86, SPACE_STATUS)
}

// Upload builders (NAM / IR import) ------------------------------------------

/// One 1015-byte (or shorter) staging chunk, at byte offset `field`.
pub fn upload_data(field: u32, payload: &[u8]) -> Vec<u8> {
    // `+`, not `|`: M-EFCS adds `8 * len` to the base command, so a partial
    // chunk whose length digit already has bit 6 set carries into the next
    // digit. Using `|` silently drops the frame on the pedal.
    let cmd = (CMD_READ + ((payload.len() as u32) << 3)) | FLAG_UPLOAD;
    build(
        CLS_WRITE,
        cmd,
        field,
        payload.len() as u32,
        SPACE_UPLOAD,
        payload,
    )
}

/// Ask the pedal to play the staged blob: 1 = NAM, 2 = CAB.
pub fn upload_audition(kind: u8) -> Vec<u8> {
    build(
        CLS_WRITE,
        CMD_WRITE_U8 | FLAG_UPLOAD,
        0,
        1,
        SPACE_AUDITION,
        &[kind],
    )
}

/// Save the staged blob to a slot: field = slot-1 (AMP) or 0x100 + slot-1 (CAB).
pub fn upload_save(field: u32) -> Vec<u8> {
    build(
        CLS_WRITE,
        CMD_WRITE_U8 | FLAG_UPLOAD,
        field,
        1,
        SPACE_COMMIT,
        &[0],
    )
}

pub fn read_preset() -> Vec<u8> {
    read(0, 448, SPACE_PRESET)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITOR: &[(&str, &str)] = &[
        (
            "preset vol 60",
            "F0 00 32 09 51 00 00 00 02 18 00 00 00 21 00 00 00 3C 00 54 04 F7",
        ),
        (
            "preset vol 72",
            "F0 00 32 09 51 00 00 00 02 18 00 00 00 21 00 00 00 48 00 24 04 F7",
        ),
        (
            "bpm 111",
            "F0 00 32 09 51 00 00 00 02 1A 00 00 00 21 00 00 00 6F 00 00 03 F7",
        ),
        (
            "bpm 133",
            "F0 00 32 09 51 00 00 00 02 1A 00 00 00 21 00 00 00 05 01 28 02 F7",
        ),
        (
            "wah knob 0 = 70",
            "F0 00 32 09 51 00 00 00 02 42 00 00 00 21 00 00 00 46 00 04 03 F7",
        ),
        (
            "pan R17",
            "F0 00 32 09 51 00 00 00 02 1C 00 00 00 21 00 00 00 11 00 70 05 F7",
        ),
        (
            "wah model 1",
            "F0 00 32 09 49 00 00 00 02 36 00 00 00 11 00 00 00 01 66 02 F7",
        ),
        (
            "fx off",
            "F0 00 32 09 49 00 00 00 02 2C 00 00 00 11 00 00 00 00 7C 02 F7",
        ),
        (
            "poll",
            "F0 00 32 0D 41 00 00 00 02 00 00 00 00 62 0A 00 00 05 01 F7",
        ),
        (
            "read wah params",
            "F0 00 32 0D 41 00 00 00 02 42 00 00 00 01 03 00 00 11 01 F7",
        ),
        (
            "read preset",
            "F0 00 32 0D 41 00 00 00 02 00 00 00 00 01 38 00 00 2A 00 F7",
        ),
        (
            "load preset 2",
            "F0 00 32 09 49 00 00 00 02 02 00 00 00 1E 00 00 00 01 2E 00 F7",
        ),
        (
            "load preset 0",
            "F0 00 32 09 49 00 00 00 02 00 00 00 00 1E 00 00 00 01 32 00 F7",
        ),
    ];

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn build_matches_editor() {
        let built: &[(&str, Vec<u8>)] = &[
            ("preset vol 60", write_u16(0x18, 60, SPACE_PRESET)),
            ("preset vol 72", write_u16(0x18, 72, SPACE_PRESET)),
            ("bpm 111", write_u16(0x1A, 111, SPACE_PRESET)),
            ("bpm 133", write_u16(0x1A, 133, SPACE_PRESET)),
            ("wah knob 0 = 70", write_u16(0x42, 70, SPACE_PRESET)),
            ("pan R17", write_u16(0x1C, 17, SPACE_PRESET)),
            ("wah model 1", write_u8(0x36, 1, SPACE_PRESET)),
            ("fx off", write_u8(0x2C, 0, SPACE_PRESET)),
            ("poll", poll()),
            ("read wah params", read(0x42, 24, SPACE_PRESET)),
            ("read preset", read_preset()),
            ("load preset 2", load_preset(2)),
            ("load preset 0", load_preset(0)),
        ];
        for (name, expected) in EDITOR {
            let got = built.iter().find(|(n, _)| n == name).unwrap();
            assert_eq!(got.1, hex(expected), "{name}");
        }
    }

    #[test]
    fn parse_roundtrip() {
        for (name, s) in EDITOR {
            let raw = hex(s);
            let f = parse(&raw, true).unwrap_or_else(|e| panic!("{name}: {e}"));
            let rebuilt = build(f.cls, f.cmd, f.field, f.length, f.space, &f.payload);
            assert_eq!(rebuilt, raw, "{name}");
        }
    }

    #[test]
    fn pack_unpack() {
        for data in [
            vec![],
            vec![0x00],
            vec![0xFF],
            b"JM-OD\x00".to_vec(),
            (0..=255u8).collect(),
        ] {
            assert_eq!(unpack7(&pack7(&data)), data);
        }
    }

    #[test]
    fn bad_checksum_rejected() {
        let mut bad = hex(EDITOR[8].1);
        let n = bad.len();
        bad[n - 3] ^= 1;
        assert!(parse(&bad, true).is_err());
    }

    #[test]
    fn commit_frame() {
        assert_eq!(
            commit(),
            hex("F0 00 32 09 41 00 00 00 02 00 00 00 00 0F 00 00 00 0B 00 F7")
        );
    }

    #[test]
    fn upload_audition_matches_capture() {
        // Golden frame from jpfaria/mvave tests/test_upload.py
        assert_eq!(
            upload_audition(1),
            hex("F0 00 32 09 49 00 00 40 02 00 00 00 00 1A 00 00 00 01 30 01 F7")
        );
    }

    #[test]
    fn upload_data_roundtrips() {
        let payload: Vec<u8> = (0..1015).map(|i| (i * 7) as u8).collect();
        let raw = upload_data(2030, &payload);
        let f = parse(&raw, true).unwrap();
        assert_eq!(f.cls, CLS_WRITE);
        assert_eq!(f.cmd, CMD_READ | (1015u32 << 3) | FLAG_UPLOAD);
        assert_eq!(f.field, 2030);
        assert_eq!(f.length, 1015);
        assert_eq!(f.space, SPACE_UPLOAD);
        assert_eq!(f.payload, payload);
    }

    #[test]
    fn partial_upload_chunk_uses_command_carry() {
        // The last NAM chunk is 731 bytes. `8 * 731` already has bit 6 set,
        // so CMD must be *added* (0x41 + 0x16D8 = 0x1719), not OR-ed
        // (0x41 | 0x16D8 = 0x16D9). The capture has cmd 0x8001719 here.
        let f = parse(&upload_data(7105, &[0u8; 731]), true).unwrap();
        assert_eq!(f.cmd, 0x0800_1719);
        assert_eq!(f.length, 731);
        assert_eq!(f.field, 7105);
    }

    #[test]
    fn upload_save_fields_are_slot_based() {
        let f = parse(&upload_save(118), true).unwrap();
        assert_eq!(f.space, SPACE_COMMIT);
        assert_eq!(f.field, 118);
        assert_eq!(f.payload, vec![0]);
        assert_eq!(f.cmd & FLAG_UPLOAD, FLAG_UPLOAD);
    }
}
