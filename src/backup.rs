//! Read-only backups of the MK-300 flash bank.
//!
//! A backup only ever sends read requests: no write frames and no COMMIT, so
//! the stored presets cannot change while it runs.

use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::midi::MidiLink;
use crate::preset;

/// `~/.local/share/l-efcs/backups`
pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/l-efcs/backups")
}

/// Read the 160 presets and write them as a raw 160 × 448 bank plus a JSON
/// manifest with every slot name. Returns the path of the `.bin` file.
pub fn write_bank(link: &mut MidiLink, dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;

    let presets = link.read_all_slots()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("mk300-bank-{stamp}.bin"));

    let mut raw = Vec::with_capacity(presets.len() * preset::SIZE);
    for p in &presets {
        raw.extend_from_slice(&p.raw);
    }
    fs::write(&path, &raw).with_context(|| format!("writing {}", path.display()))?;

    let manifest = serde_json::json!({
        "device": link.name,
        "created_unix": stamp,
        "slots": presets.len(),
        "preset_size": preset::SIZE,
        "names": presets.iter().map(|p| p.name()).collect::<Vec<_>>(),
    });
    fs::write(
        path.with_extension("json"),
        serde_json::to_vec_pretty(&manifest)?,
    )
    .with_context(|| format!("writing {}", path.with_extension("json").display()))?;

    Ok(path)
}
