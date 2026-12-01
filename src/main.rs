//! L-EFCS — native Linux editor for the M-VAVE MK-300.

mod app;
mod backup;
mod catalog;
mod midi;
mod preset;
mod protocol;
mod theme;
mod widgets;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--check") {
        self_check();
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--backup") {
        let target = args
            .get(pos + 1)
            .filter(|a| !a.starts_with('-'))
            .map(std::path::PathBuf::from);
        if let Err(e) = run_backup(target) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--load") {
        let slot: usize = match args.get(pos + 1).and_then(|a| a.parse().ok()) {
            Some(slot) => slot,
            None => {
                eprintln!("uso: l-efcs --load <slot 0-159>");
                return Ok(());
            }
        };
        if let Err(e) = run_load(slot) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--rename") {
        let name = match args.get(pos + 1) {
            Some(name) => name.clone(),
            None => {
                eprintln!("uso: l-efcs --rename <nombre>");
                return Ok(());
            }
        };
        if let Err(e) = run_rename(&name) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--states") {
        if let Err(e) = run_states() {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--status") {
        if let Err(e) = run_status() {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--amps") {
        if let Err(e) = run_amps() {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--probe") {
        if let Err(e) = run_probe() {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--chain") {
        if let Err(e) = run_chain(args.iter().any(|a| a == "--test")) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "L-EFCS — editor nativo para M-VAVE MK-300\n\n\
             Uso:\n  l-efcs                  abre la interfaz\n  l-efcs --check          diagnóstico sin GUI\n  l-efcs --states         muestra qué bloques están activos en el buffer\n  l-efcs --rename <nom>   renombra el preset actual en el buffer del pedal\n  l-efcs --backup [dir]   respaldo (solo lectura) del banco de 160 presets\n  l-efcs --chain [--test] lee (y prueba de ida y vuelta) el orden del buffer\n  l-efcs --help           esta ayuda"
        );
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([960.0, 600.0])
            .with_title("L-EFCS"),
        ..Default::default()
    };

    eframe::run_native(
        "L-EFCS",
        options,
        Box::new(|cc| Ok(Box::new(app::LefcsApp::new(cc)))),
    )
}

/// Read-only backup of all 160 stored presets.
fn run_backup(target: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    println!("Conectando a {}…", dev.name);
    let mut link = midi::MidiLink::open(&dev)?;
    println!("Leyendo 160 slots (solo lectura, no se escribe nada)…");
    let dir = target.unwrap_or_else(backup::default_dir);
    let path = backup::write_bank(&mut link, &dir)?;
    println!("Respaldo guardado en {}", path.display());
    println!("Manifiesto: {}", path.with_extension("json").display());
    Ok(())
}

/// Print the edit buffer's chain order. With `test`, rotate it, read it back and
/// restore the original bytes. Only the volatile edit buffer is touched, never
/// flash storage (no COMMIT frame is sent).
fn run_chain(test: bool) -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    println!("Conectando a {}…", dev.name);
    let mut link = midi::MidiLink::open(&dev)?;
    let original = link.read_preset()?.chain();
    println!("cadena actual: {original:?}");

    if !test {
        return Ok(());
    }

    // Remember which stored preset is loaded, so we can reload it from flash as
    // a last-resort restore of the edit buffer.
    let current_slot = link.status().ok().and_then(|p| p.first().copied());
    println!("slot actual en el pedal: {current_slot:?}");

    let mut rotated = original;
    rotated.rotate_left(1);
    println!("probando escritura temporal: {rotated:?}");
    let result = link.set_chain(rotated);
    match &result {
        Ok(()) => println!(
            "lectura:                  {:?}",
            link.read_preset()?.chain()
        ),
        Err(e) => println!("escritura rechazada: {e:#}"),
    }

    // Always restore the original order.
    for attempt in 1..=3 {
        match link.set_chain(original) {
            Ok(()) => {
                let now = link.read_preset()?.chain();
                if now == original {
                    println!("restaurada (intento {attempt}): {now:?}");
                    break;
                }
            }
            Err(e) => println!("restauración falló (intento {attempt}): {e:#}"),
        }
        if attempt == 3 {
            if let Some(slot) = current_slot {
                println!("recargando el preset {slot} desde flash…");
                link.load_preset(slot as usize)?;
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            let now = link.read_preset()?.chain();
            println!("cadena final: {now:?}");
            if now != original {
                anyhow::bail!("no se pudo restaurar la cadena original");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    if result.is_err() {
        anyhow::bail!("el pedal no aceptó el reordenamiento");
    }

    println!("OK: ida y vuelta correcta, cadena original restaurada (sin guardar en flash)");
    Ok(())
}

/// Write one knob in the volatile edit buffer, read it back and restore it.
fn run_probe() -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    let mut link = midi::MidiLink::open(&dev)?;
    let before = link.read_block_knobs(0)?;
    println!("bloque 0 (WAH) perillas: {before:?}");
    let v = if before[0] < 100 {
        before[0] + 1
    } else {
        before[0] - 1
    };
    println!("escribiendo perilla 0 = {v}…");
    link.set_knob(0, 0, v)?;
    std::thread::sleep(std::time::Duration::from_millis(150));
    let after = link.read_block_knobs(0)?;
    println!("releída:                  {after:?}");
    link.set_knob(0, 0, before[0])?;
    std::thread::sleep(std::time::Duration::from_millis(150));
    let restored = link.read_block_knobs(0)?;
    println!("restaurada:               {restored:?}");
    if after[0] != v {
        anyhow::bail!("el pedal no aplicó la escritura de perilla (ack pero sin efecto)");
    }
    if restored[0] != before[0] {
        anyhow::bail!("no se pudo restaurar la perilla 0");
    }
    println!("OK: las escrituras al buffer se aplican y se restauraron");
    Ok(())
}

/// Rename the edit buffer (volatile) and verify the pedal reads it back.
fn run_rename(name: &str) -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    let mut link = midi::MidiLink::open(&dev)?;
    let before = link.read_preset()?.name();
    println!("nombre actual: {before:?}");
    let how = link.set_name(name)?;
    let after = link.read_preset()?.name();
    println!("nombre nuevo:  {after:?} ({how:?})");
    Ok(())
}

/// Print the edit buffer's block on/off flags.
fn run_states() -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    let mut link = midi::MidiLink::open(&dev)?;
    let flags = link.read_enabled()?;
    for (name, flag) in preset::BLOCKS.iter().zip(flags.iter()) {
        println!("{name:>4}: {}", if *flag != 0 { "ON" } else { "off" });
    }
    Ok(())
}

fn run_status() -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    let mut link = midi::MidiLink::open(&dev)?;
    let payload = link.status()?;
    println!("{}: {} bytes", dev.name, payload.len());
    for (i, chunk) in payload.chunks(16).enumerate() {
        let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
        let dec: Vec<String> = chunk.iter().map(|b| format!("{b:3}")).collect();
        println!("{:04x}  {:<48} {}", i * 16, hex.join(" "), dec.join(" "));
    }
    Ok(())
}

fn run_amps() -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    let mut link = midi::MidiLink::open(&dev)?;
    let cat = catalog::catalog();
    let amps = link.read_model_names(protocol::SPACE_AMP_NAMES, 120)?;
    println!("{}: {} AMPs en la pedalera", dev.name, amps.len());
    for (i, name) in amps.iter().enumerate() {
        let factory = cat.model_name(4, i as u8);
        if *name != factory {
            println!("  [{:03}] {name}  (fábrica: {factory})", i + 1);
        }
    }
    Ok(())
}

fn run_load(slot: usize) -> anyhow::Result<()> {
    let dev = midi::find_device()?;
    let mut link = midi::MidiLink::open(&dev)?;
    let before = link.status()?.first().copied();
    link.load_preset(slot)?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    let after = link.status()?.first().copied();
    println!("pedido: slot {slot} (0-based) · status antes {before:?} · después {after:?}");
    Ok(())
}

fn self_check() {
    let cat = catalog::catalog();
    let models: usize = cat.blocks.iter().map(|b| b.models.len()).sum();
    println!("catálogo: {} bloques, {} modelos", cat.blocks.len(), models);

    let bank = preset::parse_bank(include_bytes!("../assets/mk300_am4_preset.bin"));
    println!("banco de fábrica: {} presets", bank.len());
    if let Some(first) = bank.first() {
        println!(
            "  [001] {:?} vol={} bpm={} pan={} cadena={:?}",
            first.name(),
            first.volume(),
            first.bpm(),
            first.pan(),
            first.chain()
        );
    }

    match midi::list_devices() {
        Ok(devices) if devices.is_empty() => println!("MIDI: sin puertos emparejados"),
        Ok(devices) => {
            println!("MIDI: {} puerto(s)", devices.len());
            for d in devices {
                println!("  - {}", d.name);
            }
        }
        Err(e) => println!("MIDI: no disponible ({e})"),
    }
}
