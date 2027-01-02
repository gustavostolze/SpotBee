use super::*;

fn page_offset(range: std::ops::Range<usize>, count: usize) -> usize {
    range
        .start
        .saturating_sub(32)
        .min(count.saturating_sub(128))
}

impl App {
    pub(super) fn queue_panel(&mut self, ui: &mut Ui, w: f32, h: f32, width: f32) {
        let x = w - width;
        ui.painter().rect_filled(rect(x, 0., width, h), 0., PANEL);
        label(ui, x + 18., 40., "Fila", 17., WHITE);
        let snapshot = &self.player.snapshot;
        let total = snapshot.queue_len;
        if total == 0 {
            label(ui, x + 18., 88., "Fila vazia", 14., MUTED);
            return;
        }
        let current = snapshot.queue_index;
        let page = &mut self.player.queue;
        let body = rect(x + 10., 75., width - 20., h - 80.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.shrink_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("active_queue")
            .auto_shrink([false, false]);
        if std::mem::take(&mut page.reveal) {
            scroll =
                scroll.vertical_scroll_offset(current.unwrap_or(0).saturating_sub(1) as f32 * 48.);
        }
        scroll.show_rows(&mut list, 48., total, |ui, range| {
            if !page.pending
                && (range.start < page.offset || range.end > page.offset + page.items.len())
            {
                let offset = page_offset(range.clone(), total);
                if let Err(e) = self.player.controller.request_queue_page(offset) {
                    self.player.error = Some(e.to_string());
                } else {
                    page.pending = true;
                }
            }
            for index in range {
                let (_, area) = ui.allocate_space(vec2(width - 28., 48.));
                let Some(item) = index
                    .checked_sub(page.offset)
                    .and_then(|i| page.items.get(i))
                else {
                    continue;
                };
                let active = current == Some(index);
                if active {
                    ui.painter().rect_filled(area, 6., CURRENT);
                }
                let y = area.center().y;
                let remove = rect(w - 47., y - 15., 30., 30.);
                let handle = Rect::from_min_max(area.min, pos2(remove.left(), area.bottom()));
                if let Some((id, after)) =
                    drag::row(ui, Id::unique("queue_drag"), item.id, area, handle)
                    && let Err(err) = self.player.controller.move_occurrence(id, item.id, after)
                {
                    self.player.error = Some(err.to_string());
                }
                let actions = ui.interact(
                    handle,
                    ui.make_persistent_id(("queue_actions", item.id)),
                    Sense::click(),
                );
                let origin = if active {
                    "Atual"
                } else if item.manual {
                    "Inserção manual"
                } else {
                    "Contexto"
                };
                actions.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Button,
                        true,
                        format!(
                            "{} · {} · {} · {}",
                            index + 1,
                            item.track.title,
                            origin,
                            item.track.artist.as_deref().unwrap_or("Sem artista")
                        ),
                    )
                });
                let artist = item.track.artist.as_deref().unwrap_or("Sem artista");
                let actions = actions.on_hover_text(format!("{origin} · {artist}"));
                focus_outline(ui, &actions, handle);
                let mut options = |ui: &mut Ui| {
                    let local = index - page.offset;
                    for (name, neighbor, after) in [
                        ("Mover para cima", local.checked_sub(1), false),
                        ("Mover para baixo", Some(local + 1), true),
                    ] {
                        if let Some(anchor) = neighbor.and_then(|n| page.items.get(n))
                            && ui.button(name).clicked()
                        {
                            if let Err(err) = self
                                .player
                                .controller
                                .move_occurrence(item.id, anchor.id, after)
                            {
                                self.player.error = Some(err.to_string());
                            }
                            ui.close();
                        }
                    }
                    if ui.button("Remover da fila").clicked() {
                        if let Err(err) = self.player.controller.remove_occurrence(item.id) {
                            self.player.error = Some(err.to_string());
                        }
                        ui.close();
                    }
                };
                actions.context_menu(&mut options);
                Popup::menu(&actions).show(options);
                let r = ui
                    .interact(
                        remove,
                        ui.make_persistent_id(("remove", item.id)),
                        Sense::click(),
                    )
                    .on_hover_text("Remover da fila");
                r.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Button,
                        true,
                        format!("Remover da fila · {} · {}", index + 1, item.track.title),
                    )
                });
                label(
                    ui,
                    w - 37.,
                    y,
                    "×",
                    18.,
                    if r.hovered() { GOLD } else { MUTED },
                );
                focus_outline(ui, &r, remove);
                if r.clicked()
                    && let Err(err) = self.player.controller.remove_occurrence(item.id)
                {
                    self.player.error = Some(err.to_string());
                }
                cell(
                    ui,
                    x + 18.,
                    w - 49.,
                    y - 9.,
                    &item.track.title,
                    14.,
                    if active { GOLD } else { WHITE },
                );
                cell(
                    ui,
                    x + 18.,
                    w - 49.,
                    y + 10.,
                    if active || item.manual {
                        origin
                    } else {
                        artist
                    },
                    12.,
                    MUTED,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn janela_cobre_extremos_e_fronteiras() {
        for i in [0, 127, 128, 55_000, 99_980] {
            let offset = page_offset(i..i + 20, 100_000);
            assert!(offset <= i && offset + 128 >= i + 20);
        }
    }
}
