//! The L-EFCS egui application.

use eframe::egui::{self, Color32, FontId, Frame, Margin, RichText, Stroke};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::backup;
use crate::catalog::{self, Catalog};
use crate::midi::{self, DeviceInfo, MidiLink};
use crate::preset::{self, Preset};
use crate::theme::{self, alpha};
use crate::widgets::{self, CardSpec};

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
    /// Last time the MIDI port list was rescanned while disconnected.
    last_scan: Option<Instant>,
    device_preset: Option<u8>,
    save_slot: usize,
    show_about: bool,
    /// Firmware version reported by the pedal (last byte of the status block).
    firmware: Option<u8>,
    /// Probed firmware version per device while scanning.
    versions: Vec<Option<u8>>,

    /// Index in the chain that is being dragged, and the insertion slot.
    drag_from: Option<usize>,
    drag_to: Option<usize>,

    /// Pending inline rename: when it was typed and which slot it belongs to.
    /// Writes are debounced so a burst of keystrokes only sends the last name.
    name_pending: Option<(Instant, usize)>,

    /// Model name tables read from the connected pedal (block id -> names by index).
    /// Overrides the static factory catalog so user-imported AMPs/IRs/DS appear.
    device_models: HashMap<usize, Vec<String>>,
}

impl LefcsApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);

        // The preset bank is only populated from the pedal on connect.
        let mut app = Self {
            devices: Vec::new(),
            selected_device: 0,
            link: None,
            bank: Vec::new(),
            current: Preset::empty(),
            current_slot: 0,
            active_block: 4,
            status: "Desconectado".into(),
            error: None,
            last_poll: None,
            last_scan: Some(Instant::now()),
            device_preset: None,
            save_slot: 1,
            show_about: false,
            firmware: None,
            versions: Vec::new(),
            drag_from: None,
            drag_to: None,
            name_pending: None,
            device_models: HashMap::new(),
        };
        app.refresh_devices();
        // Convenience for development/demos: connect right away.
        if std::env::var_os("L_EFCS_AUTOCONNECT").is_some() && app.has_mk300() {
            app.connect();
        }
        app
    }

    fn refresh_devices(&mut self) {
        match midi::list_devices() {
            Ok(list) => {
                if let Some(best) = list.iter().position(|d| device_is_mk300(&d.name)) {
                    self.selected_device = best;
                } else if self.selected_device >= list.len() {
                    self.selected_device = 0;
                }
                // Probe the firmware version of compatible devices, like M-EFCS
                // does while it lists them ("Identifying…" → "v76").
                let previous = std::mem::take(&mut self.versions);
                self.versions = list
                    .iter()
                    .enumerate()
                    .map(|(i, d)| {
                        if !device_is_mk300(&d.name) {
                            return None;
                        }
                        // Keep an already-probed version; only open the port
                        // once per device so rescanning is cheap and quiet.
                        previous
                            .get(i)
                            .copied()
                            .flatten()
                            .or_else(|| probe_version(d))
                    })
                    .collect();
                self.devices = list;
                self.error = None;
            }
            Err(e) => {
                self.devices.clear();
                self.versions.clear();
                self.error = Some(format!("No se pudieron listar los puertos MIDI: {e}"));
            }
        }
    }

    fn connect(&mut self) {
        let Some(dev) = self.devices.get(self.selected_device).cloned() else {
            self.error = Some("No hay ningún puerto MIDI seleccionado".into());
            return;
        };
        let mut link = match MidiLink::open(&dev) {
            Ok(link) => link,
            Err(e) => {
                self.error = Some(format!("No pude conectar: {e}"));
                self.link = None;
                return;
            }
        };

        // The status block tells us the firmware version and the active slot.
        let status_payload = match link.status() {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(format!(
                    "El puerto no respondió. ¿Está encendido el pedal y cerrada la app M-EFCS? ({e})"
                ));
                self.link = None;
                return;
            }
        };
        let version = status_payload.last().copied();
        let slot = status_payload.first().copied().unwrap_or(0) as usize;

        match link.read_preset() {
            Ok(p) => {
                self.current = p;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("No pude leer el preset actual: {e}")),
        }

        self.firmware = version;
        if let Some(v) = self.versions.get_mut(self.selected_device) {
            *v = version;
        }
        self.link = Some(link);
        self.last_poll = Some(Instant::now());
        self.current_slot = slot.min(preset::SLOTS.saturating_sub(1));
        self.save_slot = self.current_slot + 1;
        self.device_preset = Some(self.current_slot as u8);
        self.status = match version {
            Some(v) => format!("Conectado a {} · v{v}", dev.name),
            None => format!("Conectado a {}", dev.name),
        };

        // Bring the 160 stored presets from the pedal (read-only) so the list
        // always reflects this exact MK-300, along with the on-device model
        // name tables (so user-imported AMPs/IRs/DS show their real names).
        if let Some(link) = self.link.as_mut() {
            self.device_models = link.read_device_model_names();
        }
        self.sync_presets();
    }

    fn disconnect(&mut self) {
        self.link = None;
        self.bank.clear();
        self.device_models.clear();
        self.current = Preset::empty();
        self.current_slot = 0;
        self.device_preset = None;
        self.firmware = None;
        self.drag_from = None;
        self.drag_to = None;
        self.name_pending = None;
        self.status = "Desconectado".into();
    }

    fn connected(&self) -> bool {
        self.link.is_some()
    }

    fn model_name(&self, catalog: &Catalog, block: usize, index: u8) -> String {
        if let Some(name) = self
            .device_models
            .get(&block)
            .and_then(|names| names.get(index as usize))
            .filter(|s| !s.is_empty())
        {
            return name.clone();
        }
        catalog.model_name(block, index)
    }

    fn has_mk300(&self) -> bool {
        self.devices.iter().any(|d| device_is_mk300(&d.name))
    }

    /// Poll the global/status block. Byte 0 is the preset the pedal is
    /// currently on; it changes when a footswitch changes preset, even if the
    /// app did not ask for it. When that happens the pedal refills its edit
    /// buffer with the new preset, so read it back and follow along.
    fn poll_status(&mut self) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        let payload = match link.status() {
            Ok(payload) => payload,
            Err(e) => {
                self.last_poll = Some(Instant::now());
                self.error = Some(format!("Poll falló: {e}"));
                return;
            }
        };
        self.last_poll = Some(Instant::now());
        self.error = None;

        let Some(slot) = payload.first().copied() else {
            return;
        };
        let slot = slot as usize;
        if slot >= preset::SLOTS {
            return;
        }

        let followed = self.device_preset != Some(slot as u8);
        self.device_preset = Some(slot as u8);
        if !followed {
            // The preset did not change, but the pedal may still have toggled
            // a block with its own footswitch: that lives in the edit buffer
            // and never shows up in the status block.
            self.sync_block_states();
            return;
        }

        // The status byte changes as soon as the footswitch is pressed, but
        // the pedal refills its edit buffer asynchronously. Reading that
        // buffer too early returns the previous preset, which left the slot
        // number updated with the old name. The stored image in the flash
        // bank is stable, so use it as the source of truth and only prefer the
        // edit buffer once its name matches the stored preset.
        let stored = link.read_slot(slot).ok();
        std::thread::sleep(Duration::from_millis(150));
        let buffer = link.read_preset().ok();

        let (chosen, bank_image) = match (stored, buffer) {
            (Some(stored), Some(buffer)) => {
                if stored.name().trim() == buffer.name().trim() {
                    (Some(buffer), Some(stored))
                } else {
                    (Some(stored.clone()), Some(stored))
                }
            }
            (Some(stored), None) => (Some(stored.clone()), Some(stored)),
            (None, Some(buffer)) => (Some(buffer), None),
            (None, None) => (self.bank.get(slot).cloned(), None),
        };

        // Refresh the cached list entry with what is actually stored, so the
        // sidebar and the header can never disagree.
        if let Some(image) = bank_image {
            if let Some(entry) = self.bank.get_mut(slot) {
                *entry = image;
            }
        }

        self.current_slot = slot;
        self.save_slot = slot + 1;
        // A drag in progress refers to the old preset's chain, and a pending
        // rename belongs to the old preset too.
        self.drag_from = None;
        self.drag_to = None;
        self.name_pending = None;
        match chosen {
            Some(p) => {
                let name = p.name();
                self.current = p;
                self.status = format!("Preset {:03} · {name} · seguido desde el pedal", slot + 1);
                self.error = None;
            }
            None => {
                // Leave the slot marked as unknown so the next poll retries
                // instead of keeping the previous name on screen.
                self.device_preset = None;
                self.error = Some(format!(
                    "El pedal cambió al slot {:03} pero no pude leerlo",
                    slot + 1
                ));
            }
        }
    }

    /// Mirror block on/off changes made from the pedal itself (footswitches).
    ///
    /// Only the 11 state bytes at `0x2B` are read, so this can run on every
    /// status poll without touching a rename or the model/knob view.
    fn sync_block_states(&mut self) {
        let flags = {
            let Some(link) = self.link.as_mut() else {
                return;
            };
            match link.read_enabled() {
                Ok(flags) => flags,
                Err(_) => return,
            }
        };
        for (block, &flag) in flags.iter().enumerate() {
            let on = flag != 0;
            if self.current.enabled(block) != on {
                self.current.set_enabled(block, on);
            }
        }
    }

    fn load_slot(&mut self, slot: usize) {
        self.name_pending = None;
        self.current_slot = slot;
        self.save_slot = slot + 1;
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
        self.name_pending = None;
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

    /// Write the inline rename to the pedal's edit buffer. Called on a short
    /// debounce while typing, and immediately on Enter/lost focus. Returns
    /// false when a pending name could not be written.
    fn flush_pending_name(&mut self, force: bool) -> bool {
        let Some((at, slot)) = self.name_pending else {
            return true;
        };
        if !force && at.elapsed() < Duration::from_millis(450) {
            return true;
        }
        self.name_pending = None;

        // A preset change invalidates the pending text.
        if slot != self.current_slot {
            return true;
        }
        let name = self.current.name();
        let Some(link) = self.link.as_mut() else {
            return true;
        };
        // Make sure the pedal is still on the preset this text belongs to; a
        // footswitch change between polls must not rename the new preset.
        match link.status() {
            Ok(payload) if payload.first().copied().map(|b| b as usize) == Some(slot) => {}
            Ok(_) => return true,
            Err(_) => {
                // Could not verify; retry on the next frame instead of writing
                // a name into an unknown preset.
                self.name_pending = Some((Instant::now(), slot));
                return true;
            }
        }
        match link.set_name(&name) {
            Ok(_) => {
                self.status =
                    "Nombre actualizado en el buffer del pedal (pulsá Guardar para fijarlo)".into();
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(format!("No pude escribir el nombre en el pedal: {e}"));
                // Do not leave the UI showing a name the pedal rejected.
                self.reread_edit_buffer();
                false
            }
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
        self.bank = read;
        if n == preset::SLOTS {
            self.error = None;
            self.status = format!("{n} presets sincronizados");
        }
    }

    /// Read-only backup of all 160 stored presets.
    fn backup_now(&mut self) {
        let Some(link) = self.link.as_mut() else {
            self.error = Some("Conectá el pedal para respaldar".into());
            return;
        };
        self.status = "Leyendo los 160 slots para respaldar…".into();
        match backup::write_bank(link, &backup::default_dir()) {
            Ok(path) => {
                self.status = format!("Respaldo guardado en {}", path.display());
                self.error = None;
            }
            Err(e) => {
                self.status = "Falló el respaldo".into();
                self.error = Some(e.to_string());
            }
        }
    }

    fn save_to_slot(&mut self) {
        if !self.flush_pending_name(true) {
            return;
        }
        let slot = self.save_slot.saturating_sub(1);
        let Some(link) = self.link.as_mut() else {
            self.error = Some("Conectá el pedal para guardar".into());
            return;
        };
        self.status = format!("Guardando en slot {}…", slot + 1);
        match link.save_preset(slot, &self.current) {
            Ok(()) => {
                self.status = format!("Guardado en slot {}", slot + 1);
                self.error = None;
                if let Some(p) = self.bank.get_mut(slot) {
                    *p = self.current.clone();
                }
                // save_preset leaves the pedal on the saved slot.
                self.current_slot = slot;
                self.device_preset = Some(slot as u8);
                self.save_slot = slot + 1;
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

    fn set_enabled(&mut self, block: usize, on: bool) {
        self.current.set_enabled(block, on);
        if let Some(link) = self.link.as_mut() {
            if let Err(e) = link.set_enabled(block, on) {
                self.error = Some(e.to_string());
            }
        }
    }

    // ---------------------------------------------------------------- chrome

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .frame(
                Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(Margin::symmetric(14, 10))
                    .stroke(Stroke::new(1.0, theme::BORDER)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Brand mark: three little stacked bars, TONE3000-style.
                    let (mark, _) =
                        ui.allocate_exact_size(egui::vec2(22.0, 26.0), egui::Sense::hover());
                    let p = ui.painter();
                    for (i, c) in [theme::BLUE, theme::VIOLET, theme::ORANGE]
                        .iter()
                        .enumerate()
                    {
                        let h = 26.0 - i as f32 * 7.0;
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(mark.left() + i as f32 * 7.0, mark.bottom() - h),
                            egui::vec2(5.0, h),
                        );
                        p.rect_filled(rect, 2, *c);
                    }

                    ui.label(RichText::new("L-EFCS").size(19.0).strong());
                    ui.label(
                        RichText::new("MK-300")
                            .size(11.0)
                            .color(theme::MUTED)
                            .strong(),
                    );

                    ui.add_space(14.0);
                    ui.separator();

                    let dot = if self.connected() {
                        theme::GREEN
                    } else {
                        theme::MUTED
                    };
                    ui.colored_label(dot, "●");

                    if self.connected() {
                        let name = self
                            .devices
                            .get(self.selected_device)
                            .map(|d| short_name(&d.name))
                            .unwrap_or_else(|| "MK-300".into());
                        ui.label(RichText::new(name).size(12.5).strong());
                        if let Some(v) = self.firmware {
                            ui.label(
                                RichText::new(format!("v{v}"))
                                    .size(11.0)
                                    .color(theme::GREEN),
                            );
                        }
                        if ui.button("Desconectar").clicked() {
                            self.disconnect();
                        }
                    } else {
                        ui.label(
                            RichText::new("Sin pedal conectado")
                                .size(12.0)
                                .color(theme::MUTED),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Acerca de").clicked() {
                            self.show_about = true;
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .frame(
                Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(Margin::symmetric(14, 6))
                    .stroke(Stroke::new(1.0, theme::BORDER)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let color = if self.connected() {
                        theme::GREEN
                    } else {
                        theme::MUTED
                    };
                    ui.colored_label(color, "●");
                    let left = if let Some(err) = &self.error {
                        RichText::new(err).size(11.5).color(theme::RED)
                    } else {
                        RichText::new(&self.status).size(11.5).color(theme::MUTED)
                    };
                    ui.add(egui::Label::new(left).truncate());

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.connected() {
                            let slot = self
                                .device_preset
                                .map(|p| format!(" · pedal en {:03}", p as usize + 1))
                                .unwrap_or_default();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{} presets{slot}", self.bank.len()))
                                        .size(11.0)
                                        .color(theme::MUTED),
                                )
                                .truncate(),
                            );
                        }
                    });
                });
            });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("presets")
            .resizable(true)
            .default_size(250.0)
            .frame(
                Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(Margin::symmetric(10, 10))
                    .stroke(Stroke::new(1.0, theme::BORDER)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("PRESETS")
                            .size(11.0)
                            .strong()
                            .color(theme::MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("Respaldo").size(11.5)))
                            .on_hover_text(
                                "Copia de seguridad de los 160 presets (solo lectura).\nSe guarda en ~/.local/share/l-efcs/backups",
                            )
                            .clicked()
                        {
                            self.backup_now();
                        }
                        if ui
                            .add(egui::Button::new(RichText::new("Sincronizar").size(11.5)))
                            .on_hover_text(
                                "Lee los 160 slots del pedal para traer sus nombres reales",
                            )
                            .clicked()
                        {
                            self.sync_presets();
                        }
                    });
                });
                ui.add_space(4.0);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut clicked = None;
                        for (i, p) in self.bank.iter().enumerate() {
                            let selected = i == self.current_slot;
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width() - 10.0, 30.0),
                                egui::Sense::click(),
                            );
                            let painter = ui.painter();
                            let fill = if selected {
                                alpha(theme::BLUE, 55)
                            } else if resp.hovered() {
                                theme::CARD_HI
                            } else {
                                Color32::TRANSPARENT
                            };
                            painter.rect_filled(rect, 8, fill);
                            if selected {
                                painter.rect_filled(
                                    egui::Rect::from_min_size(
                                        rect.min,
                                        egui::vec2(3.0, rect.height()),
                                    ),
                                    2,
                                    theme::BLUE,
                                );
                            }
                            painter.text(
                                egui::pos2(rect.left() + 12.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("{:03}", i + 1),
                                FontId::monospace(11.0),
                                if selected { theme::BLUE } else { theme::MUTED },
                            );
                            painter.text(
                                egui::pos2(rect.left() + 46.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                widgets::elide(&p.name(), 17),
                                FontId::proportional(12.5),
                                if selected { theme::TEXT } else { theme::TEXT },
                            );
                            if resp.clicked() {
                                clicked = Some(i);
                            }
                        }
                        if let Some(i) = clicked {
                            self.load_slot(i);
                        }
                    });
            });
    }

    // ---------------------------------------------------------------- main

    fn central(&mut self, ui: &mut egui::Ui) {
        let catalog = catalog::catalog();
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(18, 14)),
            )
            .show(ui, |ui| {
                if !self.connected() {
                    self.entry_panel(ui);
                    return;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.preset_header(ui);
                        ui.add_space(12.0);
                        self.chain_bar(ui, catalog);
                        ui.add_space(14.0);
                        self.block_editor(ui, catalog);
                        ui.add_space(16.0);
                    });
            });
    }

    /// The connect screen, modelled after M-EFCS: glowing background,
    /// "Scanning devices…" and one rounded card per MIDI device with its
    /// firmware version and a chevron.
    fn entry_panel(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        paint_glow(
            ui.painter(),
            egui::pos2(rect.right() - 90.0, rect.top() + 20.0),
            560.0,
            theme::ORANGE,
            3,
        );
        paint_glow(
            ui.painter(),
            egui::pos2(rect.left() + 80.0, rect.bottom() + 40.0),
            420.0,
            theme::ORANGE,
            2,
        );

        let mut connect_now = false;
        let mut rescan = false;

        ui.add_space((rect.height() * 0.09).clamp(16.0, 60.0));
        ui.vertical_centered(|ui| {
            draw_spinner(ui);
            ui.add_space(10.0);
            ui.label(RichText::new("Conectá tu MK-300").size(27.0).strong());
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Conectalo por USB y encendelo. Si la app M-EFCS está abierta, cerrala para liberar el puerto MIDI.",
                )
                .size(12.5)
                .color(theme::MUTED),
            );
            ui.add_space(20.0);

            let width = 540.0_f32.min((ui.available_width() - 48.0).max(320.0));
            if !self.has_mk300() {
                ui.label(
                    RichText::new(if self.devices.is_empty() {
                        "No hay puertos MIDI. Conectá el pedal por USB."
                    } else {
                        "No se encontró un MK-300. Revisá el cable y que la app M-EFCS esté cerrada."
                    })
                    .size(12.0)
                    .color(theme::MUTED),
                );
                ui.add_space(12.0);
            }

            let devices = self.devices.clone();
            for (i, dev) in devices.iter().enumerate() {
                let compatible = device_is_mk300(&dev.name);
                if !compatible {
                    continue;
                }
                let version = self.versions.get(i).copied().flatten();
                let sense = if compatible {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let (card, resp) =
                    ui.allocate_exact_size(egui::vec2(width, 66.0), sense);
                draw_device_card(
                    ui.painter(),
                    card,
                    &dev.name,
                    version,
                    compatible,
                    resp.hovered(),
                );
                if resp.clicked() && compatible {
                    self.selected_device = i;
                    connect_now = true;
                }
                ui.add_space(8.0);
            }

            ui.add_space(10.0);
            if self.has_mk300() {
                let button = egui::Button::new(
                    RichText::new("Conectar")
                        .size(15.0)
                        .strong()
                        .color(egui::Color32::from_rgb(20, 12, 4)),
                )
                .fill(theme::ORANGE)
                .corner_radius(10)
                .min_size(egui::vec2(230.0, 42.0));
                if ui.add(button).clicked() {
                    connect_now = true;
                }
            } else {
                ui.label(
                    RichText::new("Buscando el MK-300…")
                        .size(12.5)
                        .color(theme::MUTED),
                );
                if ui.button("Volver a buscar").clicked() {
                    rescan = true;
                }
            }

            ui.add_space(20.0);
            ui.label(
                RichText::new(
                    "Los 160 presets se leen del pedal al conectar. L-EFCS no guarda nada hasta que pulses Guardar.",
                )
                .size(11.0)
                .color(theme::MUTED),
            );

            if let Some(err) = &self.error {
                ui.add_space(8.0);
                ui.label(RichText::new(err).size(11.5).color(theme::RED));
            }
        });

        if rescan {
            self.refresh_devices();
        }
        if connect_now {
            self.connect();
        }
    }

    fn preset_header(&mut self, ui: &mut egui::Ui) {
        let slot_color = theme::block_color(self.active_block);
        Frame::new()
            .fill(theme::CARD)
            .corner_radius(16)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                let name_w = (ui.available_width() - 100.0).clamp(120.0, 420.0);
                ui.horizontal(|ui| {
                    let (badge, _) =
                        ui.allocate_exact_size(egui::vec2(64.0, 42.0), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(badge, 10, alpha(slot_color, 40));
                    p.text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{:03}", self.current_slot + 1),
                        FontId::monospace(19.0),
                        theme::TEXT,
                    );

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("PRESET")
                                .size(9.5)
                                .strong()
                                .color(theme::MUTED),
                        );
                        let mut name = self.current.name();
                        let resp = ui.add_sized(
                            [name_w, 28.0],
                            egui::TextEdit::singleline(&mut name)
                                .font(FontId::proportional(22.0))
                                .frame(Frame::NONE)
                                .margin(Margin::ZERO),
                        );
                        if resp.changed() {
                            self.current.set_name(&name);
                            if self.connected() {
                                self.name_pending = Some((Instant::now(), self.current_slot));
                            }
                        }
                        if resp.lost_focus() && self.name_pending.is_some() {
                            // Make the next frame flush immediately.
                            self.name_pending =
                                Some((Instant::now() - Duration::from_secs(1), self.current_slot));
                        }
                    });
                });

                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    if ui.button("Leer pedal").clicked() {
                        self.reread_edit_buffer();
                    }
                    ui.label(RichText::new("Guardar en").size(11.5).color(theme::MUTED));
                    ui.add(
                        egui::DragValue::new(&mut self.save_slot)
                            .range(1..=160)
                            .prefix("slot "),
                    );
                    if ui.button("Guardar").clicked() {
                        self.save_to_slot();
                    }
                });

                ui.add_space(10.0);

                Frame::new()
                    .fill(theme::BG)
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            knob_line(ui, "VOL", self.current.volume(), theme::GREEN, |v| {
                                self.current.set_volume(v);
                                if let Some(link) = self.link.as_mut() {
                                    let _ = link.set_volume(v);
                                }
                            });
                            ui.separator();
                            knob_line(ui, "BPM", self.current.bpm(), theme::AMBER, |v| {
                                self.current.set_bpm(v);
                                if let Some(link) = self.link.as_mut() {
                                    let _ = link.set_bpm(v);
                                }
                            });
                            ui.separator();
                            knob_line(ui, "PAN", self.current.pan(), theme::CYAN, |v| {
                                self.current.set_pan(v);
                                if let Some(link) = self.link.as_mut() {
                                    let _ = link.set_pan(v);
                                }
                            });
                        });
                    });
            });
    }

    fn chain_bar(&mut self, ui: &mut egui::Ui, catalog: &Catalog) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("CADENA DE EFECTOS")
                    .size(11.0)
                    .strong()
                    .color(theme::MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("arrastrá para reordenar · clic para editar · doble clic on/off")
                        .size(10.5)
                        .color(theme::MUTED),
                );
            });
        });
        ui.add_space(4.0);

        let chain = self.current.chain();
        let mut clicked = None;
        let mut toggled = None;
        let mut drag_started = None;
        let mut rows: Vec<(usize, egui::Rect)> = Vec::new();

        egui::ScrollArea::horizontal()
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::TOP), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let mut prev_right: Option<(egui::Pos2, Color32)> = None;

                    for (pos, &block) in chain.iter().enumerate() {
                        let block = block as usize;
                        if block >= preset::BLOCKS.len() {
                            continue;
                        }

                        if let Some((from, tone)) = prev_right {
                            let (gap, _) = ui.allocate_exact_size(
                                egui::vec2(widgets::CARD_GAP, widgets::CARD_H),
                                egui::Sense::hover(),
                            );
                            let to = egui::pos2(gap.right(), gap.center().y);
                            widgets::draw_cable(ui.painter(), from, to, tone);
                        }

                        let width = widgets::card_width(block);
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(width, widgets::CARD_H),
                            egui::Sense::click_and_drag(),
                        );

                        let enabled = self.current.enabled(block);
                        let model = self.model_name(catalog, block, self.current.model(block));

                        let cat_model = catalog.model(block, self.current.model(block));
                        let knobs = [0usize, 1, 2].map(|k| {
                            let knob_name = cat_model
                                .map(|m| m.knob_name(k))
                                .unwrap_or_else(|| String::from("Knob"));
                            let (lo, hi) = knob_range(block, &knob_name);
                            let span = (hi - lo).max(1) as f32;
                            ((self.current.knob(block, k) as f32 - lo as f32) / span)
                                .clamp(0.0, 1.0)
                        });

                        let dragging = self.drag_from.is_some();
                        let spec = CardSpec {
                            block,
                            title: preset::BLOCKS[block],
                            model: &model,
                            enabled,
                            selected: self.active_block == block,
                            hovered: resp.hovered() && !dragging,
                            knobs,
                        };
                        widgets::draw_card(ui.painter(), rect, &spec);

                        if resp.drag_started() {
                            drag_started = Some(pos);
                        }
                        if resp.clicked() {
                            clicked = Some(block);
                        }
                        if resp.double_clicked() {
                            toggled = Some((block, !enabled));
                        }
                        if !dragging {
                            resp.on_hover_text(format!(
                                "{}\n{}\nArrastrá para mover · Clic: editar · Doble clic: {}",
                                preset::BLOCKS[block],
                                model,
                                if enabled { "desactivar" } else { "activar" }
                            ));
                        }

                        rows.push((pos, rect));
                        prev_right = Some((
                            egui::pos2(rect.right(), rect.center().y),
                            theme::block_color(block),
                        ));
                    }
                });
            });

        if let Some(pos) = drag_started {
            self.drag_from = Some(pos);
            self.drag_to = Some(pos);
        }

        if let Some(from) = self.drag_from {
            if let Some(ptr) = ui.ctx().pointer_interact_pos() {
                let mut target = rows.len();
                for (i, (_, r)) in rows.iter().enumerate() {
                    if ptr.x < r.center().x {
                        target = i;
                        break;
                    }
                }
                self.drag_to = Some(target);

                if let Some(block) = chain.get(from) {
                    self.draw_drag_ghost(ui, *block as usize, ptr);
                }

                // Insertion marker.
                if let (Some((_, first)), Some((_, last))) = (rows.first(), rows.last()) {
                    let x = match rows.get(target) {
                        Some((_, r)) => r.left() - widgets::CARD_GAP * 0.5,
                        None => last.right() + widgets::CARD_GAP * 0.5,
                    };
                    ui.painter().line_segment(
                        [
                            egui::pos2(x, first.top() - 4.0),
                            egui::pos2(x, last.bottom() + 4.0),
                        ],
                        egui::Stroke::new(3.0, theme::BLUE),
                    );
                    ui.painter()
                        .circle_filled(egui::pos2(x, first.top() - 6.0), 3.5, theme::BLUE);
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }

            if ui
                .ctx()
                .input(|i| i.pointer.any_released() || !i.pointer.primary_down())
            {
                let from = from;
                let to = self.drag_to.unwrap_or(from);
                self.drag_from = None;
                self.drag_to = None;
                if to != from && to != from + 1 {
                    self.reorder_chain(from, to);
                }
            }
        }

        if let Some(block) = clicked {
            self.active_block = block;
        }
        if let Some((block, on)) = toggled {
            self.set_enabled(block, on);
        }
    }

    /// Move the block at `from` so it lands at insertion slot `to`.
    fn reorder_chain(&mut self, from: usize, to: usize) {
        let mut order: Vec<u8> = self.current.chain().to_vec();
        if from >= order.len() {
            return;
        }
        let block = order.remove(from);
        let mut insert = if to > from { to - 1 } else { to };
        insert = insert.min(order.len());
        order.insert(insert, block);

        let Ok(chain) = <[u8; 11]>::try_from(order) else {
            return;
        };
        if !self.current.set_chain(chain) {
            return;
        }

        match self.link.as_mut() {
            Some(link) => match link.set_chain(chain) {
                Ok(()) => {
                    self.status =
                        "Cadena reordenada en el buffer del pedal (pulsá Guardar para fijarla)"
                            .into();
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(format!("No pude escribir la cadena: {e}"));
                    // Resync with what the pedal really has.
                    self.reread_edit_buffer();
                }
            },
            None => {
                self.status = "Cadena reordenada (offline, sin pedal)".into();
            }
        }
    }

    fn draw_drag_ghost(&self, ui: &mut egui::Ui, block: usize, ptr: egui::Pos2) {
        if block >= preset::BLOCKS.len() {
            return;
        }
        let tone = theme::block_color(block);
        let ghost_id = ui.make_persistent_id("chain-drag-ghost");
        let painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Tooltip, ghost_id));
        let size = egui::vec2(widgets::card_width(block), widgets::CARD_H);
        let rect = egui::Rect::from_min_size(ptr + egui::vec2(14.0, -size.y * 0.5), size);
        painter.rect_filled(
            rect.translate(egui::vec2(0.0, 6.0)),
            14,
            egui::Color32::from_black_alpha(120),
        );
        painter.rect(
            rect,
            14,
            alpha(theme::CARD_HI, 235),
            egui::Stroke::new(1.6, tone),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            preset::BLOCKS[block],
            FontId::proportional(12.5),
            tone,
        );
    }

    fn block_editor(&mut self, ui: &mut egui::Ui, catalog: &Catalog) {
        let block = self.active_block.min(preset::BLOCKS.len() - 1);
        let tone = theme::block_color(block);
        let model_index = self.current.model(block);
        let model_name = self.model_name(catalog, block, model_index);
        let enabled = self.current.enabled(block);

        Frame::new()
            .fill(theme::CARD)
            .corner_radius(16)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (chip, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(chip.center(), 5.0, tone);
                    ui.label(RichText::new(preset::BLOCKS[block]).size(17.0).strong());
                    ui.label(
                        RichText::new(format!("#{block:02}"))
                            .size(10.5)
                            .color(theme::MUTED),
                    );

                    ui.add_space(10.0);
                    let mut on = enabled;
                    if ui
                        .add(
                            egui::Button::new(if on { "● ACTIVO" } else { "○ BYPASS" })
                                .fill(if on { alpha(tone, 45) } else { theme::BG }),
                        )
                        .clicked()
                    {
                        on = !on;
                        self.set_enabled(block, on);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let models: Vec<(u8, String)> = catalog
                            .block(block)
                            .map(|b| {
                                b.models
                                    .iter()
                                    .map(|m| (m.index, self.model_name(catalog, block, m.index)))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut chosen = model_index;
                        egui::ComboBox::from_id_salt(format!("model-{block}"))
                            .selected_text(RichText::new(model_name.clone()).size(12.5))
                            .width(300.0)
                            .show_ui(ui, |ui| {
                                for (idx, name) in &models {
                                    ui.selectable_value(&mut chosen, *idx, name);
                                }
                            });
                        if chosen != model_index {
                            self.change_model(block, chosen);
                        }
                    });
                });

                ui.add_space(10.0);

                let model = catalog.model(block, self.current.model(block));
                let knob_count = model
                    .map(|m| m.knobs.len().max(1))
                    .unwrap_or(8)
                    .min(preset::KNOBS_PER_BLOCK);
                let cols = ((ui.available_width() / 112.0).floor() as usize).clamp(1, 6);

                egui::Grid::new(format!("knobs-{block}"))
                    .num_columns(cols)
                    .spacing([6.0, 6.0])
                    .show(ui, |ui| {
                        for k in 0..knob_count {
                            let label = model
                                .map(|m| m.knob_name(k))
                                .unwrap_or_else(|| format!("Knob {}", k + 1));
                            let (lo, hi) = knob_range(block, &label);
                            let default = model.map(|m| m.default_value(k) as i32).unwrap_or(50);
                            let mut value = self.current.knob(block, k) as i32;
                            if widgets::knob_widget(
                                ui,
                                &mut value,
                                lo,
                                hi,
                                default,
                                &label,
                                suffix(block, &label),
                                tone,
                            ) {
                                self.current.set_knob(block, k, value as i16);
                                self.send_knob(block, k, value as i16);
                            }
                            if (k + 1) % cols == 0 {
                                ui.end_row();
                            }
                        }
                    });

                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Arrastrá una perilla para ajustar · doble clic para volver al default",
                    )
                    .size(10.5)
                    .color(theme::MUTED),
                );
            });

        if self.show_about {
            self.about_window(ui);
        }
    }

    fn change_model(&mut self, block: usize, chosen: u8) {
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

    fn about_window(&mut self, ui: &mut egui::Ui) {
        let mut open = self.show_about;
        egui::Window::new("Acerca de L-EFCS")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                ui.label(RichText::new("L-EFCS").size(22.0).strong());
                ui.label("Editor nativo para Linux del M-VAVE MK-300.");
                ui.add_space(6.0);
                ui.label(RichText::new("Rust + egui").color(theme::MUTED));
                ui.label(RichText::new("Protocolo SysEx de M-EFCS").color(theme::MUTED));
                ui.label(
                    RichText::new("Catálogo y banco: jpfaria/mvave (MIT)").color(theme::MUTED),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("No afiliado a M-VAVE.")
                        .small()
                        .color(theme::MUTED),
                );
            });
        self.show_about = open;
    }
}

impl eframe::App for LefcsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Refresh the global status once per second while connected.
        if self.connected()
            && self
                .last_poll
                .map(|t| t.elapsed() > Duration::from_millis(900))
                .unwrap_or(true)
        {
            self.poll_status();
        }
        // Apply a pending inline rename once the user pauses typing, after the
        // status poll had a chance to detect a preset change.
        self.flush_pending_name(false);
        if self.connected() {
            // Keep polling while another window has focus too, so a footswitch
            // change is reflected within about a second.
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        } else {
            // Poll for the pedal appearing, like M-EFCS' "Scanning devices…".
            if self
                .last_scan
                .map(|t| t.elapsed() > Duration::from_millis(1500))
                .unwrap_or(true)
            {
                self.last_scan = Some(Instant::now());
                self.refresh_devices();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(600));
        }

        self.top_bar(ui);
        if self.connected() {
            self.side_panel(ui);
        }
        self.status_bar(ui);
        self.central(ui);
    }
}

/// A compact labelled slider for the global preset values.
fn knob_line(ui: &mut egui::Ui, label: &str, value: i16, color: Color32, mut set: impl FnMut(i16)) {
    ui.label(RichText::new(label).size(10.0).strong().color(color));
    let mut v = value as i32;
    let (lo, hi) = match label {
        "BPM" => (40, 240),
        "PAN" => (-50, 50),
        _ => (0, 100),
    };
    if ui
        .add(egui::Slider::new(&mut v, lo..=hi).show_value(true))
        .changed()
    {
        set(v as i16);
    }
}

fn device_is_mk300(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("mk300")
        || n.contains("mk-300")
        || n.contains("m-vave")
        || n.contains("usb composite")
}

/// "Midi Through:Midi Through Port-0 14:0" -> "Midi Through Port-0"
fn short_name(name: &str) -> String {
    let s = name.split_once(':').map(|(_, b)| b).unwrap_or(name).trim();
    let mut parts: Vec<&str> = s.split_whitespace().collect();
    let last_is_address = parts
        .last()
        .map(|t| t.contains(':') && t.chars().all(|c| c.is_ascii_digit() || c == ':'))
        .unwrap_or(false);
    if last_is_address {
        parts.pop();
    }
    parts.join(" ")
}

fn probe_version(dev: &DeviceInfo) -> Option<u8> {
    let mut link = MidiLink::open(dev).ok()?;
    let payload = link.status().ok()?;
    payload.last().copied()
}

/// Soft radial glow built from stacked translucent circles.
fn paint_glow(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    color: Color32,
    strength: u8,
) {
    for i in 0..46 {
        let t = i as f32 / 46.0;
        let r = radius * (1.0 - t * 0.72);
        let a = (strength as f32 * (1.0 - t).powi(3)) as u8;
        if a > 0 {
            painter.circle_filled(center, r, alpha(color, a));
        }
    }
}

fn draw_spinner(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
    let t = ui.input(|i| i.time) as f32;
    let start = t * 2.6;
    let center = rect.center();
    let pts: Vec<egui::Pos2> = (0..=26)
        .map(|i| {
            let a = start + (i as f32 / 26.0) * 2.3;
            center + egui::vec2(a.cos(), a.sin()) * 11.0
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(pts, Stroke::new(3.0, theme::ORANGE)));
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

fn draw_device_card(
    painter: &egui::Painter,
    rect: egui::Rect,
    name: &str,
    version: Option<u8>,
    compatible: bool,
    hovered: bool,
) {
    use egui::{Align2, StrokeKind};

    let active = compatible && hovered;
    let fill = if active { theme::CARD_HI } else { theme::CARD };
    let stroke = if active {
        Stroke::new(1.2, alpha(theme::ORANGE, 170))
    } else {
        Stroke::new(1.0, theme::BORDER)
    };
    painter.rect(rect, 12, fill, stroke, StrokeKind::Inside);

    // Device icon chip.
    let accent = if compatible {
        theme::GREEN
    } else {
        theme::MUTED
    };
    let chip = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 40.0, rect.center().y),
        egui::vec2(44.0, 44.0),
    );
    painter.rect_filled(chip, 10, alpha(accent, if compatible { 38 } else { 18 }));
    painter.rect_stroke(
        chip,
        10,
        Stroke::new(1.0, alpha(accent, if compatible { 120 } else { 40 })),
        StrokeKind::Inside,
    );
    // Little stompbox glyph.
    let body = egui::Rect::from_center_size(chip.center(), egui::vec2(18.0, 24.0));
    painter.rect_stroke(body, 3, Stroke::new(1.4, accent), StrokeKind::Inside);
    painter.circle_filled(
        egui::pos2(body.center().x - 4.0, body.top() + 8.0),
        2.2,
        accent,
    );
    painter.circle_filled(
        egui::pos2(body.center().x + 4.0, body.top() + 8.0),
        2.2,
        accent,
    );
    painter.line_segment(
        [
            egui::pos2(body.center().x - 4.0, body.bottom() - 4.0),
            egui::pos2(body.center().x + 4.0, body.bottom() - 4.0),
        ],
        Stroke::new(1.2, accent),
    );

    let title = if compatible {
        "MK-300".to_string()
    } else {
        short_name(name)
    };
    painter.text(
        egui::pos2(rect.left() + 76.0, rect.center().y - 10.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(15.5),
        if compatible {
            theme::TEXT
        } else {
            theme::MUTED
        },
    );
    let sub = if compatible {
        version
            .map(|v| format!("v{v}"))
            .unwrap_or_else(|| "Identificando…".into())
    } else {
        "No compatible".into()
    };
    painter.text(
        egui::pos2(rect.left() + 76.0, rect.center().y + 12.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(11.5),
        if compatible {
            theme::GREEN
        } else {
            theme::MUTED
        },
    );

    if compatible {
        painter.text(
            egui::pos2(rect.right() - 24.0, rect.center().y),
            Align2::CENTER_CENTER,
            "›",
            FontId::proportional(24.0),
            alpha(theme::ORANGE, 210),
        );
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
