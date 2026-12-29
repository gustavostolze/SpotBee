use super::*;

fn slider(ui: &Ui, key: &str, area: Rect, value: f32, enabled: bool) -> (Response, Option<f32>) {
    let mut r = ui.interact(
        area,
        ui.make_persistent_id(key),
        if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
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
        ui.painter()
            .rect_filled(rect(area.left(), y - 2., width, 4.), 2., GOLD);
        ui.painter()
            .circle_filled(pos2(area.left() + width, y), 5., GOLD);
    }
    (r, input)
}

impl App {
    pub(super) fn controls(&mut self, ui: &Ui, w: f32, y: f32) {
        let cx = w / 2.;
        ui.painter()
            .rect_filled(rect(0., y, w, 96.), 0., Color32::from_rgb(30, 31, 37));
        ui.painter().rect_filled(rect(0., y, w, 1.), 0., LINE);
        let current = self.player.snapshot.current_track.as_ref();
        let status = self.player.snapshot.status;
        let playing = status == PlaybackStatus::Playing;
        let stopped = status == PlaybackStatus::Stopped;
        let span = w * 0.195;
        let path = self
            .catalog
            .detail
            .as_ref()
            .and_then(|d| d.artwork_cache_path.as_deref());
        cover(ui, &mut self.artwork, path, rect(24., y + 18., 60., 60.));
        if let Some(track) = current {
            cell(ui, 99., cx - span - 68., y + 37., &track.title, 16., WHITE);
            cell(
                ui,
                99.,
                cx - span - 68.,
                y + 59.,
                track.artist.as_deref().unwrap_or("Artista desconhecido"),
                14.,
                MUTED,
            );
        } else {
            label(ui, 99., y + 48., "Spotibee", 16., SUB);
        }

        let buttons = [
            (Icon::Previous, "Anterior"),
            if playing {
                (Icon::Pause, "Pausar")
            } else {
                (Icon::Play, "Reproduzir")
            },
            (Icon::Next, "Próxima"),
        ];
        for (i, (symbol, hint)) in buttons.into_iter().enumerate() {
            let center = pos2(cx + (i as f32 - 1.) * 62., y + 32.);
            let enabled = !stopped
                || (i == 1
                    && (self.player.snapshot.current_track.is_some()
                        || self.catalog.first().is_some()));
            let area = Rect::from_center_size(center, Vec2::splat(42.));
            let response = enabled.then(|| hit(ui, area, hint).on_hover_text(hint));
            if i == 1 || response.as_ref().is_some_and(Response::hovered) {
                ui.painter().circle_filled(
                    center,
                    21.,
                    if i == 1 && enabled { GOLD } else { LINE },
                );
            }
            icon(ui, symbol, Rect::from_center_size(center, Vec2::splat(24.)));
            if response.is_some_and(|r| r.clicked()) {
                if stopped && self.player.snapshot.current_track.is_none() {
                    if let Some(first) = self.catalog.first() {
                        self.player
                            .play(&self.config, &self.catalog, 0, first.clone());
                        ui.ctx().request_repaint();
                    }
                    continue;
                }
                let controller = &self.player.controller;
                let result = match symbol {
                    Icon::Previous => controller.previous(),
                    Icon::Next => controller.next(),
                    Icon::Play if stopped => controller.resume(),
                    _ => controller.toggle_pause(),
                };
                self.player.command(result);
            }
        }

        let duration = self.player.snapshot.duration_ms;
        let position = self.player.snapshot.position_ms;
        let value = self
            .player
            .seek_preview
            .unwrap_or(position as f32 / duration.max(1) as f32);
        let (r, seek) = slider(
            ui,
            "seek",
            rect(cx - span, y + 60., 2. * span, 24.),
            value,
            !stopped && duration > 0,
        );
        if let Some(v) = seek {
            self.player.seek_preview = Some(v);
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
            FontId::proportional(13.),
            SUB,
        );
        label(ui, cx + span + 16., y + 72., &clock(duration), 13., SUB);
        icon(ui, Icon::Volume, rect(w - 187., y + 36., 24., 24.));
        let volume = self.player.snapshot.volume;
        let (r, input) = slider(
            ui,
            "volume",
            rect(w - 150., y + 36., 120., 24.),
            volume,
            true,
        );
        if let Some(v) = input {
            self.player.command(self.player.controller.set_volume(v));
        }
        if r.hovered() {
            r.on_hover_text(format!("Volume {:.0}%", volume * 100.));
        }
    }
}
