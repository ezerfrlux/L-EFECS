//! L-EFCS — native Linux editor for the M-VAVE MK-300.

mod app;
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
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "L-EFCS — editor nativo para M-VAVE MK-300\n\n\
             Uso:\n  l-efcs            abre la interfaz\n  l-efcs --check    diagnóstico sin GUI\n  l-efcs --help     esta ayuda"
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
