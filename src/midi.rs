//! MIDI transport to the MK-300 (ALSA sequencer on Linux, CoreMIDI/WinMM elsewhere).
//!
//! The pedal exposes a USB-MIDI port (firmware V73: `MK300 MIDI 1` / `USB Composite
//! Device`). SysEx frames are sent as-is; replies are collected until `F7`.

use anyhow::{anyhow, bail, Context, Result};
use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use crate::preset::{self, Preset};
use crate::protocol::{self, Frame};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameWrite {
    /// Accepted as 20 single-byte writes (what M-EFCS sends).
    Bytes,
    /// Accepted only as the full 448-byte edit image.
    Image,
}

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub input_index: usize,
    pub output_index: usize,
}

fn port_name(midi: &MidiInput, port: &midir::MidiInputPort) -> String {
    midi.port_name(port).unwrap_or_else(|_| "<unknown>".into())
}

/// Enumerate MIDI ports, pairing inputs and outputs by name.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    let midi_in = MidiInput::new("l-efcs-scan-in").context("ALSA MIDI input unavailable")?;
    let midi_out = MidiOutput::new("l-efcs-scan-out").context("ALSA MIDI output unavailable")?;

    let out_ports = midi_out.ports();
    let out_names: Vec<String> = out_ports
        .iter()
        .map(|p| midi_out.port_name(p).unwrap_or_default())
        .collect();

    let mut devices = Vec::new();
    for (i, p) in midi_in.ports().iter().enumerate() {
        let name = port_name(&midi_in, p);
        if let Some(oi) = out_names.iter().position(|n| *n == name) {
            devices.push(DeviceInfo {
                name,
                input_index: i,
                output_index: oi,
            });
        }
    }
    Ok(devices)
}

/// Pick the most likely MK-300 port, falling back to the first paired port.
pub fn find_device() -> Result<DeviceInfo> {
    let devices = list_devices()?;
    if devices.is_empty() {
        bail!("no MIDI ports with both input and output found");
    }
    let score = |n: &str| {
        let n = n.to_ascii_lowercase();
        if n.contains("mk300") || n.contains("mk-300") {
            100
        } else if n.contains("m-vave") || n.contains("mvave") {
            80
        } else if n.contains("usb composite") {
            60
        } else {
            0
        }
    };
    Ok(devices
        .into_iter()
        .max_by_key(|d| score(&d.name))
        .expect("non-empty"))
}

pub struct MidiLink {
    _input: MidiInputConnection<()>,
    output: MidiOutputConnection,
    rx: Receiver<Vec<u8>>,
    pub name: String,
}

impl MidiLink {
    pub fn open(device: &DeviceInfo) -> Result<Self> {
        let midi_in = MidiInput::new("l-efcs-in")?;
        let in_ports = midi_in.ports();
        let in_port = in_ports
            .get(device.input_index)
            .ok_or_else(|| anyhow!("input port #{} disappeared", device.input_index))?;

        let midi_out = MidiOutput::new("l-efcs-out")?;
        let out_ports = midi_out.ports();
        let out_port = out_ports
            .get(device.output_index)
            .ok_or_else(|| anyhow!("output port #{} disappeared", device.output_index))?;

        let (tx, rx) = channel();
        let mut buf: Vec<u8> = Vec::new();
        let mut in_frame = false;

        let input = midi_in
            .connect(
                in_port,
                "l-efcs-reader",
                move |_stamp, message, _| {
                    for &b in message {
                        if b == 0xF0 {
                            buf.clear();
                            buf.push(b);
                            in_frame = true;
                        } else if in_frame {
                            buf.push(b);
                            if b == 0xF7 {
                                let _ = tx.send(buf.clone());
                                in_frame = false;
                            }
                        }
                    }
                },
                (),
            )
            .map_err(|e| anyhow!("cannot connect input: {e}"))?;

        let output = midi_out
            .connect(out_port, "l-efcs-writer")
            .map_err(|e| anyhow!("cannot connect output: {e}"))?;

        Ok(Self {
            _input: input,
            output,
            rx,
            name: device.name.clone(),
        })
    }

    pub fn send(&mut self, frame: &[u8]) -> Result<()> {
        self.output.send(frame).context("MIDI write failed")
    }

    fn recv_raw(&self, timeout: Duration) -> Option<Vec<u8>> {
        self.rx.recv_timeout(timeout).ok()
    }

    fn drain(&self) {
        while self.rx.try_recv().is_ok() {}
    }

    /// Send a write frame and wait for the pedal's ack. The pedal silently
    /// drops frames with a bad checksum, so an ack is the only proof it landed.
    fn write_frame(&mut self, frame: &[u8]) -> Result<()> {
        self.write_frame_timeout(frame, Duration::from_millis(900))
    }

    fn write_frame_timeout(&mut self, frame: &[u8], timeout: Duration) -> Result<()> {
        self.drain();
        self.send(frame)?;
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                bail!("no ack from the pedal (write ignored?)");
            }
            let Some(raw) = self.recv_raw(deadline - now) else {
                bail!("no ack from the pedal (write ignored?)");
            };
            if protocol::is_ack(&raw) {
                return Ok(());
            }
        }
    }

    /// Send a host→pedal write frame (used by NAM / IR uploads) and wait for
    /// its ack. M-EFCS / `mvave` allow 5 s per upload frame: the last chunk in
    /// particular can take a while to confirm.
    pub fn send_acked(&mut self, frame: &[u8]) -> Result<()> {
        self.write_frame_timeout(frame, Duration::from_secs(5))
    }

    /// Send a request and wait for its SysEx reply, skipping acks.
    pub fn request(&mut self, frame: &[u8], timeout: Duration) -> Result<Frame> {
        self.drain();
        self.send(frame)?;
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                bail!("timeout waiting for a reply");
            }
            let Some(raw) = self.recv_raw(deadline - now) else {
                bail!("timeout waiting for a reply");
            };
            if protocol::is_ack(&raw) {
                continue;
            }
            match protocol::parse(&raw, true) {
                Ok(f) => return Ok(f),
                Err(_) => continue,
            }
        }
    }

    pub fn read_preset(&mut self) -> Result<Preset> {
        let f = self.request(&protocol::read_preset(), Duration::from_millis(1500))?;
        if f.payload.len() < preset::SIZE {
            bail!("short preset reply: {} bytes", f.payload.len());
        }
        Preset::from_bytes(&f.payload[..preset::SIZE]).ok_or_else(|| anyhow!("bad preset size"))
    }

    pub fn read_slot(&mut self, slot: usize) -> Result<Preset> {
        let frame = protocol::read(
            (slot * preset::SIZE) as u32,
            preset::SIZE as u32,
            protocol::SPACE_BANK,
        );
        let f = self.request(&frame, Duration::from_millis(1500))?;
        if f.payload.len() < preset::SIZE {
            bail!("short slot reply: {} bytes", f.payload.len());
        }
        Preset::from_bytes(&f.payload[..preset::SIZE]).ok_or_else(|| anyhow!("bad preset size"))
    }

    /// Read all 160 stored presets (space 0) without changing anything.
    pub fn read_all_slots(&mut self) -> Result<Vec<Preset>> {
        let mut out = Vec::with_capacity(preset::SLOTS);
        for slot in 0..preset::SLOTS {
            out.push(
                self.read_slot(slot)
                    .with_context(|| format!("reading slot {}", slot + 1))?,
            );
        }
        Ok(out)
    }

    /// Reorder the signal chain in the edit buffer.
    ///
    /// Firmware 76 acknowledges the byte-wise `write_u8` writes that older
    /// firmware accepted, but ignores them for the chain field. Writing the
    /// whole 448-byte edit-buffer image (space 1) does update it, which is what
    /// M-EFCS appears to do when a pedal is dragged. Nothing is committed to
    /// flash here.
    pub fn set_chain(&mut self, chain: [u8; 11]) -> Result<()> {
        let mut sorted = chain;
        sorted.sort_unstable();
        if sorted != [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
            bail!("chain must contain every block exactly once");
        }

        let mut image = self.read_preset()?;
        if !image.set_chain(chain) {
            bail!("invalid chain");
        }
        self.write_edit_image_slow(&image.raw)?;
        std::thread::sleep(Duration::from_millis(120));

        let readback = self.read_preset()?;
        if readback.chain() != chain {
            bail!("chain did not read back from the pedal");
        }
        Ok(())
    }

    pub fn status(&mut self) -> Result<Vec<u8>> {
        let f = self.request(&protocol::poll(), Duration::from_millis(800))?;
        Ok(f.payload)
    }

    /// Read the 11 block on/off flags from the edit buffer (`0x2B`..`0x35`).
    ///
    /// The pedal changes these itself when a footswitch toggles a block, and
    /// it does not announce that in the polled status block. M-EFCS therefore
    /// re-reads them from the edit buffer (the captures show periodic full
    /// edit-buffer reads whose `0x2B` region changes); L-EFCS reads only the
    /// 11 state bytes so the chain stays responsive.
    pub fn read_enabled(&mut self) -> Result<[u8; preset::BLOCKS.len()]> {
        let frame = protocol::read(
            preset::OFF_ENABLED as u32,
            preset::BLOCKS.len() as u32,
            protocol::SPACE_PRESET,
        );
        let f = self.request(&frame, Duration::from_millis(800))?;
        let mut flags = [0u8; preset::BLOCKS.len()];
        let n = flags.len();
        if f.payload.len() < n {
            bail!(
                "short enabled reply: {} bytes (expected {n})",
                f.payload.len()
            );
        }
        flags.copy_from_slice(&f.payload[..n]);
        Ok(flags)
    }

    pub fn load_preset(&mut self, slot: usize) -> Result<()> {
        // The pedal refills its edit buffer asynchronously (and right after a
        // flash write the ack can lag), so retry until the status block
        // reports the slot as current, like M-EFCS does.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let _ = self.send(&protocol::load_preset(slot as u32));
            std::thread::sleep(Duration::from_millis(150));
            for _ in 0..5 {
                if let Ok(payload) = self.status() {
                    if payload.first().copied().map(|b| b as usize) == Some(slot) {
                        std::thread::sleep(Duration::from_millis(200));
                        return Ok(());
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            if Instant::now() >= deadline {
                bail!("the pedal did not switch to slot {}", slot + 1);
            }
        }
    }

    pub fn set_knob(&mut self, block: usize, knob: usize, value: i16) -> Result<()> {
        let off = preset::knob_offset(block, knob) as u32;
        self.write_frame(&protocol::write_u16(off, value, protocol::SPACE_PRESET))
    }

    pub fn set_model(&mut self, block: usize, model: u8) -> Result<()> {
        let off = preset::model_offset(block) as u32;
        self.write_frame(&protocol::write_u8(off, model, protocol::SPACE_PRESET))?;
        std::thread::sleep(Duration::from_millis(150));
        Ok(())
    }

    pub fn set_enabled(&mut self, block: usize, on: bool) -> Result<()> {
        let off = preset::enabled_offset(block) as u32;
        self.write_frame(&protocol::write_u8(off, on as u8, protocol::SPACE_PRESET))
    }

    /// Rename the preset in the volatile edit buffer.
    ///
    /// M-EFCS writes the 20 name bytes one by one (`write_u8`), which firmware
    /// 76 still accepts for this field, unlike the chain order. If a byte-wise
    /// write does not read back, fall back to the whole 448-byte edit image
    /// (the path L-EFCS already uses for chain reordering).
    pub fn set_name(&mut self, name: &str) -> Result<NameWrite> {
        let mut buf = [0u8; 20];
        for (dst, src) in buf.iter_mut().zip(name.as_bytes().iter().take(19)) {
            *dst = *src;
        }

        // Byte-wise writes, exactly like the M-EFCS rename command.
        let mut ok = true;
        for (i, &b) in buf.iter().enumerate() {
            if self
                .write_frame(&protocol::write_u8(
                    (preset::OFF_NAME + i) as u32,
                    b,
                    protocol::SPACE_PRESET,
                ))
                .is_err()
            {
                ok = false;
                break;
            }
        }
        if ok {
            std::thread::sleep(Duration::from_millis(120));
            if let Ok(readback) = self.read_preset() {
                if readback.raw[preset::OFF_NAME..preset::OFF_NAME + 20] == buf {
                    return Ok(NameWrite::Bytes);
                }
            }
        }

        // Fallback: rewrite the whole edit-buffer image (known to work on fw76).
        let mut image = self.read_preset()?;
        image.raw[preset::OFF_NAME..preset::OFF_NAME + 20].copy_from_slice(&buf);
        self.write_edit_image_slow(&image.raw)?;
        std::thread::sleep(Duration::from_millis(120));
        let readback = self.read_preset()?;
        if readback.raw[preset::OFF_NAME..preset::OFF_NAME + 20] == buf {
            Ok(NameWrite::Image)
        } else {
            bail!("the pedal ignored the name write")
        }
    }

    pub fn set_volume(&mut self, v: i16) -> Result<()> {
        self.write_frame(&protocol::write_u16(
            preset::OFF_VOL as u32,
            v,
            protocol::SPACE_PRESET,
        ))
    }

    pub fn set_bpm(&mut self, v: i16) -> Result<()> {
        self.write_frame(&protocol::write_u16(
            preset::OFF_BPM as u32,
            v,
            protocol::SPACE_PRESET,
        ))
    }

    pub fn set_pan(&mut self, v: i16) -> Result<()> {
        self.write_frame(&protocol::write_u16(
            preset::OFF_PAN as u32,
            v,
            protocol::SPACE_PRESET,
        ))
    }

    /// Write the edit-buffer image (space 1) without committing it to flash.
    /// Used as a fallback for fields the pedal does not accept as single writes.
    pub fn write_edit_image_slow(&mut self, image: &[u8]) -> Result<()> {
        let chunks = (image.len() / 16) as u32;
        let frame = protocol::build(
            protocol::CLS_WRITE,
            protocol::CMD_READ | (chunks << 7),
            0,
            image.len() as u32,
            protocol::SPACE_PRESET,
            image,
        );
        self.write_frame(&frame)
    }

    /// Attempt to write several bytes at once (length > 1, one u8 command).
    #[allow(dead_code)]
    pub fn write_bytes_bulk(&mut self, field: u32, data: &[u8]) -> Result<()> {
        let frame = protocol::build(
            protocol::CLS_WRITE,
            protocol::CMD_WRITE_U8,
            field,
            data.len() as u32,
            protocol::SPACE_PRESET,
            data,
        );
        self.write_frame(&frame)
    }

    /// Read the 12 knobs of one block (24 bytes at `0x42 + 24*block`).
    pub fn read_block_knobs(&mut self, block: usize) -> Result<[i16; preset::KNOBS_PER_BLOCK]> {
        let frame = protocol::read(
            preset::knob_offset(block, 0) as u32,
            (preset::KNOBS_PER_BLOCK * 2) as u32,
            protocol::SPACE_PRESET,
        );
        let f = self.request(&frame, Duration::from_millis(1000))?;
        let mut out = [0i16; preset::KNOBS_PER_BLOCK];
        for (i, v) in out.iter_mut().enumerate() {
            let lo = *f.payload.get(i * 2).unwrap_or(&0) as u16;
            let hi = *f.payload.get(i * 2 + 1).unwrap_or(&0) as u16;
            *v = i16::from_le_bytes([lo as u8, hi as u8]);
        }
        Ok(out)
    }

    /// Write the edit-buffer image into flash, commit, and wait until it reads back.
    pub fn save_preset(&mut self, slot: usize, image: &Preset) -> Result<()> {
        let frame = protocol::write_preset_image(slot as u32, &image.raw);
        self.send(&frame)?;
        self.send(&protocol::commit())?;

        // Flash writes take a few seconds; verify by reading the slot back.
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(400));
            if let Ok(readback) = self.read_slot(slot) {
                if readback.raw == image.raw {
                    // Like M-EFCS, leave the pedal on the slot it just saved
                    // so its edit buffer and display refer to the new image.
                    self.load_preset(slot)?;
                    return Ok(());
                }
            }
        }
        bail!("slot {slot} did not read back after save")
    }

    /// Read a table of `count` 14-byte NUL-padded model names from an upload
    /// space (`SPACE_CAB_NAMES`, `SPACE_AMP_NAMES`, `SPACE_DS_NAMES`).
    pub fn read_model_names(&mut self, space: u32, count: usize) -> Result<Vec<String>> {
        let stride = protocol::MODEL_NAME_STRIDE;
        let total = count * stride;
        let mut raw = Vec::with_capacity(total);
        let mut off = 0usize;
        while off < total {
            // 16 entries per chunk (224 bytes) fits comfortably in one SysEx reply.
            let len = (total - off).min(16 * stride);
            let frame = protocol::read_upload(off as u32, len as u32, space);
            let f = self.request(&frame, Duration::from_millis(800))?;
            if f.payload.len() < len {
                bail!(
                    "short model name table reply at 0x{off:x}: {} bytes (expected {len})",
                    f.payload.len()
                );
            }
            raw.extend_from_slice(&f.payload[..len]);
            off += len;
        }
        Ok(raw
            .chunks_exact(stride)
            .map(|chunk| {
                let end = chunk.iter().position(|&b| b == 0).unwrap_or(stride);
                String::from_utf8_lossy(&chunk[..end]).into_owned()
            })
            .collect())
    }

    /// Read the on-device model name tables for blocks that support user imports
    /// (DS, AMP, CAB/IR). Blocks whose table cannot be read are omitted so older
    /// firmware falls back to the static catalog.
    pub fn read_device_model_names(&mut self) -> HashMap<usize, Vec<String>> {
        const TABLES: [(usize, u32, usize); 3] = [
            (3, protocol::SPACE_DS_NAMES, 40),
            (4, protocol::SPACE_AMP_NAMES, 120),
            (5, protocol::SPACE_CAB_NAMES, 100),
        ];
        let mut out = HashMap::new();
        for (block, space, count) in TABLES {
            if let Ok(names) = self.read_model_names(space, count) {
                out.insert(block, names);
            }
        }
        out
    }
}
