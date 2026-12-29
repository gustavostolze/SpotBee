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
        label(ui, x + 18., 40., "Fila", 18., WHITE);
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
                    ui.painter()
                        .rect_filled(area, 6., Color32::from_rgb(57, 47, 32));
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
                let r = ui
                    .interact(
                        remove,
                        ui.make_persistent_id(("remove", item.id)),
                        Sense::click(),
                    )
                    .on_hover_text("Remover da fila");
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
                    if active {
                        "Atual"
                    } else if item.manual {
                        "Inserção manual"
                    } else {
                        item.track.artist.as_deref().unwrap_or("Contexto")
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
