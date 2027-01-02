use super::*;
use crate::playlists::{Lists, Task};

use spotibee_core::{BatchAction, Destination, Duplicates};

#[derive(Clone, Copy)]
struct EditorLayout {
    size: Vec2,
    cover: Rect,
    name: Rect,
    description: Rect,
    button: Rect,
}

impl EditorLayout {
    fn new(view: Vec2) -> Self {
        let (size, cover, name, description, button) = if view.x < 900. && view.y >= 670. {
            (
                vec2(456., 594.),
                rect(116., 76., 224., 224.),
                rect(26., 324., 404., 48.),
                rect(26., 386., 404., 114.),
                rect(316., 522., 114., 44.),
            )
        } else if view.x < 680. {
            (
                vec2(432., 276.),
                rect(20., 64., 136., 136.),
                rect(172., 64., 240., 40.),
                rect(172., 114., 240., 86.),
                rect(312., 218., 100., 40.),
            )
        } else if view.x < 1280. {
            (
                vec2(528., 324.),
                rect(24., 70., 168., 168.),
                rect(210., 70., 294., 44.),
                rect(210., 126., 294., 112.),
                rect(390., 258., 114., 44.),
            )
        } else {
            (
                vec2(560., 348.),
                rect(26., 76., 184., 184.),
                rect(228., 76., 306., 46.),
                rect(228., 136., 306., 124.),
                rect(420., 280., 114., 44.),
            )
        };
        Self {
            size,
            cover,
            name,
            description,
            button,
        }
    }
}

fn editor_field(ui: &mut Ui, area: Rect, text: &mut String, multiline: bool, small: bool) {
    let label = if multiline {
        "Descrição"
    } else {
        "Nome da playlist"
    };
    let hint = if !multiline {
        label
    } else if small {
        "Descrição (opcional)"
    } else {
        "Adicione uma descrição (opcional)"
    };
    ui.painter().rect_filled(area, 6., TILE);
    let inner = area.shrink2(vec2(
        if small { 12. } else { 14. },
        if multiline { 12. } else { 0. },
    ));
    let edit = if multiline {
        TextEdit::multiline(text).desired_rows(1)
    } else {
        TextEdit::singleline(text).align(Align2::LEFT_CENTER)
    };
    let edit = edit
        .font(if multiline {
            FontId::proportional(14.)
        } else {
            semibold(14.)
        })
        .hint_text(
            RichText::new(hint)
                .font(FontId::proportional(14.))
                .color(HINT),
        )
        .text_color(WHITE)
        .frame(Frame::NONE)
        .margin(0.)
        .desired_width(inner.width());
    let mut field = ui.new_child(UiBuilder::new().max_rect(inner).id_salt(label));
    field.shrink_clip_rect(inner);
    let response = if multiline {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut field, |ui| ui.add_sized(inner.size(), edit))
            .inner
    } else {
        field.add_sized(inner.size(), edit)
    }
    .accessible_name(label);
    if response.has_focus() {
        ui.painter()
            .rect_stroke(area, 6., Stroke::new(1.5, GOLD), StrokeKind::Inside);
    }
}

fn restore_button(ui: &Ui, area: Rect) -> Response {
    let name = "Restaurar mosaico";
    let r = hit(ui, area, name).on_hover_cursor(CursorIcon::PointingHand);
    let color = if r.hovered() { WHITE } else { SUB };
    let center = area.left_center() + vec2(if area.width() < 170. { 9. } else { 16. }, 0.);
    let stroke = Stroke::new(1.5, color);
    let arc = (0..=24)
        .map(|i| {
            let a = -2.9 + 5.25 * i as f32 / 24.;
            center + vec2(a.cos(), a.sin()) * 8.
        })
        .collect();
    ui.painter().add(Shape::line(arc, stroke));
    ui.painter().add(Shape::line(
        vec![
            center + vec2(-8., -8.),
            center + vec2(-8., -2.),
            center + vec2(-2., -2.),
        ],
        stroke,
    ));
    ui.painter().text(
        center + vec2(15., 0.),
        Align2::LEFT_CENTER,
        name,
        semibold(13.),
        color,
    );
    focus_outline(ui, &r, area);
    r
}

fn mosaic(ui: &Ui, artwork: &mut Artwork, paths: &[std::path::PathBuf], area: Rect) {
    if paths.len() == 4 {
        let half = area.width() / 2.;
        for (i, path) in paths.iter().enumerate() {
            let origin = area.min + vec2((i % 2) as f32, (i / 2) as f32) * half;
            cover(
                ui,
                artwork,
                Some(path),
                Rect::from_min_size(origin, Vec2::splat(half - 1.)),
            );
        }
    } else {
        cover(ui, artwork, paths.first().map(|p| p.as_path()), area);
    }
}

fn pagination(ui: &mut Ui, lists: &Lists) -> Option<usize> {
    let mut offset = None;
    if lists.total > 32 {
        ui.horizontal(|ui| {
            if ui.add_enabled(lists.offset > 0, Button::new("‹")).clicked() {
                offset = Some(lists.offset.saturating_sub(32));
            }
            ui.label(format!(
                "{} / {}",
                lists.offset / 32 + 1,
                lists.total.div_ceil(32)
            ));
            if ui
                .add_enabled(lists.offset + 32 < lists.total, Button::new("›"))
                .clicked()
            {
                offset = Some(lists.offset + 32);
            }
        });
    }
    offset
}

impl App {
    pub(super) fn playlist_side(&mut self, ui: &mut Ui, left: f32, nav: &panels::Navigation) {
        let Some(add) = nav.add else { return };
        if nav.large {
            label(ui, 23., 384., "PLAYLISTS", 11., MUTED);
        }
        let r = hit(ui, add, "Criar playlist pelo painel").on_hover_text("Nova playlist");
        for d in [vec2(6., 0.), vec2(0., 6.)] {
            ui.painter()
                .line_segment([add.center() - d, add.center() + d], Stroke::new(1.6, GOLD));
        }
        focus_outline(ui, &r, add);
        if r.clicked() {
            self.catalog.picker(true, None);
        }
        if !nav.large
            || nav.folders.top() < 424.
            || matches!(
                self.catalog.view.source,
                spotibee_core::Collection::Folder(..)
            )
        {
            return;
        }
        let body = rect(16., 400., left - 27., nav.folders.top() - 402.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.shrink_clip_rect(body);
        let toggle = rect(left - 92., 368., 32., 32.);
        let r = hit(ui, toggle, "Alternar capas das playlists");
        focus_outline(ui, &r, toggle);
        let covers = self.panels.covers();
        if r.clicked() {
            *covers = !*covers;
        }
        label(
            ui,
            toggle.left() + 7.,
            384.,
            if *covers { "⌃" } else { "⌄" },
            18.,
            GOLD,
        );
        self.side_list(&mut list, body.height());
    }

    pub(super) fn cover_toggle(&mut self, ui: &mut Ui) {
        ui.toggle_value(self.panels.covers(), "Capas");
    }

    pub(super) fn side_list(&mut self, ui: &mut Ui, height: f32) {
        let with_art = *self.panels.covers();
        let mut offset = None;
        let mut target = None;
        ScrollArea::vertical()
            .max_height(height)
            .id_salt(("side", self.catalog.sidebar.offset))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for i in 0..self.catalog.sidebar.entries.len() {
                    let e = &self.catalog.sidebar.entries[i];
                    let id = e.id;
                    let name = if e.description == "Playlist inteligente" {
                        format!("Inteligente · {}", e.name)
                    } else {
                        e.name.clone()
                    };
                    let desc = e.description.clone();
                    let (area, r) = ui.allocate_exact_size(
                        vec2(ui.available_width(), if with_art { 48. } else { 21. }),
                        Sense::click(),
                    );
                    if !ui.is_rect_visible(area) {
                        continue;
                    }
                    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                    if r.hovered() {
                        ui.painter().rect_filled(area, 5., LINE);
                    }
                    focus_outline(ui, &r, area);
                    let x = area.left() + 5.;
                    let y = area.center().y;
                    if with_art {
                        mosaic(
                            ui,
                            &mut self.artwork,
                            self.catalog.side_art(id),
                            rect(x, y - 20., 40., 40.),
                        );
                        cell(ui, x + 49., area.right(), y + 10., &desc, 11., MUTED);
                    }
                    cell(
                        ui,
                        x + if with_art { 49. } else { 0. },
                        area.right(),
                        y - if with_art { 9. } else { 0. },
                        &name,
                        13.,
                        SUB,
                    );
                    if r.on_hover_text(name).clicked() {
                        target = Some((self.catalog.sidebar.entries[i].name.clone(), id));
                    }
                }
                offset = pagination(ui, &self.catalog.sidebar);
            });
        if let Some((title, id)) = target {
            if ui.ctx().any_popup_open() {
                ui.close();
            }
            self.catalog.visit(crate::catalog::View {
                title,
                source: spotibee_core::Collection::Playlist(id),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        if let Some(offset) = offset {
            self.catalog.sidebar_page(offset);
        }
    }

    pub(super) fn playlist_header(&mut self, ui: &Ui, x: f32, width: f32) {
        let Some((info, paths)) = self.catalog.header() else {
            return;
        };
        let area = rect(x, 71., 58., 58.);
        mosaic(ui, &mut self.artwork, paths, area);
        cell(ui, x + 69., x + width - 115., 90., &info.name, 19., WHITE);
        cell(
            ui,
            x + 69.,
            x + width - 115.,
            115.,
            if info.is_smart {
                "Playlist inteligente"
            } else {
                info.description.as_deref().unwrap_or("Playlist")
            },
            12.,
            MUTED,
        );
        let edit = rect(x + width - 105., 67., 105., 24.);
        if info.is_smart {
            label(ui, edit.left(), 79., "Editar regra", 13., GOLD);
            let r = hit(ui, edit, "Editar regra");
            focus_outline(ui, &r, edit);
            if r.clicked() {
                self.catalog.smart_task(crate::smart::Task::Open(info.id));
            }
            return;
        }
        label(ui, edit.left(), 79., "Editar playlist", 12., GOLD);
        let r = hit(ui, edit, "edit_playlist");
        focus_outline(ui, &r, edit);
        if r.clicked() {
            let (id, name, description, current) = (
                info.id,
                info.name.clone(),
                info.description.clone().unwrap_or_default(),
                paths.clone(),
            );
            let lists = &mut self.catalog.lists;
            lists.draft = lists.draft.wrapping_add(1);
            lists.dialog = true;
            lists.editing = Some(id);
            lists.paths = current;
            lists.name = name;
            lists.description = description;
            lists.error = None;
        }
    }

    pub(super) fn playlist_dialog(&mut self, ctx: &Context) {
        if !self.catalog.lists.dialog {
            return;
        }
        let lists = &mut self.catalog.lists;
        let mut task = None;
        let mut page = None;
        let editing = lists.editing.is_some();
        let editor = editing
            || lists.creating
            || (lists.track.is_none() && lists.batch.is_none() && !lists.folder);
        let view = ctx.content_rect().size();
        let layout = EditorLayout::new(view);
        let small = layout.size.x == 432.;
        let id = Id::unique("playlist_dialog");
        let mut modal = Modal::new(id);
        if editor {
            let offset = if small {
                -transport::height(view.x) / 2.
            } else {
                0.
            };
            modal = modal
                .area(Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(0., offset)))
                .backdrop_color(Color32::from_rgba_unmultiplied(10, 8, 13, 153))
                .frame(Frame::new().fill(PANEL).corner_radius(12.));
        }
        let response = modal.show(ctx, |ui| {
            if editor {
                ui.set_width(layout.size.x);
                ui.spacing_mut().item_spacing.y = 0.;
                let (_, bounds) = ui.allocate_space(layout.size);
                let origin = bounds.min.to_vec2();
                let pad = layout.name.right();
                let action = layout.button.translate(origin);
                let title_y = layout.cover.top() / 2. - 1.;
                let title = if editing {
                    "Editar Playlist"
                } else {
                    "Criar Playlist"
                };
                let title_rect = rect(
                    bounds.left() + layout.size.x - pad,
                    bounds.top() + title_y - 16.,
                    layout.size.x - 110.,
                    32.,
                );
                let mut heading = ui.new_child(
                    UiBuilder::new()
                        .max_rect(title_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                heading.heading(
                    RichText::new(title)
                        .font(title_font(if small { 21. } else { 24. }))
                        .color(WHITE),
                );
                let close = Rect::from_center_size(
                    bounds.min + vec2(pad - if small { 10. } else { 14. }, title_y),
                    Vec2::splat(34.),
                );
                if close_button(ui, close, "Cancelar").clicked() {
                    ui.close();
                }
                if let Some(image) = lists.preview.take() {
                    lists.texture =
                        Some(ctx.load_texture("capa_rascunho", image, TextureOptions::LINEAR));
                }
                ui.add_enabled_ui(!lists.busy, |ui| {
                    let area = layout.cover.translate(origin);
                    let r = ui
                        .interact(area, ui.scope_id().with("cover"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Escolher capa"));
                    if let Some(texture) = &lists.texture {
                        ui.painter().add(
                            epaint::RectShape::filled(area, 7., Color32::WHITE).with_texture(
                                texture.id(),
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                            ),
                        );
                    } else if !lists.paths.is_empty() {
                        mosaic(ui, &mut self.artwork, &lists.paths, area);
                    } else {
                        ui.painter().rect_filled(area, 7., CARD);
                        icon(
                            ui,
                            Icon::Notes,
                            Rect::from_center_size(
                                area.center() - vec2(0., area.height() * 0.09),
                                Vec2::splat(area.height() * 0.27),
                            ),
                        );
                        ui.painter().text(
                            area.center() + vec2(0., area.height() * 0.19),
                            Align2::CENTER_CENTER,
                            "Escolher capa",
                            semibold(if small { 13. } else { 14. }),
                            SUB,
                        );
                    }
                    if lists.texture.is_some() || !lists.paths.is_empty() {
                        let radius = if small { 14. } else { 18. };
                        let p = area.right_bottom()
                            - Vec2::splat(radius + if small { 6. } else { 10. });
                        ui.painter().circle_filled(
                            p,
                            radius,
                            Color32::from_rgba_unmultiplied(20, 16, 24, 180),
                        );
                        let stroke = Stroke::new(1.3, WHITE);
                        let point = |x, y| p + vec2(x, y) * (radius / 18.);
                        ui.painter().add(Shape::closed_line(
                            vec![
                                point(-8., 8.),
                                point(-7., 3.),
                                point(4., -8.),
                                point(8., -4.),
                                point(-3., 7.),
                            ],
                            stroke,
                        ));
                        ui.painter()
                            .line_segment([point(1., -5.), point(5., -1.)], stroke);
                    }
                    focus_outline(ui, &r, area);
                    if r.on_hover_text("Escolher capa").clicked() {
                        task = Some(Task::ChooseCover(lists.draft));
                    }
                    editor_field(
                        ui,
                        layout.name.translate(origin),
                        &mut lists.name,
                        false,
                        small,
                    );
                    editor_field(
                        ui,
                        layout.description.translate(origin),
                        &mut lists.description,
                        true,
                        small,
                    );
                    let gallery_id = ui.scope_id().with(("gallery", lists.draft));
                    let mut open = ui.data(|d| d.get_temp::<bool>(gallery_id)).unwrap_or(false);
                    let left = bounds.left() + layout.size.x - pad;
                    let restore = editing || lists.texture.is_some();
                    let gallery_x = if restore {
                        left + if small { 169. } else { 186. }
                    } else {
                        left
                    };
                    let gallery = rect(gallery_x, action.center().y - 18., 36., 36.);
                    if assets::gallery_toggle(ui, gallery, open).clicked() {
                        open = !open;
                        ui.data_mut(|d| d.insert_temp(gallery_id, open));
                    }
                    if restore
                        && restore_button(
                            ui,
                            rect(left, action.center().y - 19., gallery_x - left - 2., 38.),
                        )
                        .clicked()
                    {
                        if let Some(id) = lists.editing {
                            task = Some(Task::Automatic(lists.draft, id));
                        } else {
                            lists.cover = spotibee_core::CoverEdit::Automatic.into();
                            lists.texture = None;
                        }
                    }
                    let mut submit_ui = ui.new_child(
                        UiBuilder::new()
                            .max_rect(action)
                            .layout(Layout::centered_and_justified(Direction::LeftToRight)),
                    );
                    let submit = if lists.editing.is_some() {
                        "Salvar"
                    } else {
                        "Criar"
                    };
                    if submit_ui
                        .add_enabled(
                            !lists.name.trim().is_empty(),
                            Button::new(RichText::new(submit).color(INK).font(title_font(15.)))
                                .min_size(action.size())
                                .fill(GOLD)
                                .corner_radius(22.),
                        )
                        .clicked()
                    {
                        let cover = std::sync::Arc::clone(&lists.cover);
                        task = Some(if let Some(id) = lists.editing {
                            Task::Edit(id, lists.name.clone(), lists.description.clone(), cover)
                        } else {
                            Task::Create(
                                lists.name.clone(),
                                lists.description.clone(),
                                cover,
                                lists.track,
                            )
                        });
                    }
                    if open || lists.error.is_some() {
                        ScrollArea::vertical()
                            .max_height((view.y - layout.size.y - 16.).max(48.))
                            .show(ui, |ui| {
                                Frame::new().inner_margin(Margin::symmetric(18, 8)).show(
                                    ui,
                                    |ui| {
                                        if let Some(error) = &lists.error {
                                            ui.colored_label(Color32::LIGHT_RED, error);
                                        }
                                        if open {
                                            assets::gallery(ui, lists);
                                        }
                                    },
                                );
                            });
                    }
                });
                ui.painter().rect_stroke(
                    ui.min_rect(),
                    12.,
                    Stroke::new(1., LINE),
                    StrokeKind::Inside,
                );
                return;
            }
            ui.set_width(330.);
            ui.heading(if lists.folder {
                "Criar playlist da pasta"
            } else {
                "Adicionar à playlist"
            });
            if let Some(error) = &lists.error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            if let (Some(batch), Some(destination)) = (&lists.batch, &lists.destination) {
                ui.label(format!(
                    "{} ocorrências. Como tratar as repetições?",
                    batch.selection.count()
                ));
                for (name, policy) in [
                    ("Somente novas", Duplicates::OnlyNew),
                    ("Adicionar todas", Duplicates::All),
                ] {
                    if ui.add_enabled(!lists.busy, Button::new(name)).clicked() {
                        task = Some(Task::Apply(
                            batch.clone(),
                            BatchAction::Append(destination.clone(), policy),
                        ));
                    }
                }
                if ui.button("Cancelar").clicked() {
                    ui.close();
                }
                return;
            }
            ui.add_enabled_ui(!lists.busy || lists.confirm.is_none(), |ui| {
                if let Some((id, track)) = lists.confirm {
                    ui.label("A faixa já está nesta playlist. Adicionar outra vez?");
                    if ui.button("Adicionar novamente").clicked() {
                        task = Some(Task::Append(id, track, true));
                    }
                    return;
                }
                if let Some(batch) = &lists.batch {
                    if ui
                        .add_enabled(!lists.busy, Button::new("Incluir nas Favoritas"))
                        .clicked()
                    {
                        task = Some(Task::Apply(batch.clone(), BatchAction::Favorite));
                    }
                } else if let Some(track) = lists.track
                    && ui
                        .add_enabled(
                            !lists.busy,
                            Button::new(if lists.favorite {
                                "Retirar das Favoritas"
                            } else {
                                "Incluir nas Favoritas"
                            }),
                        )
                        .clicked()
                {
                    task = Some(Task::Favorite(track, !lists.favorite));
                }
                if lists.track.is_some() || lists.batch.is_some() {
                    if ui
                        .add(
                            TextEdit::singleline(&mut lists.query)
                                .hint_text("Buscar playlist")
                                .desired_width(320.),
                        )
                        .changed()
                    {
                        page = Some(0);
                    }
                    ScrollArea::vertical().max_height(146.).show(ui, |ui| {
                        for entry in &lists.entries {
                            if ui
                                .add_enabled(!lists.busy, Button::new(&entry.name).truncate())
                                .clicked()
                            {
                                if let Some(track) = lists.track {
                                    task = Some(Task::Append(entry.id, track, false));
                                } else {
                                    lists.destination = Some(Destination::Existing(entry.id));
                                }
                            }
                        }
                    });
                    if let Some(offset) = pagination(ui, lists) {
                        page = Some(offset);
                    }
                    ui.separator();
                }
                ui.add(
                    TextEdit::singleline(&mut lists.name)
                        .hint_text("Nome da nova playlist")
                        .desired_width(320.),
                );
                if ui
                    .add_enabled(
                        !lists.busy && !lists.name.trim().is_empty(),
                        Button::new("Criar playlist"),
                    )
                    .clicked()
                {
                    if lists.batch.is_some() {
                        lists.destination = Some(Destination::New(lists.name.clone()));
                        return;
                    }
                    if lists.folder {
                        task = Some(Task::Folder(
                            lists.name.clone(),
                            self.catalog.view.source.clone(),
                            self.catalog.view.query.clone(),
                        ));
                    } else {
                        lists.creating = true;
                    }
                }
            });
            if ui.button("Cancelar").clicked() {
                ui.close();
            }
        });
        if response.should_close() {
            self.catalog.picker(false, None);
        } else if let Some(task) = task {
            self.catalog.playlist(task);
        } else if let Some(offset) = page {
            self.catalog.list_page(offset);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_preserva_campos_e_acoes_nas_quatro_pranchas() {
        for (view, size, cover) in [
            (vec2(480., 480.), vec2(432., 276.), 136.),
            (vec2(768., 1336.), vec2(456., 594.), 224.),
            (vec2(900., 640.), vec2(528., 324.), 168.),
            (vec2(1280., 800.), vec2(560., 348.), 184.),
        ] {
            let layout = EditorLayout::new(view);
            assert_eq!(layout.size, size);
            assert_eq!(layout.cover.size(), Vec2::splat(cover));
            let fields = [layout.name, layout.description, layout.button, layout.cover];
            let bounds = Rect::from_min_size(Pos2::ZERO, size);
            for (i, area) in fields.iter().enumerate() {
                assert!(bounds.contains_rect(*area));
                assert!(fields[..i].iter().all(|other| !other.intersects(*area)));
            }
        }
    }
}
