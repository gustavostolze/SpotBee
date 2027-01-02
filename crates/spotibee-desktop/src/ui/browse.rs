use super::*;
use crate::catalog::View;
use spotibee_core::{Collection, Directory};

impl App {
    pub(super) fn destinations(&mut self, ui: &mut Ui, left: f32, nav: &panels::Navigation) {
        let area = nav.artists;
        let y = area.center().y;
        let r = hit(ui, area, "Artistas").on_hover_text("Artistas");
        if matches!(
            self.catalog.view.directory,
            Some(Directory::Artists | Directory::Discography(_))
        ) || matches!(self.catalog.view.source, Collection::Artist(_))
        {
            ui.painter().rect_filled(area, 6., CHECKED);
        } else if r.hovered() {
            ui.painter().rect_filled(area, 6., LINE);
        }
        focus_outline(ui, &r, area);
        ui.painter()
            .circle_stroke(pos2(35., y - 5.), 5., Stroke::new(1.6, SUB));
        ui.painter().add(Shape::line(
            (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 12.;
                    pos2(35. + 9. * a.cos(), y + 11. - 8. * a.sin())
                })
                .collect(),
            Stroke::new(1.7, SUB),
        ));
        let accent = pos2(43., y + 5.);
        ui.painter().add(Shape::closed_line(
            [
                vec2(0., -3.5),
                vec2(1., -1.),
                vec2(3.5, 0.),
                vec2(1., 1.),
                vec2(0., 3.5),
                vec2(-1., 1.),
                vec2(-3.5, 0.),
                vec2(-1., -1.),
            ]
            .map(|offset| accent + offset)
            .to_vec(),
            Stroke::new(1., SUB),
        ));
        if left >= 200. {
            label(ui, 59., y, "Artistas", 14., SUB);
        }
        if r.clicked() {
            self.catalog.visit(View {
                title: "Artistas".into(),
                directory: Some(Directory::Artists),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        let area = nav.albums;
        let y = area.center().y;
        let r = hit(ui, area, "Álbuns").on_hover_text("Álbuns");
        if matches!(self.catalog.view.directory, Some(Directory::Albums))
            || matches!(self.catalog.view.source, Collection::Album(_))
        {
            ui.painter().rect_filled(area, 6., CHECKED);
        } else if r.hovered() {
            ui.painter().rect_filled(area, 6., LINE);
        }
        focus_outline(ui, &r, area);
        for radius in [3., 10.] {
            ui.painter()
                .circle_stroke(pos2(35., y), radius, Stroke::new(1.6, SUB));
        }
        if left >= 200. {
            label(ui, 59., y, "Álbuns", 14., SUB);
        }
        if r.clicked() {
            self.catalog.visit(View {
                title: "Álbuns".into(),
                directory: Some(Directory::Albums),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        let area = nav.favorites;
        let r = hit(ui, area, "Favoritos").on_hover_text("Favoritos");
        let active = matches!(self.catalog.view.source, Collection::Favorites);
        if active || r.hovered() {
            ui.painter()
                .rect_filled(area, 6., if active { CHECKED } else { LINE });
        }
        focus_outline(ui, &r, area);
        let ink = if active { GOLD } else { SUB };
        let c = pos2(35., area.center().y);
        let star = (0..10)
            .map(|i| {
                let a = i as f32 * std::f32::consts::PI / 5.;
                c + vec2(a.sin(), -a.cos()) * if i % 2 == 0 { 11.5 } else { 4.6 }
            })
            .collect();
        ui.painter()
            .add(Shape::closed_line(star, Stroke::new(1.7, ink)));
        if left >= 200. {
            label(ui, 59., c.y, "Favoritos", 14., ink);
        }
        if r.clicked() {
            self.catalog.visit(View {
                title: "Favoritas".into(),
                source: Collection::Favorites,
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        let area = nav.folders;
        let y = area.center().y;
        let r = hit(ui, area, "Pastas").on_hover_text("Pastas");
        if r.hovered()
            || matches!(self.catalog.view.source, Collection::Folder(..))
            || matches!(self.catalog.view.directory, Some(Directory::Roots))
        {
            ui.painter().rect_filled(area, 6., LINE);
        }
        focus_outline(ui, &r, area);
        icon(
            ui,
            Icon::Directory,
            rect(
                if area.width() > 130. {
                    24.
                } else {
                    area.center().x - 12.
                },
                y - 12.,
                24.,
                24.,
            ),
        );
        if left >= 200. && area.width() > 130. {
            label(ui, 59., y, "Pastas", 14., SUB);
        }
        if r.clicked() {
            self.catalog.visit(View {
                title: "Pastas".into(),
                directory: Some(Directory::Roots),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        if left >= 200. && nav.folders.top() > 421. {
            self.tree(ui, left, nav.folders.top());
        }
    }

    fn tree(&mut self, ui: &mut Ui, left: f32, h: f32) {
        let Collection::Folder(id, path, _) = &self.catalog.view.source else {
            return;
        };
        let tree = &self.catalog.tree;
        let body = rect(12., 395., left - 22., h - 402.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.shrink_clip_rect(body);
        let mut target = None;
        let mut page = None;
        ScrollArea::vertical()
            .id_salt("tree")
            .show(&mut list, |ui| {
                ui.label(RichText::new(&self.catalog.view.title).color(GOLD));
                if tree.offset > 0 && ui.button("Anteriores").clicked() {
                    page = Some(tree.offset.saturating_sub(32));
                }
                for entry in &tree.entries {
                    if ui
                        .selectable_label(false, format!("  › {}", entry.name))
                        .clicked()
                    {
                        target = Some(View::folder(
                            *id,
                            format!("{path}{}/", entry.name),
                            self.catalog.view.root.clone(),
                            self.catalog.recursive,
                        ));
                    }
                }
                if tree.offset + tree.entries.len() < tree.count && ui.button("Próximas").clicked()
                {
                    page = Some(tree.offset + 32);
                }
            });
        if let Some(offset) = page {
            self.catalog.tree_page(offset);
        }
        if let Some(view) = target {
            self.catalog.visit(view);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn collection_tools(&mut self, ui: &Ui, x: f32, width: f32) {
        if self.catalog.view.global {
            for (i, (name, kind)) in [
                ("Músicas", None),
                ("Artistas", Some(Directory::Artists)),
                ("Álbuns", Some(Directory::Albums)),
                ("Playlists", Some(Directory::Playlists)),
            ]
            .into_iter()
            .enumerate()
            {
                let area = rect(x + i as f32 * 80., 65., 76., 27.);
                label(
                    ui,
                    area.left(),
                    area.center().y,
                    name,
                    13.,
                    if self.catalog.view.directory == kind {
                        GOLD
                    } else {
                        SUB
                    },
                );
                if hit(ui, area, name).clicked() {
                    self.catalog.visit(View {
                        global: true,
                        query: self.catalog.view.query.clone(),
                        title: name.into(),
                        directory: kind,
                        ..Default::default()
                    });
                    ui.ctx().request_repaint();
                }
            }
        }
        let Collection::Folder(id, path, recursive) = self.catalog.view.source.clone() else {
            return;
        };
        let title = ui
            .interact(
                rect(x, 91., width - 116., 26.),
                ui.make_persistent_id("folder_actions"),
                Sense::click(),
            )
            .on_hover_text(&path);
        if let Some(action) = rows::menu(&title, false, false)
            && let Some(first) = self.catalog.first()
        {
            match action {
                rows::Action::Playlist => {
                    self.catalog.picker(true, None);
                    self.catalog.lists.folder = true;
                    self.catalog.lists.name = self.catalog.view.title.clone();
                }
                rows::Action::Play => {
                    self.player
                        .play(&self.config, &self.catalog, 0, first.clone())
                }
                rows::Action::Enqueue(next) => {
                    self.player
                        .command(self.player.controller.enqueue_collection(
                            self.config.clone(),
                            self.catalog.view.ordered_source(),
                            self.catalog.view.query.clone(),
                            first.clone(),
                            self.catalog.count(),
                            next,
                        ))
                }
                _ => {}
            }
        }
        let root = self.catalog.view.root.clone();
        let mut target = None;
        let up = rect(x, 65., 74., 25.);
        if path != root {
            label(ui, x, 77., "‹ Acima", 13., GOLD);
            if hit(ui, up, "up").on_hover_text(&path).clicked()
                && let Some((parent, _)) = path.trim_end_matches('/').rsplit_once('/')
            {
                target = Some(View::folder(
                    id,
                    format!("{parent}/"),
                    root.clone(),
                    recursive,
                ));
            }
        }
        let children = rect(x + 78., 65., 98., 25.);
        label(ui, children.left(), 77., "Abrir pastas", 13., SUB);
        if hit(ui, children, "children").on_hover_text(&path).clicked() {
            target = Some(View {
                root: root.clone(),
                title: path.clone(),
                directory: Some(Directory::Folders(id, path.clone())),
                ..Default::default()
            });
        }
        let option = rect(x + width - 153., 65., 153., 25.);
        label(
            ui,
            option.left(),
            77.,
            if recursive {
                "[x] Incluir subpastas"
            } else {
                "[ ] Incluir subpastas"
            },
            13.,
            if recursive { GOLD } else { MUTED },
        );
        if hit(ui, option, "recursive").clicked() {
            self.catalog.recursive = !recursive;
            target = Some(View::folder(id, path, root, !recursive));
        }
        if let Some(view) = target {
            self.catalog.visit(view);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn initials(ui: &Ui, name: &str, area: Rect, id: i64) {
        let short: String = name
            .split_whitespace()
            .filter_map(|part| part.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        let color = [
            Color32::from_rgb(41, 125, 105),
            Color32::from_rgb(48, 97, 164),
            Color32::from_rgb(133, 70, 127),
        ][id.rem_euclid(3) as usize];
        ui.painter()
            .circle_filled(area.center(), area.width() / 2., color);
        ui.painter().text(
            area.center(),
            Align2::CENTER_CENTER,
            short,
            semibold(area.width() * 0.31),
            WHITE,
        );
    }

    pub(super) fn directory(&mut self, ui: &mut Ui, x: f32, width: f32, h: f32) {
        let count = self.catalog.count();
        cell(
            ui,
            x,
            x + width - 80.,
            103.,
            &self.catalog.view.title,
            23.,
            WHITE,
        );
        label(ui, x + width - 73., 103., &count.to_string(), 14., MUTED);
        if count == 0 {
            if !self.catalog.loading() {
                cell(
                    ui,
                    x,
                    x + width,
                    164.,
                    self.catalog.error.as_deref().unwrap_or("Nenhum resultado."),
                    14.,
                    MUTED,
                );
            }
            return;
        }
        let body = rect(x - 8., 132., width + 20., h - 132.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.shrink_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("entries")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.catalog.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(self.catalog.view.scroll);
        }
        let mut target = None;
        let compact = width < 440.
            && matches!(
                self.catalog.view.directory,
                Some(Directory::Artists | Directory::TopArtists)
            );
        let cols = if compact { 2 } else { 1 };
        let output = scroll.show_rows(&mut list, 56., count.div_ceil(cols), |ui, range| {
            let items = range.start * cols..(range.end * cols).min(count);
            self.catalog.visible(items.clone());
            let mut row = Rect::NOTHING;
            for i in items {
                if i % cols == 0 {
                    row = ui.allocate_space(vec2(width + 12., 56.)).1;
                }
                let area = if compact {
                    rect(
                        x + (i % 2) as f32 * (width + 8.) / 2.,
                        row.top(),
                        width / 2. - 4.,
                        50.,
                    )
                } else {
                    row
                };
                if compact {
                    ui.painter().rect_filled(area, 8., CARD);
                }
                let Some(entry) = self.catalog.entry(i) else {
                    continue;
                };
                let r = ui.interact(
                    area,
                    ui.make_persistent_id(("entry", entry.id, i)),
                    Sense::click(),
                );
                r.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Button,
                        true,
                        format!("{} · {}", entry.name, entry.description),
                    )
                });
                let r = r.on_hover_text(&entry.name);
                if r.hovered() {
                    ui.painter().rect_filled(area, 6., LINE);
                }
                focus_outline(ui, &r, area);
                let y = area.center().y;
                let (x, width) = if compact {
                    (area.left() + 4., area.width() - 6.)
                } else {
                    (x, width)
                };
                if compact {
                    Self::initials(ui, &entry.name, rect(x, y - 18., 36., 36.), entry.id);
                } else {
                    cover(
                        ui,
                        &mut self.artwork,
                        entry.cover.as_deref(),
                        rect(x, y - 21., 42., 42.),
                    );
                }
                cell(ui, x + 55., x + width, y - 10., &entry.name, 16., WHITE);
                cell(
                    ui,
                    x + 55.,
                    x + width,
                    y + 11.,
                    &entry.description,
                    13.,
                    MUTED,
                );
                if r.clicked() {
                    target = Some(match self.catalog.view.directory.as_ref() {
                        Some(Directory::Playlists | Directory::RecentPlaylists) => View {
                            title: entry.name.clone(),
                            source: Collection::Playlist(entry.id),
                            ..Default::default()
                        },
                        Some(Directory::Roots) => {
                            let root = format!("{}/", entry.name.trim_end_matches('/'));
                            View::folder(entry.id, root.clone(), root, self.catalog.recursive)
                        }
                        Some(Directory::Folders(id, path)) => View::folder(
                            *id,
                            format!("{path}{}/", entry.name),
                            self.catalog.view.root.clone(),
                            self.catalog.recursive,
                        ),
                        kind => View {
                            title: entry.name.clone(),
                            source: if matches!(
                                kind,
                                Some(Directory::Artists | Directory::TopArtists)
                            ) {
                                Collection::Artist(entry.id)
                            } else {
                                Collection::Album(entry.id)
                            },
                            ..Default::default()
                        },
                    });
                }
            }
        });
        self.catalog.view.scroll = output.state.clamped_offset().y;
        if let Some(view) = target {
            self.catalog.visit(view);
            ui.ctx().request_repaint();
        }
    }
}

impl View {
    pub(super) fn folder(id: i64, path: String, root: String, recursive: bool) -> Self {
        let title = path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("/")
            .to_owned();
        Self {
            title,
            root,
            source: Collection::Folder(id, path, recursive),
            ..Default::default()
        }
    }
}
