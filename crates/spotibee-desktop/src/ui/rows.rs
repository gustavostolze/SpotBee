use super::*;
use spotibee_core::LibraryTrack;

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    None,
    Select(Id, bool),
    Play,
    Toggle,
    Artist(i64),
    Album(i64),
    Enqueue(bool),
    Playlist,
    Rate(Option<u8>),
    Remove,
}

fn stars(value: u8) -> String {
    (f32::from(value) / 20.).to_string().replace('.', ",")
}

fn choices(ui: &mut Ui) -> Option<Action> {
    let mut action = None;
    ui.label("Estrelas");
    for range in [0..=5, 6..=10] {
        ui.horizontal(|ui| {
            for step in range {
                if ui
                    .add_sized([32., 24.], Button::new(stars(step * 10)))
                    .clicked()
                {
                    action = Some(Action::Rate(Some(step * 10)));
                }
            }
        });
    }
    if ui.button("Remover nota").clicked() {
        action = Some(Action::Rate(None));
    }
    if action.is_some() {
        ui.close();
    }
    action
}

pub(super) fn rating(ui: &Ui, id: Id, area: Rect, value: Option<u8>) -> Option<Action> {
    let response = ui
        .interact(area, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Avaliar de 0 a 5 estrelas");
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            true,
            format!(
                "Avaliar · {}",
                value.map_or_else(|| "Sem nota".into(), stars)
            ),
        )
    });
    focus_outline(ui, &response, area);
    if response.hovered() {
        ui.painter().rect_filled(area, 4., BG);
    }
    ui.painter().text(
        area.center(),
        Align2::CENTER_CENTER,
        value.map_or_else(|| "—".to_owned(), stars),
        FontId::proportional(14.),
        if value.is_some() { GOLD } else { MUTED },
    );
    Popup::menu(&response).show(choices).and_then(|r| r.inner)
}

pub(super) fn menu(response: &Response, track: bool, removable: bool) -> Option<Action> {
    let mut action = None;
    response.container_context_menu(|ui| {
        action = options(ui, track, removable, false, false);
    });
    action
}

pub(super) fn options(
    ui: &mut Ui,
    track: bool,
    removable: bool,
    group: bool,
    focus: bool,
) -> Option<Action> {
    let mut action = None;
    for (label, choice) in [
        ("Reproduzir agora", Action::Play),
        ("Tocar a seguir", Action::Enqueue(true)),
        ("Adicionar ao fim da fila", Action::Enqueue(false)),
        (
            if track {
                "Adicionar à playlist ou Favoritas"
            } else {
                "Criar playlist da pasta"
            },
            Action::Playlist,
        ),
        ("Remover desta coleção", Action::Remove),
    ] {
        if (!removable && choice == Action::Remove) || (group && choice == Action::Play) {
            continue;
        }
        let button = ui.button(label);
        if focus && choice == Action::Enqueue(true) {
            button.request_focus();
        }
        if button.clicked() {
            action = Some(choice);
            ui.close();
        }
    }
    if track {
        ui.menu_button("Avaliar", |ui| {
            if let Some(choice) = choices(ui) {
                action = Some(choice);
            }
        });
    }
    action
}

fn link(ui: &Ui, id: Id, area: Rect, value: Option<&str>, color: Color32) -> bool {
    let response = value.map(|_| {
        ui.interact(area, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
    });
    if let Some(r) = &response {
        r.widget_info(|| WidgetInfo::labeled(Role::Link, true, value.unwrap_or_default()));
        focus_outline(ui, r, area);
    }
    let hover = response.as_ref().is_some_and(Response::hovered);
    cell(
        ui,
        area.left(),
        area.right(),
        area.center().y,
        value.unwrap_or("—"),
        14.,
        if hover { GOLD } else { color },
    );
    response.is_some_and(|r| r.clicked())
}

fn indicator(active: Option<PlaybackStatus>, hover: bool) -> Option<Icon> {
    match (active, hover) {
        (Some(PlaybackStatus::Playing), true) => Some(Icon::Pause),
        (_, true) => Some(Icon::Play),
        (Some(PlaybackStatus::Playing), false) => Some(Icon::Bars),
        (Some(PlaybackStatus::Paused), false) => Some(Icon::Pause),
        _ => None,
    }
}

pub(super) fn draw(
    ui: &Ui,
    artwork: &mut Artwork,
    area: Rect,
    item: &LibraryTrack,
    index: usize,
    (selected, layout): (bool, &columns::Layout),
    active: Option<PlaybackStatus>,
) -> Action {
    let x = area.left() + 8.;
    let y = area.center().y;
    let compact = layout.height < 40.;
    let size = if compact { 26. } else { 34. };
    let track = &item.track;
    let id = ui.make_persistent_id(("track", index, track.id, item.occurrence_id));
    let sense = if ui.clip_rect().contains(area.center()) {
        Sense::click()
    } else {
        Sense::CLICK
    };
    let row = ui.interact(area, id, sense);
    row.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            true,
            selected,
            format!(
                "{} · {}",
                track.title,
                track.artist.as_deref().unwrap_or_default()
            ),
        )
    });
    let hover = ui.rect_contains_pointer(area);
    if selected || hover || active.is_some() {
        let fill = match (selected, hover) {
            (true, true) => Color32::from_rgb(69, 72, 84),
            (true, false) => Color32::from_rgb(53, 56, 68),
            (_, true) => LINE,
            _ => Color32::from_rgb(57, 47, 32),
        };
        ui.painter()
            .rect_filled(area.shrink2(vec2(0., 1.)), 6., fill);
    }
    focus_outline(ui, &row, area.shrink(1.));
    let play = ui
        .interact(
            rect(area.left(), area.top(), 48., area.height()),
            id.with("play"),
            Sense::CLICK,
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    play.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            true,
            if active == Some(PlaybackStatus::Playing) {
                "Pausar"
            } else {
                "Reproduzir"
            },
        )
    });
    if let Some(symbol) = indicator(active, hover) {
        if !matches!(symbol, Icon::Bars) {
            ui.painter().circle_filled(
                pos2(x + 12., y),
                13.,
                if active.is_some() || play.hovered() {
                    GOLD
                } else {
                    WHITE
                },
            );
        }
        icon(ui, symbol, rect(x + 2., y - 10., 20., 20.));
    } else {
        label(
            ui,
            x,
            y,
            &(index + 1).to_string(),
            if index >= 99999 { 10. } else { 12. },
            MUTED,
        );
    }
    cover(
        ui,
        artwork,
        item.artwork_cache_path.as_deref(),
        rect(x + 44., y - size / 2., size, size),
    );
    let title = x + size + 56.;
    let end = layout.title_end - 5.;
    cell(
        ui,
        title,
        end,
        if layout.stacked {
            y - if compact { 8. } else { 10. }
        } else {
            y
        },
        &track.title,
        14.,
        if active.is_some() { GOLD } else { WHITE },
    );
    let mut artist_clicked = layout.stacked
        && link(
            ui,
            id.with("artist"),
            rect(title, y, end - title, layout.height / 2. - 1.),
            track.artist.as_deref(),
            MUTED,
        );
    let mut album_clicked = false;
    for &(field, start, width) in &layout.cells {
        use columns::Field::*;
        let area = rect(start, y - 14., width - 3., 28.);
        let value = match field {
            Artist => {
                artist_clicked = link(ui, id.with("artist"), area, track.artist.as_deref(), SUB);
                continue;
            }
            Album => {
                album_clicked = link(ui, id.with("album"), area, track.album.as_deref(), MUTED);
                continue;
            }
            Rating => {
                if let Some(choice) = rating(ui, id.with("rating"), area, item.rating) {
                    return choice;
                }
                continue;
            }
            Added => item.added_local.clone(),
            Duration => Some(clock(track.duration_ms)),
            Year => track.year.map(|v| v.to_string()),
            Genre => item.genre.clone(),
            Format => Some(track.codec.to_uppercase()),
            Bitrate => item.bitrate_kbps.map(|v| format!("{v} kbps")),
            Frequency => item
                .sample_rate
                .map(|v| format!("{} kHz", v as f32 / 1000.)),
            Plays => Some(item.play_count.to_string()),
            Last => item.last_played_local.clone(),
        };
        cell(
            ui,
            start + 3.,
            area.right(),
            y,
            value.as_deref().unwrap_or("—"),
            if matches!(field, Added | Last) {
                12.
            } else {
                14.
            },
            MUTED,
        );
    }
    if let Some(action) = menu(&row, true, item.added_local.is_some()) {
        return action;
    }
    if play.clicked() {
        return if matches!(
            active,
            Some(PlaybackStatus::Playing | PlaybackStatus::Paused)
        ) {
            Action::Toggle
        } else {
            Action::Play
        };
    }
    if artist_clicked && let Some(id) = item.artist_id {
        return Action::Artist(id);
    }
    if album_clicked && let Some(id) = item.album_id {
        return Action::Album(id);
    }
    if row.clicked_by(PointerButton::Primary) {
        return Action::Select(id, row.double_clicked());
    }
    if row.clicked() {
        return Action::Play;
    }
    if row.hovered() {
        row.on_hover_text(track.path.display().to_string());
    }
    Action::None
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn colunas_compactas_preservam_titulo_e_duracao() {
        let t = columns::Table::default();
        assert!(t.layout(96., 768. - RAIL - 48., false).stacked);
        assert!(t.layout(96., 480. - RAIL - 48., false).stacked);
        assert!(!t.layout(228., 1280. - LEFT - RIGHT - 48., false).stacked);
    }

    #[test]
    fn indicadores_da_ocorrencia_e_hover() {
        use PlaybackStatus::*;
        assert!(indicator(None, false).is_none());
        assert!(matches!(indicator(None, true), Some(Icon::Play)));
        assert!(matches!(indicator(Some(Playing), true), Some(Icon::Pause)));
        assert!(matches!(indicator(Some(Playing), false), Some(Icon::Bars)));
        assert!(matches!(indicator(Some(Paused), true), Some(Icon::Play)));
        assert!(matches!(indicator(Some(Paused), false), Some(Icon::Pause)));
    }

    #[test]
    fn cliques_separam_ocorrencias_links_e_controle() {
        let ctx = Context::default();
        let mut art = Artwork::new(ctx.clone()).unwrap();
        let item = LibraryTrack {
            genre: None,
            bitrate_kbps: None,
            sample_rate: None,
            play_count: 0,
            last_played_local: None,
            rating: None,
            occurrence_id: None,
            added_local: None,
            artist_id: Some(5),
            album_id: Some(8),
            artwork_cache_path: None,
            track: spotibee_core::TrackSummary {
                id: 7,
                path: "teste.wav".into(),
                title: "Faixa".into(),
                artist: Some("Artista".into()),
                album: Some("Álbum".into()),
                track_number: None,
                disc_number: 1,
                year: None,
                duration_ms: 5000,
                codec: "wav".into(),
                is_missing: false,
            },
        };
        let mut frame = |time, events| {
            let mut actions = Vec::new();
            ctx.run_ui(
                RawInput {
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    for i in 0..2 {
                        let action = draw(
                            ui,
                            &mut art,
                            rect(0., i as f32 * 50., 800., 50.),
                            &item,
                            i,
                            (false, &columns::Table::default().layout(8., 784., false)),
                            (i == 1).then_some(PlaybackStatus::Playing),
                        );
                        if action != Action::None {
                            actions.push(action);
                        }
                    }
                },
            )
            .drop_without_applying_deltas();
            actions
        };
        frame(0., vec![]);
        let mut click = |time, x, y| {
            let pos = pos2(x, y);
            let event = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(time, vec![Event::PointerMoved(pos), event(true)]);
            frame(time + 0.01, vec![event(false)])
        };
        let first = click(1., 150., 49.);
        let second = click(1.1, 150., 51.);
        assert!(
            matches!((&first[..],&second[..]),([Action::Select(a,false)],[Action::Select(b,_)]) if a!=b)
        );
        let a = click(2., 150., 25.);
        let b = click(2.1, 150., 25.);
        assert!(
            matches!((&a[..],&b[..]),([Action::Select(a,false)],[Action::Select(b,true)]) if a==b)
        );
        assert_eq!(click(3., 365., 25.), [Action::Artist(5)]);
        assert_eq!(click(4., 560., 25.), [Action::Album(8)]);
        assert_eq!(click(5., 20., 25.), [Action::Play]);
        assert_eq!(click(6., 20., 75.), [Action::Toggle]);
        assert!(click(7., 713., 25.).is_empty());
        assert!(Popup::is_any_open(&ctx));
    }
}
