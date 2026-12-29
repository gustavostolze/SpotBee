use super::*;
use spotibee_core::{Collection, SortKey, TrackOrder};

fn name(key: SortKey, dated: bool) -> &'static str {
    match key {
        SortKey::Title => "Título",
        SortKey::Artist => "Artista",
        SortKey::Album => "Álbum",
        SortKey::Duration => "Duração",
        SortKey::Rating => "Avaliação",
        SortKey::Year => "Ano",
        SortKey::Plays => "Reproduções",
        SortKey::LastPlayed => "Última reprodução",
        SortKey::Disc => "Disco e faixa",
        SortKey::Added if dated => "Inclusão na playlist",
        SortKey::Added => "Inclusão na biblioteca",
        SortKey::Relevance => "Relevância",
    }
}

fn change(current: Option<TrackOrder>, key: SortKey) -> TrackOrder {
    let descending = match current {
        Some(order) if order.key == key => !order.descending,
        _ => matches!(
            key,
            SortKey::Added | SortKey::LastPlayed | SortKey::Plays | SortKey::Rating
        ),
    };
    TrackOrder { key, descending }
}

fn column(ui: &Ui, x: f32, title: &str, key: SortKey, current: Option<TrackOrder>) -> bool {
    let width = if title.is_empty() {
        20.
    } else {
        title.chars().count() as f32 * 7.5
    };
    let area = rect(x - 3., 135., width + 15., 28.);
    let response = hit(ui, area, if title.is_empty() { "duration" } else { title })
        .on_hover_text(format!("Ordenar por {}", name(key, true)));
    focus_outline(ui, &response, area);
    let active = current.filter(|o| o.key == key);
    let color = if active.is_some() || response.hovered() {
        GOLD
    } else {
        MUTED
    };
    if key == SortKey::Duration {
        icon(ui, Icon::Time, rect(x, 140., 18., 18.));
    } else {
        label(ui, x, 149., title, 11., color);
    }
    if let Some(order) = active {
        let y = if order.descending { 3. } else { -3. };
        let p = pos2(x + width + 5., 149.);
        ui.painter().add(Shape::convex_polygon(
            vec![p + vec2(-4., -y), p + vec2(4., -y), p + vec2(0., y)],
            GOLD,
            Stroke::NONE,
        ));
    }
    response.clicked()
}

impl App {
    pub(super) fn sort_header(
        &mut self,
        ui: &mut Ui,
        x: f32,
        screen: &str,
        layout: &columns::Layout,
    ) -> bool {
        let view = &self.catalog.view;
        let current = view.effective_order();
        let playlist = matches!(view.source, Collection::Playlist(_));
        let dated = playlist || matches!(view.source, Collection::Favorites);
        let search =
            view.source == Collection::Tracks && view.query.chars().any(char::is_alphanumeric);
        let mut selected = None;
        let area = rect(x, 135., 33., 28.);
        let button = hit(ui, area, "sort_selector").on_hover_text("Ordenação, colunas e densidade");
        focus_outline(ui, &button, area);
        let p = area.center();
        for i in 0..3 {
            let start = p + vec2(-10., (i - 1) as f32 * 5.);
            ui.painter().line_segment(
                [start, start + vec2(19. - i as f32 * 5., 0.)],
                Stroke::new(
                    1.7,
                    if button.hovered() || view.order.is_some() {
                        GOLD
                    } else {
                        SUB
                    },
                ),
            );
        }
        let editor = ui.make_persistent_id(("columns", screen));
        if ui.data(|d| d.get_temp::<bool>(editor).unwrap_or_default()) {
            let response = Modal::new(editor).show(ui.ctx(), |ui| {
                ui.heading("Colunas e densidade");
                self.panels.table(screen).edit(ui, dated);
                if ui.button("Concluir").clicked() {
                    ui.close();
                }
            });
            if response.should_close() {
                ui.data_mut(|d| d.remove::<bool>(editor));
            }
        }
        Popup::menu(&button).show(|ui| {
            ui.set_min_width(188.);
            if ui.button("Colunas e densidade…").clicked() {
                ui.data_mut(|d| d.insert_temp(editor, true));
                ui.close();
            }
            ui.separator();
            ui.strong("Ordenar por");
            if playlist
                && ui
                    .selectable_label(current.is_none(), "Ordem personalizada")
                    .clicked()
            {
                selected = Some(None);
            }
            for key in SortKey::PLAYLIST
                .into_iter()
                .chain(search.then_some(SortKey::Relevance))
            {
                let active = current.is_some_and(|o| o.key == key);
                if ui.selectable_label(active, name(key, dated)).clicked() {
                    selected = Some(Some(change(current, key)));
                }
            }
            if let Some(order) = current {
                ui.separator();
                for descending in [false, true] {
                    let label = match (order.key, descending) {
                        (SortKey::Added | SortKey::LastPlayed, true) => "Mais recentes primeiro",
                        (SortKey::Added | SortKey::LastPlayed, false) => "Mais antigas primeiro",
                        (SortKey::Relevance, false) => "Mais relevantes primeiro",
                        (SortKey::Relevance, true) => "Menos relevantes primeiro",
                        (_, true) => "Decrescente",
                        (_, false) => "Crescente",
                    };
                    if ui
                        .selectable_label(order.descending == descending, label)
                        .clicked()
                    {
                        selected = Some(Some(TrackOrder {
                            descending,
                            ..order
                        }));
                    }
                }
            }
            if selected.is_some() {
                ui.close();
            }
        });

        if let Some(order) = current
            && order.key != SortKey::Title
            && !layout
                .cells
                .iter()
                .any(|(f, ..)| f.sort() == Some(order.key))
        {
            let dy = if order.descending { 3. } else { -3. };
            let center = pos2(x + 115., 149.);
            ui.painter().add(Shape::convex_polygon(
                vec![
                    center + vec2(-4., -dy),
                    center + vec2(4., -dy),
                    center + vec2(0., dy),
                ],
                GOLD,
                Stroke::NONE,
            ));
            cell(
                ui,
                x + 125.,
                layout.title_end - 4.,
                149.,
                name(order.key, dated),
                11.,
                GOLD,
            );
        }
        let mut header = |start, title, key| {
            if column(ui, start, title, key, current) {
                selected = Some(Some(change(current, key)));
            }
        };
        header(x + 44., "TÍTULO", SortKey::Title);
        for &(field, start, width) in &layout.cells {
            let mut clip = ui.new_child(UiBuilder::new().max_rect(rect(start, 135., width, 28.)));
            clip.set_clip_rect(clip.max_rect().intersect(ui.clip_rect()));
            if let Some(key) = field.sort() {
                let title = if key == SortKey::Duration {
                    String::new()
                } else {
                    field.label().to_uppercase()
                };
                if column(&clip, start + 3., &title, key, current) {
                    selected = Some(Some(change(current, key)));
                }
            } else {
                label(
                    &clip,
                    start + 3.,
                    149.,
                    &field.label().to_uppercase(),
                    11.,
                    MUTED,
                );
            }
        }
        if let Some(order) = selected {
            self.catalog.sort(order);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cabecalho_inverte_o_criterio_ativo_sem_trocar_a_coluna() {
        let ctx = Context::default();
        let mut current = None;
        let mut frame = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    if column(ui, 44., "TÍTULO", SortKey::Title, current) {
                        current = Some(change(current, SortKey::Title));
                    }
                },
            )
            .drop_without_applying_deltas();
            current
        };
        frame(vec![]);
        for descending in [false, true, false] {
            let pos = pos2(60., 149.);
            let event = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), event(true)]);
            assert_eq!(
                frame(vec![event(false)]),
                Some(TrackOrder {
                    key: SortKey::Title,
                    descending
                })
            );
        }
    }
}
