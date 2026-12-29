use super::*;
use crate::playlists::{Lists, Task};

use spotibee_core::{BatchAction, Destination, Duplicates};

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
    pub(super) fn playlist_side(&mut self, ui: &mut Ui, left: f32, h: f32) {
        let expanded = left > RAIL;
        if !expanded && h < 390. {
            return;
        }
        let add = rect(left - 54., if h < 390. { 18. } else { 350. }, 34., 34.);
        if h >= 390. && expanded {
            label(ui, 22., 367., "PLAYLISTS", 12., MUTED);
        }
        let r = hit(ui, add, "Nova playlist").on_hover_text("Nova playlist");
        label(ui, add.left() + 8., add.center().y, "+", 24., GOLD);
        focus_outline(ui, &r, add);
        if r.clicked() {
            self.catalog.picker(true, None);
        }
        if !expanded
            || h <= 410.
            || matches!(
                self.catalog.view.source,
                spotibee_core::Collection::Folder(..)
            )
        {
            return;
        }
        let body = rect(16., 391., left - 27., h - 400.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.shrink_clip_rect(body);
        let lists = &self.catalog.lists;
        let mut offset = None;
        let mut target = None;
        ScrollArea::vertical()
            .id_salt("playlists")
            .show(&mut list, |ui| {
                if ui
                    .selectable_label(false, RichText::new("Favoritas").color(GOLD).size(15.))
                    .clicked()
                {
                    target = Some(("Favoritas".into(), spotibee_core::Collection::Favorites));
                }
                for entry in &lists.entries {
                    if ui
                        .add(
                            Button::selectable(
                                false,
                                RichText::new(&entry.name).size(14.).color(SUB),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&entry.description)
                        .clicked()
                    {
                        target = Some((
                            entry.name.clone(),
                            spotibee_core::Collection::Playlist(entry.id),
                        ));
                    }
                }
                offset = pagination(ui, lists);
                if !self.import.status.is_empty() {
                    ui.separator();
                    ui.label(
                        RichText::new(&self.import.status).color(if self.import.warning {
                            Color32::LIGHT_RED
                        } else {
                            SUB
                        }),
                    );
                }
            });
        if let Some((title, source)) = target {
            self.catalog.visit(crate::catalog::View {
                title,
                source,
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        if let Some(offset) = offset {
            self.catalog.list_page(offset);
        }
    }

    pub(super) fn playlist_header(&mut self, ui: &Ui, x: f32, width: f32) {
        let Some((info, paths)) = self.catalog.header() else {
            return;
        };
        let area = rect(x, 71., 58., 58.);
        if paths.len() == 4 {
            for (i, path) in paths.iter().enumerate() {
                cover(
                    ui,
                    &mut self.artwork,
                    Some(path),
                    rect(
                        x + (i % 2) as f32 * 29.,
                        71. + (i / 2) as f32 * 29.,
                        28.,
                        28.,
                    ),
                );
            }
        } else {
            cover(
                ui,
                &mut self.artwork,
                paths.first().map(|p| p.as_path()),
                area,
            );
        }
        cell(ui, x + 69., x + width - 115., 90., &info.name, 20., WHITE);
        cell(
            ui,
            x + 69.,
            x + width - 115.,
            115.,
            info.description.as_deref().unwrap_or("Playlist"),
            13.,
            MUTED,
        );
        let edit = rect(x + width - 105., 67., 105., 24.);
        label(ui, edit.left(), 79., "Editar playlist", 13., GOLD);
        let r = hit(ui, edit, "edit_playlist");
        focus_outline(ui, &r, edit);
        if r.clicked() {
            let (id, name, description) = (
                info.id,
                info.name.clone(),
                info.description.clone().unwrap_or_default(),
            );
            let lists = &mut self.catalog.lists;
            lists.dialog = true;
            lists.editing = Some(id);
            lists.name = name;
            lists.description = description;
            lists.error = None;
        }
    }

    pub(super) fn playlist_dialog(&mut self, ctx: &Context) {
        let lists = &mut self.catalog.lists;
        if !lists.dialog {
            return;
        }
        let mut task = None;
        let mut page = None;
        let response = Modal::new(Id::unique("playlist_dialog")).show(ctx, |ui| {
            ui.set_width(330.);
            ui.heading(if lists.editing.is_some() {
                "Editar playlist"
            } else if lists.track.is_some() || lists.batch.is_some() {
                "Adicionar à playlist"
            } else {
                "Nova playlist"
            });
            if let Some(error) = &lists.error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            if let Some(id) = lists.editing {
                use spotibee_core::CoverEdit;
                ui.add_enabled_ui(!lists.busy, |ui| {
                    ui.label("Título");
                    ui.text_edit_singleline(&mut lists.name);
                    ui.label("Descrição");
                    ui.text_edit_multiline(&mut lists.description);
                    ui.horizontal(|ui| {
                        if ui.button("Escolher capa").clicked() {
                            task = Some(Task::ChooseCover(id));
                        }
                        if ui.button("Restaurar mosaico").clicked() {
                            lists.cover = CoverEdit::Automatic;
                        }
                    });
                    ui.label(match &lists.cover {
                        CoverEdit::Keep => "Capa atual",
                        CoverEdit::Automatic => "Capa automática",
                        CoverEdit::Replace(_) => "Nova capa selecionada",
                    });
                    if ui
                        .add_enabled(!lists.name.trim().is_empty(), Button::new("Salvar"))
                        .clicked()
                    {
                        task = Some(Task::Edit(
                            id,
                            lists.name.clone(),
                            lists.description.clone(),
                            std::mem::take(&mut lists.cover),
                        ));
                    }
                });
                if ui.button("Cancelar").clicked() {
                    ui.close();
                }
                return;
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
                    task = Some(if lists.folder {
                        Task::Folder(
                            lists.name.clone(),
                            self.catalog.view.source.clone(),
                            self.catalog.view.query.clone(),
                        )
                    } else {
                        Task::Create(lists.name.clone(), lists.track)
                    });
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
