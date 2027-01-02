use super::*;
use crate::catalog::PresetEdit;
use spotibee_core::{EQ_HZ, EqAction, EqCurve, GainMode, PresetKey};

#[derive(Default)]
pub(crate) struct Audio {
    open: bool,
    tab: usize,
    curve: EqCurve,
    preset: Option<PresetKey>,
    name: String,
    confirm: bool,
}

impl App {
    pub(super) fn open_audio(&mut self) {
        self.audio.open = true;
        self.audio.confirm = false;
        self.audio.curve = self.player.controller.equalizer().requested.curve;
        self.catalog.devices();
        self.catalog.equalizer(None, 0);
    }

    pub(super) fn audio_dialog(&mut self, ctx: &Context) {
        if !self.audio.open {
            return;
        }
        let response = Modal::new(Id::unique("audio")).show(ctx, |ui| {
            ui.set_width(410.);
            ui.heading("Áudio");
            ui.horizontal(|ui| {
                for (i, label) in ["Saída", "ReplayGain", "Equalizador", "Presets"]
                    .into_iter()
                    .enumerate()
                {
                    ui.selectable_value(&mut self.audio.tab, i, label);
                }
            });
            ui.separator();
            ScrollArea::vertical()
                .id_salt(self.audio.tab)
                .max_height((ctx.content_rect().height() - 165.).min(480.))
                .show(ui, |ui| {
                    match self.audio.tab {
                        0 => self.outputs(ui),
                        1 => {
                            let report = self.player.controller.replay_gain();
                            for mode in [GainMode::Off, GainMode::Track, GainMode::Album] {
                                if ui
                                    .selectable_label(mode == report.selected, mode.label())
                                    .clicked()
                                {
                                    self.catalog.save_gain(mode);
                                }
                            }
                            ui.label(report.to_string());
                        }
                        2 => self.curve_editor(ui),
                        _ => self.presets(ui),
                    }
                    if let Some(msg) = self.player.error.as_ref().or(self.catalog.warning.as_ref())
                    {
                        ui.colored_label(Color32::LIGHT_RED, msg);
                    }
                });
            if ui.button("Fechar").clicked() {
                ui.close();
            }
        });
        if response.should_close() {
            self.audio.open = false;
        }
    }

    fn outputs(&mut self, ui: &mut Ui) {
        let status = self.player.controller.output_status();
        if let Some(active) = &status.active {
            ui.label(format!(
                "Ativa · {} · {} Hz · {} canais · {}",
                active.name, status.rate, status.channels, status.sample_type
            ));
        } else {
            ui.label("Sem saída ativa");
        }
        ui.horizontal(|ui| {
            if ui.button("Tentar novamente").clicked() {
                self.player.command(self.player.controller.retry_output());
            }
            if ui.button("Atualizar saídas").clicked() {
                self.catalog.devices();
            }
        });
        ui.label("Escolher outra saída");
        if ui
            .selectable_label(status.selected.is_none(), "Padrão do sistema")
            .clicked()
        {
            self.player
                .command(self.player.controller.select_output(None));
        }
        let Some(devices) = &self.catalog.devices else {
            ui.label("Consultando saídas…");
            return;
        };
        if let Some(key) = &status.selected
            && !devices.iter().any(|d| &d.id == key)
        {
            ui.colored_label(GOLD, format!("Saída escolhida indisponível · {key}"));
        }
        for device in devices {
            let label = if device.system_default {
                format!("{} · padrão", device.name)
            } else {
                device.name.clone()
            };
            if ui
                .selectable_label(status.selected.as_ref() == Some(&device.id), label)
                .on_hover_text(&device.id)
                .clicked()
            {
                self.player
                    .command(self.player.controller.select_output(Some(&device.id)));
            }
        }
    }

    fn curve_editor(&mut self, ui: &mut Ui) {
        let state = self.player.controller.equalizer();
        let mut enabled = state.requested.enabled;
        if ui.checkbox(&mut enabled, "Equalizador ligado").changed() {
            self.catalog.equalizer(Some(EqAction::Enabled(enabled)), 0);
        }
        let mut pre = self.audio.curve.preamp();
        let mut bands = self.audio.curve.bands();
        ui.spacing_mut().slider_width = 195.;
        ui.add(
            Slider::new(&mut pre, -12.0..=12.0)
                .step_by(0.5)
                .suffix(" dB")
                .text("Pré-ganho"),
        );
        for (band, hz) in bands.iter_mut().zip(EQ_HZ) {
            ui.add(
                Slider::new(band, -12.0..=12.0)
                    .step_by(0.5)
                    .suffix(" dB")
                    .text(format!("{hz} Hz")),
            );
        }
        if let Ok(curve) = EqCurve::new(pre, bands) {
            self.audio.curve = curve;
        }
        ui.horizontal(|ui| {
            if ui.button("Aplicar e ligar").clicked() {
                self.catalog
                    .equalizer(Some(EqAction::Adjust(self.audio.curve)), 0);
            }
            if ui.button("Restaurar plano").clicked() {
                self.audio.curve = Default::default();
                self.catalog.equalizer(Some(EqAction::Flat), 0);
            }
        });
        ui.label(&self.catalog.eq_label);
        ui.label(state.describe(self.player.snapshot.volume));
        ui.label(format!(
            "{} amostras limitadas",
            self.player.controller.output_metrics().clipped_samples
        ));
    }

    fn presets(&mut self, ui: &mut Ui) {
        let mut edit = None;
        if let Some(saved) = self.catalog.saved_preset.take() {
            self.audio.preset = saved;
            self.audio.confirm = false;
        }
        ui.add_enabled_ui(!self.catalog.saving_preset, |ui| {
            let offset = self.catalog.preset_offset;
            ui.horizontal(|ui| {
                if offset > 0 && ui.button("Anterior").clicked() {
                    self.catalog.equalizer(None, offset.saturating_sub(100));
                }
                if ui.button("Atualizar").clicked() {
                    self.catalog.equalizer(None, offset);
                }
                if self.catalog.presets.more && ui.button("Próxima").clicked() {
                    self.catalog.equalizer(None, offset + 100);
                }
            });
            ScrollArea::vertical()
                .id_salt("presets")
                .max_height(122.)
                .show(ui, |ui| {
                    for p in &self.catalog.presets.items {
                        if ui
                            .selectable_label(self.audio.preset == Some(p.key), &p.name)
                            .clicked()
                        {
                            self.audio.preset = Some(p.key);
                            self.audio.name = p.name.clone();
                            self.audio.curve = p.curve;
                            self.audio.confirm = false;
                        }
                    }
                });
            ui.label("Nome do preset ou da cópia");
            ui.text_edit_singleline(&mut self.audio.name)
                .accessible_name("Nome do preset ou da cópia");
            if ui.button("Criar com a curva do editor").clicked() {
                edit = Some(PresetEdit::Create(
                    self.audio.name.clone(),
                    self.audio.curve,
                ));
            }
            if let Some(key) = self.audio.preset {
                ui.label(format!("Preset {} · revisão {}", key.id, key.revision));
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Ativar").clicked() {
                        self.catalog.equalizer(Some(EqAction::Select(key)), offset);
                    }
                    if ui.button("Duplicar").clicked() {
                        edit = Some(PresetEdit::Duplicate(key, self.audio.name.clone()));
                    }
                    if ui.button("Renomear").clicked() {
                        edit = Some(PresetEdit::Rename(key, self.audio.name.clone()));
                    }
                    if ui.button("Salvar curva ativa").clicked() {
                        edit = Some(PresetEdit::Save(key));
                    }
                    if ui.button("Excluir…").clicked() {
                        self.audio.confirm = true;
                    }
                });
                if self.audio.confirm {
                    ui.horizontal(|ui| {
                        if ui.button("Confirmar exclusão").clicked() {
                            edit = Some(PresetEdit::Delete(key));
                        }
                        if ui.button("Cancelar").clicked() {
                            self.audio.confirm = false;
                        }
                    });
                }
            }
        });
        if let Some(edit) = edit {
            self.catalog.edit_preset(edit);
        }
    }
}
