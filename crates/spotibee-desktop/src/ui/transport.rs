use super::*;
use spotibee_core::RepeatMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Toggle,
    Previous,
    Next,
    Seek(i64),
    Volume(i32),
}

pub(super) fn slider(
    ui: &Ui,
    key: &str,
    area: Rect,
    value: f32,
    enabled: bool,
) -> (Response, Option<f32>) {
    let mut r = ui.interact(
        area,
        ui.make_persistent_id(key),
        if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    r.widget_info(|| {
        WidgetInfo::slider(
            enabled,
            (value * 100.).round() as f64,
            if key == "volume" {
                "Volume (%)"
            } else {
                "Progresso (%)"
            },
        )
    });
    if enabled && r.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    if enabled {
        r = r.on_hover_cursor(CursorIcon::PointingHand);
    }
    let input = r
        .interact_pointer_pos()
        .map(|p| ((p.x - area.left()) / area.width()).clamp(0., 1.));
    let y = area.center().y;
    let width = area.width() * input.unwrap_or(value).clamp(0., 1.);
    ui.painter()
        .rect_filled(rect(area.left(), y - 2., area.width(), 4.), 2., LINE);
    if enabled {
        focus_outline(ui, &r, area.expand2(vec2(9., 0.)));
        ui.painter()
            .rect_filled(rect(area.left(), y - 2., width, 4.), 2., PROGRESS);
        ui.painter()
            .circle_filled(pos2(area.left() + width, y), 5., PROGRESS);
    }
    (r, input)
}

pub(super) fn fullscreen_icon(ui: &Ui, full: Rect, active: bool) {
    for dx in [-1., 1.] {
        for dy in [-1., 1.] {
            let corner = full.center() + vec2(dx, dy) * if active { 4. } else { 9. };
            let length = if active { 5. } else { -5. };
            ui.painter().add(Shape::line(
                vec![
                    corner + vec2(dx * length, 0.),
                    corner,
                    corner + vec2(0., dy * length),
                ],
                Stroke::new(1.7, SUB),
            ));
        }
    }
}

fn adjusted_volume(volume: f32, steps: i32) -> f32 {
    (volume + steps as f32 * 0.05).clamp(0., 1.)
}

fn cycle(mode: RepeatMode) -> RepeatMode {
    match mode {
        RepeatMode::Off => RepeatMode::All,
        RepeatMode::All => RepeatMode::One,
        RepeatMode::One => RepeatMode::Off,
    }
}

pub(super) fn height(w: f32) -> f32 {
    if w < 900. { 156. } else { 96. }
}

fn add_center(w: f32, span: f32) -> f32 {
    if w < 900. {
        (w - 278.).min(305.)
    } else {
        (w / 2. - span - 71.).min(305.)
    }
}

impl App {
    pub(super) fn perform(&mut self, action: Action) {
        let snapshot = &self.player.snapshot;
        let controller = &self.player.controller;
        let stopped = snapshot.status == PlaybackStatus::Stopped;
        let result = match action {
            Action::Toggle if stopped && snapshot.current_track.is_none() => {
                if let Some(first) = self.catalog.first() {
                    self.player
                        .play(&self.config, &self.catalog, 0, first.clone());
                }
                return;
            }
            Action::Toggle if stopped => controller.resume(),
            Action::Toggle => controller.toggle_pause(),
            Action::Volume(steps) => {
                let volume = adjusted_volume(snapshot.volume, steps);
                if volume == snapshot.volume {
                    return;
                }
                self.player.snapshot.volume = volume;
                controller.set_volume(volume)
            }
            _ if stopped => return,
            Action::Previous => controller.previous(),
            Action::Next => controller.next(),
            Action::Seek(delta) if snapshot.duration_ms > 0 => controller.seek_relative_ms(delta),
            Action::Seek(_) => return,
        };
        self.player.command(result);
    }

    pub(super) fn controls(&mut self, ui: &Ui, w: f32, y: f32) {
        let cx = w / 2.;
        let compact = w < 900.;
        let top = y;
        ui.painter()
            .rect_filled(rect(0., y, w, height(w)), 0., PANEL);
        ui.painter().rect_filled(rect(0., y, w, 1.), 0., LINE);
        let current = self.player.snapshot.current_track.as_ref();
        let status = self.player.snapshot.status;
        let playing = status == PlaybackStatus::Playing;
        let stopped = status == PlaybackStatus::Stopped;
        let span = if compact {
            cx - if w < 600. { 64. } else { 80. }
        } else {
            (cx - 300.).min(w * 0.195)
        };
        let title_end = add_center(w, span) + 17.;
        let y = if compact { top - 9. } else { top };
        let path = self
            .catalog
            .detail
            .as_ref()
            .filter(|d| current.is_some_and(|track| track.id == d.id))
            .and_then(|d| d.artwork_cache_path.as_deref());
        let small = w < 600.;
        let cover_rect = if small {
            rect(14., top + 12., 54., 54.)
        } else {
            rect(24., y + 18., 60., 60.)
        };
        let text_x = if small { 80. } else { 99. };
        cover(ui, &mut self.artwork, path, cover_rect);
        let open =
            hit(ui, cover_rect, "Abrir reprodução na janela").on_hover_text(if current.is_some() {
                "Reprodução na janela"
            } else {
                "Nenhuma faixa"
            });
        focus_outline(ui, &open, cover_rect);
        if open.clicked() && current.is_some() {
            self.stage.enter(ui.ctx(), false);
        }
        if let Some(track) = current {
            let plus = rect(title_end - 32., y + 33., 30., 30.);
            let add =
                hit(ui, plus, "add_playlist").on_hover_text("Adicionar à playlist ou Favoritas");
            focus_outline(ui, &add, plus);
            ui.painter()
                .circle_stroke(plus.center(), 10., Stroke::new(1.5, SUB));
            for d in [vec2(5., 0.), vec2(0., 5.)] {
                ui.painter().line_segment(
                    [plus.center() - d, plus.center() + d],
                    Stroke::new(1.6, SUB),
                );
            }
            if add.clicked() {
                self.catalog.picker(true, Some(track.id));
            }
            let title_end = title_end - 35.;
            let title = ui.interact(
                rect(text_x, y + 24., title_end - text_x, 25.),
                ui.make_persistent_id("playing_title"),
                Sense::CLICK,
            );
            title.widget_info(|| WidgetInfo::labeled(Role::Button, true, &track.title));
            let title = title.on_hover_text(&track.title);
            let menu = rows::menu(&title, true, false);
            cell(ui, text_x, title_end, y + 38., &track.title, 16., WHITE);
            cell(
                ui,
                text_x,
                title_end,
                y + 59.,
                track.artist.as_deref().unwrap_or("Artista desconhecido"),
                13.,
                MUTED,
            );
            if let Some(choice) = menu {
                let controller = &self.player.controller;
                match choice {
                    rows::Action::Zoom => stage::zoom(
                        ui,
                        self.catalog
                            .detail
                            .as_ref()
                            .and_then(|d| d.artwork_cache_path.as_deref()),
                    ),
                    rows::Action::Inspect => {
                        self.catalog.inspect(track.id);
                        self.panels.inspect();
                    }
                    rows::Action::Rate(value) => self.catalog.rate(track.id, value),
                    rows::Action::Playlist => self.catalog.picker(true, Some(track.id)),
                    rows::Action::Play => {
                        if stopped {
                            self.player.command(controller.resume());
                        } else {
                            self.player
                                .command(controller.seek_ms(0).and_then(|_| controller.resume()));
                        }
                    }
                    rows::Action::Enqueue(next) => {
                        self.player.command(controller.enqueue(track.id, next))
                    }
                    _ => {}
                }
            }
        } else {
            label(ui, text_x, y + 48., "SpotBee", 16., SUB);
        }

        let y = top + height(w) - if compact { 94. } else { 96. };
        let buttons = [
            (Icon::Previous, "Anterior", Action::Previous),
            if playing {
                (Icon::Pause, "Pausar", Action::Toggle)
            } else {
                (Icon::Play, "Reproduzir", Action::Toggle)
            },
            (Icon::Next, "Próxima", Action::Next),
        ];
        for (i, (symbol, hint, action)) in buttons.into_iter().enumerate() {
            let center = pos2(cx + (i as f32 - 1.) * 62., y + 32.);
            let enabled = !stopped
                || (i == 1
                    && (self.player.snapshot.current_track.is_some()
                        || self.catalog.first().is_some()));
            let area = Rect::from_center_size(center, Vec2::splat(42.));
            let key = if i == 1 { "play_pause" } else { hint };
            let response = enabled.then(|| hit(ui, area, key).on_hover_text(hint));
            if i == 1
                && let Some(r) = &response
            {
                r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, hint));
            }
            if i == 1 || response.as_ref().is_some_and(Response::hovered) {
                ui.painter().circle_filled(
                    center,
                    21.,
                    if i == 1 && enabled { PROGRESS } else { LINE },
                );
            }
            icon(ui, symbol, Rect::from_center_size(center, Vec2::splat(24.)));
            if response.as_ref().is_some_and(Response::has_focus) {
                ui.painter()
                    .circle_stroke(center, 25., Stroke::new(2., GOLD));
            }
            if response.is_some_and(|r| r.clicked()) {
                self.perform(action);
            }
        }

        let shuffled = self.player.snapshot.shuffle;
        let shuffle = rect(cx - 132., y + 13., 38., 38.);
        let hint = if shuffled {
            "Desativar aleatório"
        } else {
            "Embaralhar pendentes"
        };
        let r = hit(ui, shuffle, "shuffle").on_hover_text(hint);
        let enabled = self.player.snapshot.queue_len > 0;
        r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, hint));
        focus_outline(ui, &r, shuffle);
        let color = if shuffled {
            GOLD
        } else if enabled {
            MUTED
        } else {
            LINE
        };
        let p = shuffle.center();
        for d in [-1., 1.] {
            let at = |x: f32, y: f32| p + vec2(x, y * d);
            ui.painter().add(Shape::line(
                vec![at(-10., -6.), at(-6., -6.), at(5., 6.), at(10., 6.)],
                Stroke::new(1.7, color),
            ));
            ui.painter().add(Shape::line(
                vec![at(7., 3.), at(10., 6.), at(7., 9.)],
                Stroke::new(1.7, color),
            ));
        }
        if shuffled {
            ui.painter().circle_filled(p + vec2(0., 14.), 2., GOLD);
        }
        if enabled && r.clicked() {
            self.player
                .command(self.player.controller.set_shuffle(!shuffled));
        }

        let mode = self.player.snapshot.repeat_mode;
        let repeat = rect(cx + 94., y + 13., 38., 38.);
        let description = match mode {
            RepeatMode::Off => "Repetição desligada",
            RepeatMode::All => "Repetir contexto",
            RepeatMode::One => "Repetir faixa",
        };
        let r = hit(ui, repeat, "repeat").on_hover_text(description);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, description));
        focus_outline(ui, &r, repeat);
        let color = if mode == RepeatMode::Off { MUTED } else { GOLD };
        let p = repeat.center();
        for d in [-1_f32, 1.] {
            let at = |x: f32, y: f32| p + vec2(x * d, y * d);
            ui.painter().add(Shape::line(
                vec![at(-10., 1.), at(-10., -5.), at(-8., -7.), at(8., -7.)],
                Stroke::new(1.6, color),
            ));
            ui.painter().add(Shape::line(
                vec![at(5., -10.), at(9., -7.), at(5., -4.)],
                Stroke::new(1.6, color),
            ));
        }
        if mode == RepeatMode::One {
            label(ui, p.x - 3., p.y, "1", 10., color);
        }
        if mode == RepeatMode::All {
            ui.painter().circle_filled(p + vec2(0., 14.), 2., color);
        }
        if r.clicked() {
            self.player
                .command(self.player.controller.set_repeat_mode(cycle(mode)));
        }
        let duration = self.player.snapshot.duration_ms;
        let position = self.player.snapshot.position_ms;
        let value = self
            .player
            .seek_preview
            .unwrap_or(position as f32 / duration.max(1) as f32);
        let progress = rect(cx - span, y + 60., 2. * span, 24.);
        let seekable = !stopped && duration > 0;
        self.wheel.progress = seekable.then(|| progress.expand2(vec2(64., 4.)));
        let (r, seek) = slider(ui, "seek", progress, value, seekable);
        if let Some(v) = seek {
            self.player.seek_preview = Some(v);
        } else if !r.is_pointer_button_down_on() && !r.drag_stopped() && !r.clicked() {
            // Um arraste cancelado não deve bloquear os próximos atalhos.
            self.player.seek_preview = None;
        }
        let shown = self
            .player
            .seek_preview
            .map_or(position, |v| (v as f64 * duration as f64) as u64);
        if (r.clicked() || r.drag_stopped()) && self.player.seek_preview.take().is_some() {
            self.player.command(
                self.player
                    .controller
                    .seek_ms(shown.min(duration.saturating_sub(1))),
            );
        }
        ui.painter().text(
            pos2(cx - span - 14., y + 72.),
            Align2::RIGHT_CENTER,
            clock(shown),
            FontId::proportional(12.),
            SUB,
        );
        label(ui, cx + span + 16., y + 72., &clock(duration), 12., SUB);
        let y = if compact { top - 9. } else { top - 1. };
        let queue = rect(w - if small { 256. } else { 268. }, y + 29., 36., 38.);
        let hint = if self.panels.queue {
            "Informações da faixa"
        } else {
            "Fila de reprodução"
        };
        let r = hit(ui, queue, "queue").on_hover_text(hint);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, hint));
        focus_outline(ui, &r, queue);
        for i in 0..3 {
            let pos = queue.min + vec2(8., 13. + i as f32 * 5.);
            ui.painter().line_segment(
                [pos, pos + vec2(20. - 5. * i as f32, 0.)],
                Stroke::new(2., if self.panels.queue { GOLD } else { SUB }),
            );
        }
        if r.clicked() {
            self.panels.toggle_queue();
        }
        let speaker = rect(w - if small { 215. } else { 223.5 }, y + 36., 24., 24.);
        let bar = rect(w - if small { 179. } else { 187.5 }, y + 36., 120., 24.);
        let full = rect(w - if small { 49. } else { 53. }, y + 30., 36., 36.);

        let toggle = hit(ui, full, "Reprodução em tela cheia").on_hover_text(
            if self.player.snapshot.current_track.is_some() {
                "Reprodução em tela cheia"
            } else {
                "Nenhuma faixa"
            },
        );
        focus_outline(ui, &toggle, full);
        fullscreen_icon(ui, full, false);
        if toggle.clicked() && self.player.snapshot.current_track.is_some() {
            self.stage.enter(ui.ctx(), true);
        }
        self.wheel.volume = Some(speaker.union(bar).expand(4.));
        let output = hit(ui, speaker, "Áudio").on_hover_text("Saída e ajustes de áudio");
        focus_outline(ui, &output, speaker);
        if output.clicked() {
            self.open_audio();
        }
        icon(ui, Icon::Volume, speaker);
        let volume = self.player.snapshot.volume;
        let (r, input) = slider(ui, "volume", bar, volume, true);
        if let Some(v) = input {
            self.player.command(self.player.controller.set_volume(v));
        }
        if r.hovered() {
            r.on_hover_text(format!("Volume {:.0}%", volume * 100.));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adicionar_fica_junto_dos_metadados() {
        for (w, span, x) in [
            (480., 176., 202.),
            (768., 304., 305.),
            (900., 150., 229.),
            (1280., 250., 305.),
        ] {
            assert_eq!(add_center(w, span), x);
        }
    }

    #[test]
    fn ciclo_de_repeticao() {
        use RepeatMode::*;
        assert_eq!([cycle(Off), cycle(All), cycle(One)], [All, One, Off]);
    }

    #[test]
    fn transporte_separa_volume_e_progresso_em_janelas_estreitas() {
        for w in [480., 512., 768., 899.] {
            assert_eq!(height(w), 156.);
        }
        assert_eq!(height(900.), 96.);
    }

    #[test]
    fn volume_usa_passos_de_cinco_por_cento_sem_extrapolar_o_slider() {
        assert_eq!(adjusted_volume(0.99, 1), 1.);
        assert_eq!(adjusted_volume(0.01, -1), 0.);
        assert_eq!(adjusted_volume(0.7, 1), 0.75);
        assert_eq!(adjusted_volume(0.5, -5), 0.25);
    }
}
