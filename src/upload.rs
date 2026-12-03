//! NAM / IR upload sequence for the MK-300 (firmware V73+).
//!
//! Both kinds stage the blob in space 0 in 1015-byte chunks, audition it, and
//! then save: NAM re-sends the whole blob with the user's name and writes
//! `slot-1` to space 0xF; CAB re-sends only the 20-byte header and writes
//! `0x100 + slot-1`. Every frame must be acked by the pedal.

use anyhow::{bail, Context, Result};

use crate::ir::{self, Wav};
use crate::midi::MidiLink;
use crate::nam::NamModel;
use crate::protocol;

/// Payload bytes per staging frame.
pub const CHUNK: usize = 1015;

/// AMP slots 1..=120 and CAB slots 1..=100 (there is no free slot).
pub const AMP_SLOTS: usize = 120;
pub const CAB_SLOTS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Nam,
    Cab,
}

fn data_frames(blob: &[u8]) -> Vec<Vec<u8>> {
    blob.chunks(CHUNK)
        .enumerate()
        .map(|(i, chunk)| protocol::upload_data((i * CHUNK) as u32, chunk))
        .collect()
}

fn amp_save_field(slot: usize) -> Result<u32> {
    if !(1..=AMP_SLOTS).contains(&slot) {
        bail!("el slot de AMP debe estar entre 1 y {AMP_SLOTS}");
    }
    Ok((slot - 1) as u32)
}

fn cab_save_field(slot: usize) -> Result<u32> {
    if !(1..=CAB_SLOTS).contains(&slot) {
        bail!("el slot de CAB debe estar entre 1 y {CAB_SLOTS}");
    }
    Ok((0x100 + slot - 1) as u32)
}

/// The complete SysEx sequence M-EFCS sends for a NAM import.
///
/// `audition_name` names the staged preview (the editor uses the file stem);
/// `name` is what the slot is saved as. With `slot = None` only the audition
/// part is produced (nothing is written to flash).
pub fn nam_frames(
    model: &NamModel,
    audition_name: &str,
    name: &str,
    slot: Option<usize>,
) -> Result<Vec<Vec<u8>>> {
    let mut frames = data_frames(&model.blob(audition_name)?);
    frames.push(protocol::upload_audition(1));
    if let Some(slot) = slot {
        frames.extend(data_frames(&model.blob(name)?));
        frames.push(protocol::upload_save(amp_save_field(slot)?));
    }
    Ok(frames)
}

/// The complete SysEx sequence M-EFCS sends for a CAB/IR import.
pub fn cab_frames(
    samples: &[i32],
    rate: u32,
    name: &str,
    slot: Option<usize>,
    level: u8,
) -> Result<Vec<Vec<u8>>> {
    let pcm = ir::resample_to_pedal(samples, rate)?;

    // Audition uses an empty name, like the editor.
    let mut frames = data_frames(&ir::cab_blob(&pcm, "", level)?);
    frames.push(protocol::upload_audition(2));
    if let Some(slot) = slot {
        let header = ir::cab_header(name, level)?;
        frames.push(protocol::upload_data(0, &header));
        frames.push(protocol::upload_save(cab_save_field(slot)?));
    }
    Ok(frames)
}

/// The blob a save would write (for previews / `--dry-run`).
pub fn nam_blob(model: &NamModel, name: &str) -> Result<Vec<u8>> {
    model.blob(name)
}

pub fn cab_blob(wav: &Wav, name: &str, level: u8) -> Result<Vec<u8>> {
    let pcm = ir::resample_to_pedal(&wav.samples, wav.rate)?;
    ir::cab_blob(&pcm, name, level)
}

/// Send every frame in order and wait for each ack.
pub fn send_frames(link: &mut MidiLink, frames: &[Vec<u8>]) -> Result<()> {
    for (i, frame) in frames.iter().enumerate() {
        link.send_acked(frame)
            .with_context(|| format!("frame {} de {}", i + 1, frames.len()))?;
    }
    Ok(())
}

/// Read the model-name table of a saved block and check a slot, retrying for a
/// few seconds because the flash write finishes asynchronously.
pub fn verify_name(link: &mut MidiLink, space: u32, slot: usize, name: &str) -> Result<()> {
    let mut last: Option<String> = None;
    for attempt in 0..6 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let names = link.read_model_names(space, space_count(space))?;
        let got = names.get(slot.saturating_sub(1)).cloned();
        if got.as_deref() == Some(name) {
            return Ok(());
        }
        last = got;
    }
    bail!(
        "el pedal confirmó los frames pero el slot {slot} se llama {:?} (esperado {name:?})",
        last.unwrap_or_else(|| "<vacío>".into())
    )
}

fn space_count(space: u32) -> usize {
    if space == protocol::SPACE_CAB_NAMES {
        CAB_SLOTS
    } else {
        AMP_SLOTS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_fields_match_the_capture() {
        assert_eq!(amp_save_field(1).unwrap(), 0);
        assert_eq!(amp_save_field(119).unwrap(), 118);
        assert_eq!(amp_save_field(120).unwrap(), 119);
        assert_eq!(cab_save_field(1).unwrap(), 256);
        assert_eq!(cab_save_field(100).unwrap(), 355);
        assert!(amp_save_field(0).is_err());
        assert!(amp_save_field(121).is_err());
        assert!(cab_save_field(0).is_err());
        assert!(cab_save_field(101).is_err());
    }

    #[test]
    fn chunks_cover_the_blob_with_last_partial() {
        let blob = vec![0u8; 7836];
        let frames = data_frames(&blob);
        assert_eq!(frames.len(), 8);
        let last = protocol::parse(frames.last().unwrap(), true).unwrap();
        assert_eq!(last.field, 7 * CHUNK as u32);
        assert_eq!(last.payload.len(), 7836 - 7 * CHUNK);
    }
}
