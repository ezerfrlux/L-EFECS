//! The L-EFCS egui application.

use eframe::egui;
use std::time::{Duration, Instant};

use crate::catalog::{self, Catalog};
use crate::midi::{self, DeviceInfo, MidiLink};
use crate::preset::{self, Preset};

pub struct LefcsApp {
    devices: Vec<DeviceInfo>,
    selected_device: usize,
    link: Option<MidiLink>,

    bank: Vec<Preset>,
    current: Preset,
    current_slot: usize,
    active_block: usize,

    status: String,
    error: Option<String>,
    last_poll: Option<Instant>,
    device_preset: Option<u8>,
    save_slot: usize,
    show_about: bool,
}

impl LefcsApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let bank = preset::parse_bank(include_bytes!("../assets/mk300_am4_preset.bin"));
        let current = bank.first().cloned().unwrap_or_else(Preset::empty);
        let mut app = Self {
            devices: Vec::new(),
            selected_device: 0,
            link: None,
            bank,
            current,
            current_slot: 0,
            active_block: 4,
            status: "Desconectado".into(),
            error: None,
            last_poll: None,
            device_preset: None,
            save_slot: 1,
            show_about: false,
        };
        app.refresh_devices();
        app
    }

    fn refresh_devices(&mut self) {
        match midi::list_devices() {
            Ok(list) => {
                if let Some(best) = list
                    .iter()
                    .position(|d| {
                        let n = d.name.to_ascii_lowercase();
                        n.contains("mk300") || n.contains("mk-300") || n.contains("usb composite") || n.contains("m-vave")
                    })
                {
                    self.selected_device = best;
                } else if self.selected_device >= list.len() {
                    self.selected_device = 0;
                }
                self.devices = list;
                self.error = None;
            }
            Err(e) => {
                self.devices.clear();
                self.error = Some(format!("No se pudieron listar los puertos MIDI: {e}"));
            }
        }
    }

    fn connect(&mut self) {
        let Some(dev) = self.devices.get(self.selected_device).cloned() else {
            self.error = Some("No hay ningún puerto MIDI seleccionado".into());
            return;
        };
        match MidiLink::open(&dev) {
            Ok(mut link) => {
                self.status = format!("Conectado a {}", dev.name);
                match link.read_preset() {
                    Ok(p) => {
                        self.current = p;
                        self.error = None;
                    }
                    Err(e) => self.error = Some(format!("Conectado, pero no pude leer el preset: {e}")),
                }
                self.link = Some(link);
                self.last_poll = None;
            }
            Err(e) => {
                self.error = Some(format!("No pude conectar: {e}"));
                self.link = None;
            }
        }
    }

    fn disconnect(&mut self) {
        self.link = None;
        self.status = "Desconectado".into();
        self.device_preset = None;
    }

    fn connected(&self) -> bool {
        self.link.is_some()
    }

    fn set_status_err(&mut self, res: anyhow::Result<()>) {
        match res {
            Ok(()) => self.error = None,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn poll_status(&mut self) {
        let Some(link) = self.link.as_mut() else { return };
        match link.status() {
            Ok(payload) => {
                self.device_preset = payload.first().copied();
                self.last_poll = Some(Instant::now());
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Poll falló: {e}")),
        }
    }

    fn load_slot(&mut self, slot: usize) {
        self.current_slot = slot;
        if let Some(link) = self.link.as_mut() {
            if let Err(e) = link.load_preset(slot) {
                self.error = Some(format!("Load falló: {e}"));
                return;
            }
            match link.read_preset() {
                Ok(p) => {
                    self.current = p;
                    self.error = None;
                }
                Err(e) => self.error = Some(format!("No pude leer el buffer: {e}")),
            }
            self.device_preset = Some(slot as u8);
        } else if let Some(p) = self.bank.get(slot) {
            self.current = p.clone();
        }
    }

    fn reread_edit_buffer(&mut self) {
        let Some(link) = self.link.as_mut() else {
            self.error = Some("Conectá el pedal para leer el buffer".into());
            return;
        };
        match link.read_preset() {
            Ok(p) => {
                self.current = p;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Lectura falló: {e}")),
        }
    }

    /// Read all 160 slot images so the list shows the names stored in the pedal.
    fn sync_presets(&mut self) {
        let Some(link) = self.link.as_mut() else {
            self.error = Some("Conectá el pedal para sincronizar".into());
            return;
        };
        let mut read = Vec::with_capacity(preset::SLOTS);
        for slot in 0..preset::SLOTS {
            match link.read_slot(slot) {
                Ok(p) => read.push(p),
                Err(e) => {
                    self.error = Some(format!("Sincronización cortada en slot {}: {e}", slot + 1));
                    break;
                }
            }
        }
        let n = read.len();
        for (dst, p) in self.bank.iter_mut().zip(read) {
            *dst = p;
        }
        if n == preset::SLOTS {
            self.error = None;
            self.status = format!("{n} presets sincronizados");
        }
    }

    fn save_to_slot(&mut self) {
        let Some(link) = self.link.as_mut() else {
            self.error = Some("Conectá el pedal para guardar".into());
            return;
        };
        self.status = format!("Guardando en slot {}…", self.save_slot);
        match link.save_preset(self.save_slot.saturating_sub(1), &self.current) {
            Ok(()) => {
                self.status = format!("Guardado en slot {}", self.save_slot);
                self.error = None;
                if let Some(p) = self.bank.get_mut(self.save_slot - 1) {
                    *p = self.current.clone();
                }
            }
            Err(e) => {
                self.status = "Error al guardar".into();
                self.error = Some(e.to_string());
            }
        }
    }

    fn send_knob(&mut self, block: usize, knob: usize, value: i16) {
        if let Some(link) = self.link.as_mut() {
            if let Err(e) = link.set_knob(block, knob, value) {
                self.error = Some(e.to_string());
            }
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("presets")
            .resizable(true)
            .default_size(290.0)
            .show(ui, |ui| {
                ui.heading("Presets");
                ui.label(format!("{} slots", self.bank.len()));
                if ui
                    .button("Sincronizar nombres")
                    .on_hover_text("Lee los 160 slots del pedal para traer sus nombres reales")
                    .clicked()
                {
                    self.sync_presets();
                }
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut clicked = None;
                    for (i, p) in self.bank.iter().enumerate() {
                        let selected = i == self.current_slot;
                        let label = format!("{:03}  {}", i + 1, p.name());
                        if ui.selectable_label(selected, label).clicked() {
                            clicked = Some(i);
                        }
                    }
                    if let Some(i) = clicked {
                        self.load_slot(i);
                    }
                });
            });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("L-EFCS").strong());
                ui.separator();
                ui.label("Puerto:");
                let selected_name = self
                    .devices
                    .get(self.selected_device)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| "<ninguno>".into());
                egui::ComboBox::from_id_salt("device")
                    .selected_text(selected_name)
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        for (i, d) in self.devices.iter().enumerate() {
                            ui.selectable_value(&mut self.selected_device, i, &d.name);
                        }
                    });
                if ui.button("↻").on_hover_text("Buscar puertos MIDI").clicked() {
                    self.refresh_devices();
                }
                if self.connected() {
                    if ui.button("Desconectar").clicked() {
                        self.disconnect();
                    }
                } else if ui.button("Conectar").clicked() {
                    self.connect();
                }
                ui.separator();
                if ui
                    .button("Estado")
                    .on_hover_text("Leer el bloque global (preset actual)")
                    .clicked()
                {
                    self.poll_status();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(&self.status).weak());
                });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot, color) = if self.connected() {
                    ("●", egui::Color32::from_rgb(80, 200, 120))
                } else {
                    ("●", egui::Color32::from_rgb(160, 160, 160))
                };
                ui.colored_label(color, dot);
                ui.label(if self.connected() {
                    "MIDI conectado"
                } else {
                    "Sin conexión (modo edición offline)"
                });
                if let Some(idx) = self.device_preset {
                    ui.separator();
                    ui.label(format!("Pedal: preset [{}]", idx as usize + 1));
                }
                if let Some(t) = self.last_poll {
                    ui.label(format!("· poll {:.1?}", t.elapsed()));
                }
                if let Some(err) = &self.error {
                    ui.separator();
                    ui.colored_label(egui::Color32::from_rgb(230, 100, 100), err);
                }
            });
        });
    }

    fn central(&mut self, ui: &mut egui::Ui) {
        let catalog = catalog::catalog();
        egui::CentralPanel::default().show(ui, |ui| {
            self.preset_header(ui);
            ui.add_space(6.0);
            self.chain_bar(ui, catalog);
            ui.add_space(8.0);
            self.block_editor(ui, catalog);
        });
    }

    fn preset_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Slot {:03}", self.current_slot + 1));
            let mut name = self.current.name();
            if ui
                .add(egui::TextEdit::singleline(&mut name).desired_width(220.0))
                .changed()
            {
                self.current.set_name(&name);
            }
            ui.separator();
            ui.label("Vol");
            let mut vol = self.current.volume() as i32;
            if ui.add(egui::Slider::new(&mut vol, 0..=100)).changed() {
                self.current.set_volume(vol as i16);
                if let Some(link) = self.link.as_mut() {
                    let _ = link.set_volume(vol as i16);
                }
            }
            ui.label("BPM");
            let mut bpm = self.current.bpm() as i32;
            if ui.add(egui::Slider::new(&mut bpm, 40..=240)).changed() {
                self.current.set_bpm(bpm as i16);
                if let Some(link) = self.link.as_mut() {
                    let _ = link.set_bpm(bpm as i16);
                }
            }
            ui.label("Pan");
            let mut pan = self.current.pan() as i32;
            if ui.add(egui::Slider::new(&mut pan, -50..=50)).changed() {
                self.current.set_pan(pan as i16);
                if let Some(link) = self.link.as_mut() {
                    let _ = link.set_pan(pan as i16);
                }
            }
        });

        ui.horizontal(|ui| {
            if ui.button("Leer del pedal").clicked() {
                self.reread_edit_buffer();
            }
            ui.separator();
            ui.label("Guardar en slot");
            ui.add(egui::DragValue::new(&mut self.save_slot).range(1..=160));
            if ui.button("Guardar").clicked() {
                self.save_to_slot();
            }
            ui.separator();
            if ui.button("Acerca de").clicked() {
                self.show_about = true;
            }
        });
    }

    fn chain_bar(&mut self, ui: &mut egui::Ui, catalog: &Catalog) {
        ui.horizontal_wrapped(|ui| {
            for (pos, &block) in self.current.chain().iter().enumerate() {
                let block = block as usize;
                if block >= preset::BLOCKS.len() {
                    continue;
                }
                if pos > 0 {
                    ui.label("›");
                }
                let enabled = self.current.enabled(block);
                let label = format!(
                    "{} {}",
                    preset::BLOCKS[block],
                    if enabled { "●" } else { "○" }
                );
                let mut text = egui::RichText::new(label);
                if !enabled {
                    text = text.weak();
                }
                let resp = ui.selectable_label(self.active_block == block, text);
                if resp.clicked() {
                    self.active_block = block;
                }
                let model = catalog.model_name(block, self.current.model(block));
                resp.on_hover_text(model);
            }
        });
    }

    fn block_editor(&mut self, ui: &mut egui::Ui, catalog: &Catalog) {
        let block = self.active_block.min(preset::BLOCKS.len() - 1);
        ui.horizontal(|ui| {
            ui.heading(preset::BLOCKS[block]);
            let mut on = self.current.enabled(block);
            if ui.checkbox(&mut on, "activo").changed() {
                self.current.set_enabled(block, on);
                if let Some(link) = self.link.as_mut() {
                    let _ = link.set_enabled(block, on);
                }
            }
        });

        let model_index = self.current.model(block);
        let model_name = catalog.model_name(block, model_index);
        let models: Vec<(u8, String)> = catalog
            .block(block)
            .map(|b| b.models.iter().map(|m| (m.index, m.name.clone())).collect())
            .unwrap_or_default();

        let mut chosen = model_index;
        egui::ComboBox::from_id_salt(format!("model-{block}"))
            .selected_text(model_name)
            .width(320.0)
            .show_ui(ui, |ui| {
                for (idx, name) in &models {
                    ui.selectable_value(&mut chosen, *idx, name);
                }
            });
        if chosen != model_index {
            self.current.set_model(block, chosen);
            if let Some(link) = self.link.as_mut() {
                if let Err(e) = link.set_model(block, chosen) {
                    self.error = Some(e.to_string());
                } else {
                    // The pedal resets this block's knobs to the model defaults.
                    match link.read_block_knobs(block) {
                        Ok(knobs) => {
                            for (k, v) in knobs.iter().enumerate() {
                                self.current.set_knob(block, k, *v);
                            }
                        }
                        Err(e) => self.error = Some(format!("Knobs no releídos: {e}")),
                    }
                }
            }
        }

        ui.add_space(8.0);
        let model = catalog.model(block, self.current.model(block));
        let knob_count = model.map(|m| m.knobs.len().max(1)).unwrap_or(8);
        egui::Grid::new(format!("knobs-{block}"))
            .num_columns(2)
            .spacing([16.0, 10.0])
            .show(ui, |ui| {
                for k in 0..knob_count.min(preset::KNOBS_PER_BLOCK) {
                    let label = model
                        .map(|m| m.knob_name(k))
                        .unwrap_or_else(|| format!("Knob {}", k + 1));
                    let (lo, hi) = knob_range(block, &label);
                    let mut value = self.current.knob(block, k) as i32;
                    ui.label(label.clone());
                    let changed = ui
                        .add(egui::Slider::new(&mut value, lo..=hi).suffix(suffix(block, &label)))
                        .changed();
                    if changed {
                        self.current.set_knob(block, k, value as i16);
                        self.send_knob(block, k, value as i16);
                    }
                    ui.end_row();
                }
            });

        if self.show_about {
            let mut open = self.show_about;
            egui::Window::new("Acerca de L-EFCS")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label("L-EFCS — editor nativo para M-VAVE MK-300");
                    ui.label("Rust + egui · protocolo SysEx de M-EFCS");
                    ui.label("Datos de catálogo: jpfaria/mvave (MIT)");
                    ui.label("No afiliado a M-VAVE.");
                });
            self.show_about = open;
        }
    }
}

impl eframe::App for LefcsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Refresh the global status once per second while connected.
        if self.connected() && self.last_poll.map(|t| t.elapsed() > Duration::from_secs(1)).unwrap_or(true) {
            self.poll_status();
        }
        if self.connected() {
            ui.ctx().request_repaint_after(Duration::from_secs(2));
        }

        self.top_bar(ui);
        self.side_panel(ui);
        self.status_bar(ui);
        self.central(ui);
    }
}

fn suffix(block: usize, name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if block == 6 {
        " dB"
    } else if n.contains("time") {
        " ms"
    } else {
        ""
    }
}

/// Best-effort knob ranges. The protocol does not expose them; the editor uses
/// per-knob min/max and the catalog only carries names and defaults.
fn knob_range(block: usize, name: &str) -> (i32, i32) {
    let n = name.to_ascii_lowercase();
    if n.contains("sync") || n == "on" || n == "off" {
        (0, 1)
    } else if n.contains("time") {
        (0, 1000)
    } else if n.contains("thd") || n.contains("threshold") {
        (-80, 0)
    } else if n.contains("speed") {
        (0, 100)
    } else if block == 6 {
        (-18, 18)
    } else if n.contains("pan") {
        (-50, 50)
    } else {
        (0, 100)
    }
}
