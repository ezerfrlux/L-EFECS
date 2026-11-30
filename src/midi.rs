//! MIDI transport to the MK-300 (ALSA sequencer on Linux, CoreMIDI/WinMM elsewhere).
//!
//! The pedal exposes a USB-MIDI port (firmware V73: `MK300 MIDI 1` / `USB Composite
//! Device`). SysEx frames are sent as-is; replies are collected until `F7`.

use anyhow::{anyhow, bail, Context, Result};
use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use crate::preset::{self, Preset};
use crate::protocol::{self, Frame};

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

    pub fn status(&mut self) -> Result<Vec<u8>> {
        let f = self.request(&protocol::poll(), Duration::from_millis(800))?;
        Ok(f.payload)
    }

    pub fn load_preset(&mut self, slot: usize) -> Result<()> {
        self.send(&protocol::load_preset(slot as u32))?;
        std::thread::sleep(Duration::from_millis(120));
        Ok(())
    }

    pub fn set_knob(&mut self, block: usize, knob: usize, value: i16) -> Result<()> {
        let off = preset::knob_offset(block, knob) as u32;
        self.send(&protocol::write_u16(off, value, protocol::SPACE_PRESET))
    }

    pub fn set_model(&mut self, block: usize, model: u8) -> Result<()> {
        let off = preset::model_offset(block) as u32;
        self.send(&protocol::write_u8(off, model, protocol::SPACE_PRESET))?;
        std::thread::sleep(Duration::from_millis(150));
        Ok(())
    }

    pub fn set_enabled(&mut self, block: usize, on: bool) -> Result<()> {
        let off = preset::enabled_offset(block) as u32;
        self.send(&protocol::write_u8(off, on as u8, protocol::SPACE_PRESET))
    }

    pub fn set_volume(&mut self, v: i16) -> Result<()> {
        self.send(&protocol::write_u16(
            preset::OFF_VOL as u32,
            v,
            protocol::SPACE_PRESET,
        ))
    }

    pub fn set_bpm(&mut self, v: i16) -> Result<()> {
        self.send(&protocol::write_u16(
            preset::OFF_BPM as u32,
            v,
            protocol::SPACE_PRESET,
        ))
    }

    pub fn set_pan(&mut self, v: i16) -> Result<()> {
        self.send(&protocol::write_u16(
            preset::OFF_PAN as u32,
            v,
            protocol::SPACE_PRESET,
        ))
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
                    return Ok(());
                }
            }
        }
        bail!("slot {slot} did not read back after save")
    }
}
