//! The L-EFCS egui application.

use eframe::egui::{self, Color32, FontId, Frame, Margin, RichText, Stroke};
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
    device_preset: Option<u8>,
    save_slot: usize,
    show_about: bool,

    /// Index in the chain that is being dragged, and the insertion slot.
    drag_from: Option<usize>,
    drag_to: Option<usize>,
}

impl LefcsApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);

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
            drag_from: None,
            drag_to: None,
        };
        app.refresh_devices();
        app
    }

    fn refresh_devices(&mut self) {
        match midi::list_devices() {
            Ok(list) => {
                if let Some(best) = list.iter().position(|d| {
                    let n = d.name.to_ascii_lowercase();
                    n.contains("mk300")
                        || n.contains("mk-300")
                        || n.contains("usb composite")
                        || n.contains("m-vave")
                }) {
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
                    Err(e) => {
                        self.error = Some(format!("Conectado, pero no pude leer el preset: {e}"))
                    }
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

    fn poll_status(&mut self) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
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
                    let selected_name = self
                        .devices
                        .get(self.selected_device)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| "<ningún puerto>".into());
                    egui::ComboBox::from_id_salt("device")
                        .selected_text(RichText::new(selected_name).size(12.5))
                        .width(300.0)
                        .show_ui(ui, |ui| {
                            for (i, d) in self.devices.iter().enumerate() {
                                ui.selectable_value(&mut self.selected_device, i, &d.name);
                            }
                        });

                    if ui
                        .add(egui::Button::new("↻").frame(false))
                        .on_hover_text("Buscar puertos MIDI")
                        .clicked()
                    {
                        self.refresh_devices();
                    }

                    if self.connected() {
                        if ui.button("Desconectar").clicked() {
                            self.disconnect();
                        }
                    } else if ui.button("Conectar").clicked() {
                        self.connect();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Acerca de").clicked() {
                            self.show_about = true;
                        }
                        ui.label(RichText::new(&self.status).size(11.5).color(theme::MUTED));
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
                    ui.label(
                        RichText::new(if self.connected() {
                            "MIDI conectado"
                        } else {
                            "Sin conexión · modo edición offline"
                        })
                        .size(11.5)
                        .color(theme::MUTED),
                    );
                    if let Some(idx) = self.device_preset {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("Pedal en slot {:03}", idx as usize + 1))
                                .size(11.5)
                                .color(theme::MUTED),
                        );
                    }
                    if let Some(err) = &self.error {
                        ui.separator();
                        ui.label(RichText::new(err).size(11.5).color(theme::RED));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(t) = self.last_poll {
                            ui.label(
                                RichText::new(format!("poll {:.1}s", t.elapsed().as_secs_f32()))
                                    .size(11.0)
                                    .color(theme::MUTED),
                            );
                        }
                        ui.label(
                            RichText::new("protocolo SysEx M-EFCS")
                                .size(11.0)
                                .color(theme::MUTED),
                        );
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

    fn preset_header(&mut self, ui: &mut egui::Ui) {
        let slot_color = theme::block_color(self.active_block);
        Frame::new()
            .fill(theme::CARD)
            .corner_radius(16)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                let name_w = (ui.available_width() - 400.0).clamp(130.0, 380.0);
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
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Guardar").clicked() {
                            self.save_to_slot();
                        }
                        ui.add(
                            egui::DragValue::new(&mut self.save_slot)
                                .range(1..=160)
                                .prefix("slot "),
                        );
                        if ui.button("Leer pedal").clicked() {
                            self.reread_edit_buffer();
                        }
                    });
                });

                ui.add_space(10.0);

                Frame::new()
                    .fill(theme::BG)
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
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
                        let model = catalog.model_name(block, self.current.model(block));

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
        let model_name = catalog.model_name(block, model_index);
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
                            .map(|b| b.models.iter().map(|m| (m.index, m.name.clone())).collect())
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
                .map(|t| t.elapsed() > Duration::from_secs(1))
                .unwrap_or(true)
        {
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
