use super::*;
use crate::{
    catalog::View,
    home::{Card, Task},
};
use spotibee_core::{Collection, Directory};

#[derive(Debug, PartialEq)]
enum Click {
    Open,
    Play,
    Pin,
    Move(i64),
}

fn card(
    ui: &Ui,
    art: &mut Artwork,
    item: &Card,
    area: Rect,
    section: &'static str,
) -> Option<Click> {
    let compact = item.shortcut.is_some();
    if !ui.is_rect_visible(area) {
        return None;
    }
    let response = ui
        .interact(
            area,
            ui.make_persistent_id(("home_card", section, item.entry.id)),
            if compact {
                Sense::click_and_drag()
            } else {
                Sense::click()
            },
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &item.entry.name));
    let mut action = None;
    if item.index.is_none() {
        response.context_menu(|ui| {
            if ui
                .button(if item.pinned {
                    "Desafixar"
                } else {
                    "Fixar no início"
                })
                .clicked()
            {
                action = Some(Click::Pin);
                ui.close();
            }
        });
    }
    let mut fill = if response.hovered() || response.has_focus() {
        LINE
    } else {
        if compact { TILE } else { CARD }
    };
    if let Some(id) = item.shortcut {
        response.dnd_set_drag_payload(id);
        if response.dnd_hover_payload::<i64>().is_some() {
            fill = CHECKED;
        }
        if let Some(from) = response.dnd_release_payload::<i64>()
            && *from != id
        {
            action = Some(Click::Move(*from));
        }
    }
    ui.painter()
        .rect_filled(area, if compact { 5. } else { 7. }, fill);
    focus_outline(ui, &response, area);
    let size = if compact {
        area.height()
    } else {
        area.width() - 16.
    };
    let img = Rect::from_min_size(
        area.min + Vec2::splat(if compact { 0. } else { 8. }),
        Vec2::splat(size),
    );
    cover(ui, art, item.entry.cover.as_deref(), img);
    if !compact && (item.index.is_some() || matches!(item.source, Collection::Album(_))) {
        stage::zoom_target(ui, item.entry.cover.as_deref(), img);
        let play = Rect::from_center_size(img.right_bottom() - vec2(21., 21.), Vec2::splat(34.));
        let r = ui.interact(play, response.id.with("play"), Sense::click());
        r.widget_info(|| {
            WidgetInfo::labeled(
                Role::Button,
                true,
                format!("Reproduzir {}", item.entry.name),
            )
        });
        if r.clicked() {
            action = Some(Click::Play);
        }
        focus_outline(ui, &r, play);
    }
    let x = if compact {
        img.right() + 11.
    } else {
        img.left()
    };
    let y = if compact {
        area.center().y
    } else {
        img.bottom() + 18.
    };
    let mut end = area.right() - 7.;
    if item.pinned && (response.hovered() || response.has_focus()) {
        ui.painter()
            .circle_filled(area.right_top() + vec2(-8., 8.), 2.5, GOLD);
    }
    if !compact {
        cell(ui, x, end, y + 20., &item.entry.description, 12., MUTED);
    }
    let center = if compact {
        pos2(end - 16., y)
    } else {
        img.right_bottom() - vec2(21., 21.)
    };
    if ui.rect_contains_pointer(area) || response.has_focus() {
        if compact {
            end -= 34.;
        }
        ui.painter().circle_filled(center, 16., GOLD);
        icon(
            ui,
            Icon::Play,
            Rect::from_center_size(center, Vec2::splat(18.)),
        );
    }
    if compact {
        ui.painter()
            .with_clip_rect(
                ui.clip_rect()
                    .intersect(rect(x, area.top(), end - x, area.height())),
            )
            .text(
                pos2(x, y),
                Align2::LEFT_CENTER,
                &item.entry.name,
                title_font(if size < 40. { 13. } else { 14.5 }),
                WHITE,
            );
    } else {
        cell(ui, x, end, y, &item.entry.name, 14., WHITE);
    }
    if response.clicked() {
        action = Some(
            if response
                .interact_pointer_pos()
                .is_some_and(|p| p.distance(center) <= 18.)
                || item.index.is_some()
            {
                Click::Play
            } else {
                Click::Open
            },
        );
    }
    action
}

fn resume(
    ui: &mut Ui,
    art: &mut Artwork,
    track: &spotibee_core::TrackSummary,
    path: Option<&Path>,
    ms: u64,
    width: f32,
) -> bool {
    ui.add_space(12.);
    ui.label(
        RichText::new("Continue de onde parou")
            .strong()
            .size(19.)
            .color(WHITE),
    );
    let (_, area) = ui.allocate_space(vec2(width, 72.));
    let r = hit(ui, area, "resume_home").on_hover_text("Retomar reprodução");
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Retomar reprodução"));
    ui.painter()
        .rect_filled(area, 8., if r.hovered() { LINE } else { PANEL });
    focus_outline(ui, &r, area);
    let x = area.left();
    let y = area.center().y;
    cover(ui, art, path, rect(x + 8., y - 28., 56., 56.));
    cell(
        ui,
        x + 78.,
        area.right() - 64.,
        y - 14.,
        &track.title,
        16.,
        WHITE,
    );
    cell(
        ui,
        x + 78.,
        area.right() - 64.,
        y + 6.,
        &format!(
            "{} / {}   ·   {}",
            clock(ms),
            clock(track.duration_ms),
            track.artist.as_deref().unwrap_or_default()
        ),
        13.,
        SUB,
    );
    let progress = (ms as f32 / track.duration_ms.max(1) as f32).min(1.);
    let bar = rect(x + 78., y + 23., width - 142., 3.);
    ui.painter().rect_filled(bar, 2., MUTED);
    ui.painter().rect_filled(
        rect(bar.left(), bar.top(), progress * bar.width(), 3.),
        2.,
        GOLD,
    );
    let center = pos2(area.right() - 32., y);
    ui.painter().circle_filled(center, 19., GOLD);
    icon(
        ui,
        Icon::Play,
        Rect::from_center_size(center, Vec2::splat(20.)),
    );
    r.clicked()
}

fn card_width(width: f32) -> f32 {
    let n = ((width + 8.) / 156.).floor().max(2.);
    ((width + 8.) / n - 8.).clamp(124., 196.)
}

fn filter(kind: Option<&Directory>) -> usize {
    match kind {
        Some(Directory::RecentPlaylists) => 1,
        Some(Directory::RecentAlbums) => 2,
        Some(Directory::Artists | Directory::TopArtists) => 3,
        Some(Directory::Roots) => 4,
        _ => 0,
    }
}

impl App {
    pub(super) fn pin_collection(&mut self, ui: &Ui, x: f32, width: f32) {
        let source = &self.catalog.view.source;
        if !matches!(
            source,
            Collection::Playlist(_)
                | Collection::Album(_)
                | Collection::Artist(_)
                | Collection::Folder(..)
                | Collection::Favorites
        ) {
            return;
        }
        let pinned = self
            .catalog
            .home
            .links
            .iter()
            .any(|link| link.pinned && &link.source == source);
        let area = rect(x + width - 105., 115., 105., 18.);
        label(
            ui,
            area.left(),
            123.,
            if pinned {
                "Desafixar"
            } else {
                "Fixar no início"
            },
            11.,
            SUB,
        );
        if hit(ui, area, "pin_home").clicked() {
            self.catalog.home_task(Task::Pin(source.clone(), !pinned));
        }
    }

    pub(super) fn home_screen(&mut self, ui: &mut Ui, x: f32, width: f32, h: f32) {
        let small = width < 470.;
        let (x, width) = if small {
            (x - 8., width + 16.)
        } else {
            (x, width)
        };
        let mut left = x;
        for (index, title) in ["Tudo", "Playlists", "Álbuns", "Artistas", "Pastas"]
            .into_iter()
            .enumerate()
        {
            let w = [49., 84., 63., 77., 63.][index];
            let area = rect(left, 75., w, 28.);
            let r = hit(ui, area, title);
            let active = self.catalog.view.filter == index;
            ui.painter().rect_filled(
                area,
                14.,
                if active {
                    GOLD
                } else if r.hovered() {
                    Color32::from_gray(64)
                } else {
                    SEARCH
                },
            );
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                title,
                FontId::proportional(13.),
                if active { BG } else { WHITE },
            );
            focus_outline(ui, &r, area);
            if r.clicked() {
                self.catalog.view.filter = index;
                self.catalog.view.scroll = 0.;
                self.catalog.reset_scroll = true;
                ui.ctx().request_repaint();
            }
            left += w + 6.;
        }
        let body = rect(x, 119., width + 9., h - 122.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.shrink_clip_rect(body);
        let mut scroll = ScrollArea::vertical()
            .id_salt("home")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.catalog.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(self.catalog.view.scroll);
        }
        let selected = self.catalog.view.filter;
        let home = &self.catalog.home;
        let mut open = None;
        let mut restart = false;
        let mut choice = None;
        let output = scroll.show(&mut list, |ui| {
            if let Some(msg) = self
                .catalog
                .warning
                .as_ref()
                .or(self.catalog.error.as_ref())
                .or(self.player.error.as_ref())
            {
                ui.colored_label(Color32::LIGHT_RED, msg);
            }
            if home.empty {
                ui.add_space(14.);
                ui.heading(
                    RichText::new("Comece pela sua música")
                        .size(24.)
                        .color(WHITE),
                );
                ui.label("Escolha uma pasta de áudio. Os arquivos permanecem onde estão.");
                ui.add_space(8.);
                if ui
                    .add_enabled(
                        !self.import.busy(),
                        Button::new(RichText::new("Importar pasta").color(BG).strong())
                            .fill(GOLD)
                            .min_size(vec2(144., 36.)),
                    )
                    .clicked()
                {
                    self.import.start(self.config.clone(), ui.ctx().clone());
                }
                if !self.import.status.is_empty() {
                    ui.label(&self.import.status);
                }
                ui.add_space(22.);
            }
            let gap = if small { 5. } else { 8. };
            let step = if small { 37. } else { 56. };
            let columns = if width >= 750. && h < 700. { 4 } else { 2 };
            let tile = (width + gap) / columns as f32;
            let toggle = ui.make_persistent_id(("todos_atalhos", selected));
            let expanded = ui.data(|data| data.get_temp::<bool>(toggle).unwrap_or_default());
            let mut extra = false;
            let mut index: usize = 0;
            let top = ui.cursor().top();
            for item in &home.links {
                let kind = match item.source {
                    Collection::Favorites | Collection::Playlist(_) => 1,
                    Collection::Album(_) => 2,
                    Collection::Artist(_) => 3,
                    _ => 4,
                };
                if selected != 0 && selected != kind {
                    continue;
                }
                if small && index == 4 {
                    extra = true;
                    if !expanded {
                        break;
                    }
                }
                let area = rect(
                    x + (index % columns) as f32 * tile,
                    top + (index / columns) as f32 * step,
                    tile - gap,
                    step - gap,
                );
                let key = ui.make_persistent_id(("home_card", "atalhos", item.entry.id));
                if ui.memory(|m| m.has_focus(key)) && !shortcuts::overlay_open(ui.ctx()) {
                    let target = ui.input_mut(|i| {
                        if i.consume_key(Modifiers::ALT, Key::ArrowUp) {
                            index.checked_sub(1)
                        } else if i.consume_key(Modifiers::ALT, Key::ArrowDown) {
                            Some(index + 1)
                        } else {
                            None
                        }
                    });
                    if selected == 0
                        && let Some(to) = target.and_then(|pos| home.links.get(pos))
                    {
                        choice = Some((to, Click::Move(item.entry.id)));
                    }
                }
                if let Some(action) = card(ui, &mut self.artwork, item, area, "atalhos") {
                    choice = Some((item, action));
                }
                index += 1;
            }
            ui.add_space(index.div_ceil(columns) as f32 * step);
            if extra
                && ui
                    .button(if expanded {
                        "Mostrar menos"
                    } else {
                        "Mostrar tudo"
                    })
                    .clicked()
            {
                ui.data_mut(|data| data.insert_temp(toggle, !expanded));
            }
            let snapshot = &self.player.snapshot;
            if selected == 0
                && snapshot.status == PlaybackStatus::Paused
                && let Some(track) = &snapshot.current_track
                && !track.is_missing
            {
                restart = resume(
                    ui,
                    &mut self.artwork,
                    track,
                    self.catalog
                        .detail
                        .as_ref()
                        .and_then(|d| d.artwork_cache_path.as_deref()),
                    snapshot.position_ms,
                    width,
                );
            }
            for section in &home.sections {
                let kind = filter(section.directory.as_ref());
                if section.cards.is_empty()
                    || (selected != 0 && selected != kind)
                    || (selected == 0
                        && matches!(
                            section.directory,
                            Some(Directory::Artists | Directory::Roots)
                        ))
                {
                    continue;
                }
                ui.add_space(14.);
                let (_, title) = ui.allocate_space(vec2(width, 28.));
                let button = rect(title.right() - 91., title.top(), 91., 28.);
                let show = ui
                    .interact(
                        button,
                        ui.make_persistent_id(("all", section.label)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                show.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Button,
                        true,
                        format!("Mostrar tudo · {}", section.label),
                    )
                });
                focus_outline(ui, &show, button);
                cell(
                    ui,
                    x,
                    button.left() - 5.,
                    title.center().y,
                    section.label,
                    if width < 470. { 15. } else { 19. },
                    WHITE,
                );
                label(
                    ui,
                    button.left() + 7.,
                    title.center().y,
                    "Mostrar tudo",
                    13.,
                    if show.hovered() { GOLD } else { SUB },
                );
                if show.clicked() {
                    open = Some(View {
                        title: section.label.to_owned(),
                        directory: section.directory.clone(),
                        source: if section.directory.is_none() {
                            section.cards[0].source.clone()
                        } else {
                            Collection::Tracks
                        },
                        ..Default::default()
                    });
                }
                let size = card_width(width);
                ui.add_space(7.);
                ScrollArea::horizontal()
                    .id_salt(section.label)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for item in &section.cards {
                                let (_, area) = ui.allocate_space(vec2(size, size + 42.));
                                if let Some(action) =
                                    card(ui, &mut self.artwork, item, area, section.label)
                                {
                                    choice = Some((item, action));
                                }
                            }
                        });
                    });
            }
            ui.add_space(15.);
        });
        self.catalog.view.scroll = output.state.clamped_offset().y;
        if let Some(view) = open {
            self.catalog.visit(view);
            ui.ctx().request_repaint();
            return;
        }
        if restart {
            self.player.command(self.player.controller.resume());
        }
        if let Some((item, action)) = choice {
            match action {
                Click::Pin => self
                    .catalog
                    .home_task(Task::Pin(item.source.clone(), !item.pinned)),
                Click::Move(id) => self.catalog.home_task(Task::Move(id, item.entry.id)),
                Click::Play => self.catalog.home_task(Task::Play(
                    item.source.clone(),
                    item.index.unwrap_or(0),
                    item.index.map(|_| item.entry.id),
                )),
                Click::Open => {
                    let view = if let Collection::Folder(id, path, _) = &item.source {
                        View::folder(*id, path.clone(), path.clone(), self.catalog.recursive)
                    } else {
                        View {
                            title: item.entry.name.clone(),
                            source: item.source.clone(),
                            ..Default::default()
                        }
                    };
                    self.catalog.visit(view);
                }
            }
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn cards_respeitam_espaco_e_cache_em_diferentes_larguras() {
        for width in [352., 648., 740., 1240., 1980.] {
            let size = card_width(width);
            assert!((124. ..=196.).contains(&size));
            assert!(2. * size + 8. <= width);
        }
    }

    #[test]
    fn clique_no_card_separa_abrir_de_tocar() {
        let ctx = Context::default();
        let mut art = Artwork::new(ctx.clone()).unwrap();
        let item = Card {
            entry: spotibee_core::Entry {
                id: 1,
                name: "Lista".into(),
                description: String::new(),
                cover: None,
            },
            source: Collection::Playlist(1),
            shortcut: None,
            pinned: false,
            index: None,
        };
        let mut frame = |events| {
            let mut action = None;
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = card(ui, &mut art, &item, rect(10., 10., 158., 200.), "Teste");
                },
            )
            .drop_without_applying_deltas();
            action
        };
        frame(vec![]);
        for (pos, expected) in [
            (pos2(53., 44.), Click::Open),
            (pos2(139., 139.), Click::Play),
        ] {
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), button(true)]);
            assert_eq!(frame(vec![button(false)]), Some(expected));
        }
    }
}
