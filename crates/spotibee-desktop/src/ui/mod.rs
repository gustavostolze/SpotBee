pub(crate) mod assets;
pub(crate) mod audio;
mod browse;
mod columns;
mod drag;
mod home;
mod icons;
mod panels;
mod smart;
pub(super) use panels::Panels;
mod playlists;
mod queue;
mod rows;
mod shortcuts;
mod sort;
mod stage;
mod transport;
pub(super) use stage::Stage;

use std::path::Path;
use std::time::Duration;

use eframe::egui::*;
use spotibee_core::PlaybackStatus;

use crate::{App, Artwork};
use icons::{Icon, icon};
pub(super) use shortcuts::Wheel;

pub(crate) mod theme;
use theme::*;

const RAIL: f32 = 72.;
const LEFT: f32 = 204.;
const RIGHT: f32 = 288.;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn label(ui: &Ui, x: f32, y: f32, text: &str, size: f32, color: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

fn cell(ui: &Ui, x: f32, end: f32, y: f32, text: &str, size: f32, color: Color32) {
    let clip = rect(x, y - 16., end - x, 32.).intersect(ui.clip_rect());
    if !clip.is_positive() {
        return;
    }
    let font = FontId::proportional(size);
    let mut job = text::LayoutJob::simple_singleline(
        text.lines().next().unwrap_or_default().into(),
        font,
        color,
    );
    job.wrap = text::TextWrapping::truncate_at_width(end - x);
    let painter = ui.painter().with_clip_rect(clip);
    let galley = painter.layout_job(job);
    painter.galley(pos2(x, y - galley.size().y * 0.5), galley, color);
}

fn hit(ui: &Ui, area: Rect, key: &str) -> Response {
    let r = ui
        .interact(area, ui.make_persistent_id(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let name = match key {
        "home" => "Início",
        "music" => "Músicas",
        "import" => "Importar pasta",
        "add_playlist" => "Adicionar à playlist ou Favoritas",
        "edit_playlist" => "Editar playlist",
        "sort_selector" => "Filtros e visualização",
        "discography" => "Discografia",
        "duration" => "Duração",
        "resume_home" => "Retomar reprodução",
        "pin_home" => "Alternar fixação no início",
        "up" => "Pasta superior",
        "children" => "Subpastas",
        "recursive" => "Incluir subpastas",
        _ => key,
    };
    if !matches!(key, "play_pause" | "shuffle" | "repeat" | "queue") {
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    }
    r
}

fn focus_outline(ui: &Ui, response: &Response, area: Rect) {
    if response.has_focus() && response.focused_via() != Some(FocusDirection::None) {
        ui.painter()
            .rect_stroke(area, 7., Stroke::new(2., GOLD), StrokeKind::Inside);
    }
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds < 3600 {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

fn cover(ui: &Ui, art: &mut Artwork, path: Option<&Path>, area: Rect) {
    if let Some(texture) = path.and_then(|p| art.texture(ui.ctx(), p, area.width())) {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        ui.painter()
            .add(epaint::RectShape::filled(area, 6., Color32::WHITE).with_texture(texture, uv));
    } else {
        ui.painter().rect_filled(area, 6., EMPTY);
        let size = (area.width() * 0.5).min(50.);
        icon(
            ui,
            Icon::Notes,
            Rect::from_center_size(area.center(), Vec2::splat(size)),
        );
    }
}

impl App {
    pub(super) fn draw(&mut self, ui: &mut Ui) {
        let w = ui.max_rect().width();
        let h = ui.max_rect().height() - transport::height(w);
        ui.painter().rect_filled(ui.max_rect(), 0., BG);
        let popover = shortcuts::overlay_open(ui.ctx()) || self.import.choosing_folder();
        let editing = ui.ctx().text_edit_focused();
        let keyboard = shortcuts::Keyboard::before_widgets(ui.ctx(), self.import.choosing_folder());
        if !shortcuts::overlay_open(ui.ctx())
            && ui.input_mut(|i| i.focused && i.consume_key(Modifiers::NONE, Key::F5))
        {
            self.import.refresh(self.config.clone(), ui.ctx().clone());
        }
        if self.stage.active {
            self.draw_stage(ui, keyboard);
            return;
        }
        let layout = self.panels.layout(ui, w, h);
        self.library(
            ui,
            layout.left,
            w - layout.right,
            h,
            keyboard.list_key(ui.ctx()),
        );
        self.draw_panels(ui, w, h, layout);
        self.controls(ui, w, h);
        self.playlist_dialog(ui.ctx());
        self.audio_dialog(ui.ctx());
        self.smart_dialog(ui.ctx());
        stage::zoom_dialog(ui, &mut self.artwork);
        self.shortcuts(ui, keyboard);
        if !popover && !editing && !shortcuts::overlay_open(ui.ctx()) {
            shortcuts::fullscreen(ui.ctx());
        }
    }

    fn nav(&mut self, ui: &mut Ui, left: f32, nav: &panels::Navigation) {
        let h = ui.max_rect().height();
        ui.painter().rect_filled(rect(0., 0., left, h), 0., PANEL);
        let expanded = left >= 200.;
        let large = nav.large;
        assets::logo(ui, large, nav.menu.top() < 70.);
        if expanded {
            if !large {
                label(ui, 63., 39., "SpotBee", 21., WHITE);
            }
            label(ui, 59., nav.menu.center().y, "BIBLIOTECA", 11., MUTED);
        }
        let home = nav.home;
        let r = hit(ui, home, "home").on_hover_text("Início");
        focus_outline(ui, &r, home);
        if r.clicked() {
            self.catalog.visit(crate::catalog::View {
                home: true,
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        let music = nav.music;
        let music_active = !self.catalog.view.home
            && self.catalog.view.directory.is_none()
            && self.catalog.view.source == spotibee_core::Collection::Tracks;
        if music_active && !expanded {
            ui.painter().rect_filled(music, 8., CHECKED);
        }
        icon(
            ui,
            Icon::Notes,
            rect(24., music.center().y - 11.5, 23., 23.),
        );
        if expanded {
            label(ui, 59., music.center().y, "Músicas", 14., SUB);
        }
        let response = hit(ui, music, "music").on_hover_text("Músicas");
        focus_outline(ui, &response, music);
        if response.clicked() {
            self.catalog.visit(crate::catalog::View::default());
            ui.ctx().request_repaint();
        }
        let area = nav.import;
        let icon_x = if expanded {
            area.left() + 12.
        } else {
            area.center().x - 12.
        };
        let busy = self.import.busy();
        if !busy {
            let r = hit(ui, area, "import").on_hover_ui(|ui| {
                ui.label("Importar pasta");
                if !self.import.status.is_empty() {
                    ui.label(&self.import.status);
                }
            });
            if r.hovered() {
                ui.painter().rect_filled(area, 8., LINE);
            }
            focus_outline(ui, &r, area);
            if r.clicked() {
                self.import.start(self.config.clone(), ui.ctx().clone());
            }
        }
        icon(
            ui,
            Icon::Folder,
            rect(icon_x, area.center().y - 13., 24., 24.),
        );
        self.destinations(ui, left, nav);
        if expanded {
            label(
                ui,
                icon_x + 34.,
                area.center().y - 1.,
                if busy { "Aguarde…" } else { "Importar pasta" },
                14.,
                SUB,
            );
        }
        if self.import.warning || busy {
            let flag = rect(
                if expanded { left - 31. } else { 51. },
                area.center().y - 13.,
                20.,
                26.,
            );
            label(
                ui,
                flag.left(),
                area.center().y,
                if self.import.warning { "!" } else { "i" },
                14.,
                GOLD,
            );
            let report = ui.interact(flag, ui.make_persistent_id("report"), Sense::hover());
            report.widget_info(|| WidgetInfo::labeled(Role::Label, true, &self.import.status));
            report.on_hover_text(&self.import.status);
        }
        self.playlist_side(ui, left, nav);
    }

    fn now(&mut self, ui: &Ui, w: f32, h: f32, right: f32) {
        let x = w - right;
        let left = x + 22.;
        ui.painter().rect_filled(rect(x, 0., right, h), 0., PANEL);
        let snapshot = &self.player.snapshot;
        let inspecting = self.catalog.inspection.is_some();
        let caption = match snapshot.status {
            _ if inspecting => "Detalhes",
            PlaybackStatus::Playing => "Tocando agora",
            PlaybackStatus::Paused => "Em pausa",
            PlaybackStatus::Stopped => "Reprodução",
        };
        label(ui, left, 40., caption, 17., WHITE);

        let top = if inspecting { 99. } else { 76. };
        let size = (right - 44.).min(h - top - 236.).max(64.);
        if inspecting {
            let area = rect(left, 60., right - 44., 30.);
            let back = hit(ui, area, "Voltar à reprodução");
            label(ui, left, 75., "Voltar à reprodução", 14., GOLD);
            focus_outline(ui, &back, area);
            if back.clicked() {
                self.catalog.inspection = None;
                ui.ctx().request_repaint();
                return;
            }
        }
        let detail = if let Some(target) = &self.catalog.inspection {
            if target.error.is_some() || target.detail.is_none() {
                let msg = target.error.as_deref().unwrap_or("Carregando detalhes…");
                cell(ui, left, w - 12., 125., msg, 13., SUB);
                ui.interact(
                    rect(left, 110., right - 34., 30.),
                    ui.scope_id().with("inspect_state"),
                    Sense::hover(),
                )
                .on_hover_text(msg);
                return;
            }
            target.detail.as_deref()
        } else {
            self.catalog.detail.as_deref()
        };
        cover(
            ui,
            &mut self.artwork,
            detail.and_then(|d| d.artwork_cache_path.as_deref()),
            rect(left, top, size, size),
        );
        stage::zoom_target(
            ui,
            detail.and_then(|d| d.artwork_cache_path.as_deref()),
            rect(left, top, size, size),
        );
        let y = top + size;
        let (id, title, artist, album, codec, year, path) =
            if let Some(d) = detail.filter(|_| inspecting) {
                (
                    d.id,
                    &d.title,
                    d.artists.first().map(|a| a.name.as_str()),
                    d.album.as_deref(),
                    &d.audio.codec,
                    d.year,
                    &d.path,
                )
            } else if let Some(track) = &snapshot.current_track {
                (
                    track.id,
                    &track.title,
                    track.artist.as_deref(),
                    track.album.as_deref(),
                    &track.codec,
                    track.year,
                    &track.path,
                )
            } else {
                cell(
                    ui,
                    left,
                    w - 12.,
                    y + 34.,
                    "Nenhuma faixa selecionada",
                    16.,
                    SUB,
                );
                cell(
                    ui,
                    left,
                    w - 12.,
                    y + 60.,
                    "Use o Play ou dê dois cliques.",
                    14.,
                    MUTED,
                );
                return;
            };
        cell(ui, left, w - 18., y + 32., title, 19., WHITE);
        cell(
            ui,
            left,
            w - 18.,
            y + 59.,
            artist.unwrap_or("Artista desconhecido"),
            14.,
            MUTED,
        );
        label(ui, left, y + 88., "Avaliação", 13., SUB);
        let rating = rows::rating(
            ui,
            ui.make_persistent_id(("panel_rating", id)),
            rect(left + 77., y + 75., 46., 28.),
            detail.and_then(|d| d.rating),
        );
        ui.painter()
            .rect_filled(rect(left, y + 111., right - 44., 1.), 0., LINE);
        let mut row = y + 134.;
        let mut field = |title: &str, value: &str| {
            if row + 22. < h {
                label(ui, left, row, title, 11.5, MUTED);
                cell(ui, left, w - 18., row + 23., value, 14., SUB);
                row += 58.;
            }
        };
        field("ÁLBUM", album.unwrap_or("—"));
        let mut format = codec.to_uppercase();
        if let Some(detail) = detail {
            if let Some(rate) = detail.audio.sample_rate {
                format.push_str(&format!("  ·  {} kHz", rate as f32 / 1000.));
            }
            if let Some(bits) = detail.audio.bit_depth {
                format.push_str(&format!("  ·  {bits} bits"));
            }
        }
        field("ÁUDIO", &format);
        if let Some(year) = year {
            field("ANO", &year.to_string());
        }
        if let Some(detail) = detail
            && !detail.genres.is_empty()
        {
            field("GÊNERO", &detail.genres.join(", "));
        }
        field(
            "ARQUIVO",
            &path.file_name().unwrap_or_default().to_string_lossy(),
        );
        if let Some(rows::Action::Rate(value)) = rating {
            self.catalog.rate(id, value);
        }
    }

    fn batch_action(&mut self, action: rows::Action) {
        use crate::playlists::{QueueAction, Task};
        use spotibee_core::BatchAction;
        let batch = self.catalog.batch();
        let task = match action {
            rows::Action::Playlist => {
                self.catalog.picker(true, None);
                self.catalog.lists.batch = Some(batch);
                return;
            }
            rows::Action::Rate(v) => Task::Apply(batch, BatchAction::Rate(v)),
            rows::Action::Remove => Task::Apply(batch, BatchAction::Remove),
            rows::Action::Play => Task::Queue(batch, QueueAction::Play),
            rows::Action::Enqueue(next) => Task::Queue(batch, QueueAction::Enqueue(next)),
            _ => return,
        };
        self.catalog.playlist(task);
    }

    fn library(&mut self, ui: &mut Ui, left: f32, w: f32, h: f32, key: Option<Key>) {
        let x = left + 24.;
        let width = w - left - 48.;
        for (forward, dx, name, key) in [
            (false, 0., "Voltar", Key::ArrowLeft),
            (true, 36., "Avançar", Key::ArrowRight),
        ] {
            let area = rect(x + dx, 23., 32., 36.);
            let enabled = self.catalog.can_move(forward);
            let dir = if forward { 1. } else { -1. };
            let p = area.center();
            ui.painter().add(Shape::line(
                vec![
                    p + vec2(-3. * dir, -7.),
                    p + vec2(4. * dir, 0.),
                    p + vec2(-3. * dir, 7.),
                ],
                Stroke::new(2., if enabled { WHITE } else { MUTED }),
            ));
            if enabled {
                let r = hit(ui, area, name).on_hover_text(name);
                focus_outline(ui, &r, area);
                if r.clicked()
                    || (!self.import.choosing_folder()
                        && !shortcuts::overlay_open(ui.ctx())
                        && ui.input_mut(|i| i.focused && i.consume_key(Modifiers::ALT, key)))
                {
                    self.catalog.navigate(forward);
                    ui.ctx().request_repaint();
                }
            }
        }
        let field = rect(
            x + 78.,
            22.,
            width
                - 78.
                - if self.panels.right_reserved() {
                    0.
                } else {
                    44.
                },
            38.,
        );
        ui.painter().rect_filled(field, 8., SEARCH);
        icon(ui, Icon::Search, rect(field.left() + 12., 31., 20., 20.));
        let can_search = !self.import.choosing_folder()
            && !shortcuts::overlay_open(ui.ctx())
            && ui.input(|i| i.focused);
        let global = can_search && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::K));
        let local = can_search && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F));
        if global || (local && self.catalog.view.home) {
            self.catalog.visit(crate::catalog::View {
                global: true,
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        if local && !self.catalog.view.global {
            self.catalog.view.local = true;
        }
        let local_only = self.catalog.view.local
            || self.catalog.view.directory.is_some()
            || self.catalog.view.source != spotibee_core::Collection::Tracks;
        let was_empty = self.catalog.view.query.is_empty();
        let response = ui.put(
            field.shrink2(vec2(43., 8.)),
            TextEdit::singleline(&mut self.catalog.view.query)
                .font(FontId::proportional(14.))
                .text_color(WHITE)
                .align(Align2::LEFT_CENTER)
                .frame(Frame::NONE)
                .desired_width(width),
        );
        if self.catalog.view.query.is_empty() && !response.has_focus() {
            let hint = if local_only && !self.catalog.view.global {
                "Filtrar nesta coleção"
            } else if field.width() < 380. {
                "Buscar na biblioteca"
            } else {
                "Buscar músicas, artistas ou álbuns"
            };
            cell(
                ui,
                field.left() + 43.,
                field.right() - 12.,
                field.center().y,
                hint,
                14.,
                HINT,
            );
        }
        let response = response.accessible_name(if local_only {
            "Filtrar coleção"
        } else {
            "Pesquisar na biblioteca"
        });
        if global || local {
            response.request_focus();
        }
        focus_outline(ui, &response, field);
        if response.changed() {
            if self
                .catalog
                .view
                .order
                .is_some_and(|o| o.key == spotibee_core::SortKey::Relevance)
                && !self.catalog.view.query.chars().any(char::is_alphanumeric)
            {
                self.catalog.view.order = None;
            }
            if was_empty && !local_only && !self.catalog.view.global {
                let query = std::mem::take(&mut self.catalog.view.query);
                self.catalog.visit(crate::catalog::View {
                    query,
                    global: true,
                    ..Default::default()
                });
            }
            self.catalog.refresh(Duration::from_millis(100));
            ui.ctx().request_repaint();
        }
        if self.catalog.view.home {
            self.home_screen(ui, x, width, h);
            return;
        }
        self.collection_tools(ui, x, width);
        if self.catalog.view.directory.is_some() {
            self.directory(ui, x, width, h);
            return;
        }
        let searching = !self.catalog.view.query.trim().is_empty();
        if self.catalog.header().is_some() {
            self.playlist_header(ui, x, width);
        } else {
            let title = if !self.catalog.view.title.is_empty() {
                self.catalog.view.title.as_str()
            } else if searching {
                "Resultados"
            } else {
                "Músicas"
            };
            let x = if let spotibee_core::Collection::Artist(id) = self.catalog.view.source
                && ui.max_rect().width() < 1280.
            {
                Self::initials(ui, title, rect(x, 80., 44., 44.), id);
                x + 54.
            } else {
                x
            };
            cell(
                ui,
                x,
                left + width - 90.,
                if self.catalog.view.global { 112. } else { 103. },
                title,
                if width < 440. { 19. } else { 23. },
                WHITE,
            );
        }
        if let spotibee_core::Collection::Artist(id) = self.catalog.view.source {
            let area = rect(x + width - 105., 70., 105., 22.);
            if hit(ui, area, "discography").clicked() {
                self.catalog.visit(crate::catalog::View {
                    title: self.catalog.view.title.clone(),
                    directory: Some(spotibee_core::Directory::Discography(id)),
                    ..Default::default()
                });
                ui.ctx().request_repaint();
                return;
            }
            label(ui, area.left(), area.center().y, "Discografia", 13., GOLD);
        }
        self.pin_collection(ui, x, width);
        let count = self.catalog.count();
        if can_search
            && !ui.ctx().text_edit_focused()
            && !response.lost_focus()
            && !ui.ctx().egui_is_using_pointer()
        {
            if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::A)) {
                self.catalog.select_all();
            } else if self.catalog.view.selection.count() > 0
                && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            {
                self.catalog.clear_selection();
            }
        }
        if can_search
            && !ui.ctx().text_edit_focused()
            && let Some((_, track)) = &self.catalog.view.selected
            && ui.input_mut(|i| i.consume_key(Modifiers::ALT, Key::Enter))
        {
            self.catalog.inspect(track.id);
            self.panels.inspect();
            ui.ctx().request_repaint();
        }
        let total_selected = self.catalog.view.selection.count();
        let count_text = match count {
            _ if total_selected > 0 => format!("{total_selected} de {count}"),
            0 if self.catalog.loading() => "Consultando…".to_owned(),
            1 => "1 faixa".to_owned(),
            n if n >= 1000 => format!("{}.{:03} faixas", n / 1000, n % 1000),
            n => format!("{n} faixas"),
        };
        ui.painter().text(
            pos2(x + width - 10., 103.),
            Align2::RIGHT_CENTER,
            count_text,
            FontId::proportional(13.),
            if total_selected > 0 { GOLD } else { MUTED },
        );
        if total_selected > 0 {
            let button = hit(
                ui,
                rect(x + width - 107., 93., 107., 22.),
                "Ações da seleção",
            )
            .on_hover_text("Ações da seleção");
            let removable = matches!(
                self.catalog.view.source,
                spotibee_core::Collection::Favorites
            ) || self
                .catalog
                .header()
                .is_some_and(|(info, _)| !info.is_smart);
            focus_outline(ui, &button, button.rect);
            let by_key = can_search
                && !ui.ctx().text_edit_focused()
                && ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10));
            if by_key {
                Popup::open_id(ui.ctx(), Popup::default_response_id(&button));
            }
            if let Some(action) = Popup::menu(&button)
                .align(RectAlign::BOTTOM_END)
                .frame(
                    Frame::popup(ui.style())
                        .stroke(Stroke::new(1., LINE))
                        .inner_margin(4.)
                        .corner_radius(6.),
                )
                .show(|ui| {
                    ui.set_min_width(188.);
                    ui.spacing_mut().item_spacing.y = 0.;
                    ui.spacing_mut().interact_size.y = 24.;
                    ui.spacing_mut().button_padding.x = 4.;
                    ui.style_mut().override_font_id = Some(FontId::proportional(12.));
                    rows::options(ui, true, removable, true, by_key)
                })
                .and_then(|r| r.inner)
            {
                self.batch_action(action);
            }
        }
        let view = &self.catalog.view;
        let screen = columns::screen(&view.source, view.global || searching && !view.local);
        let dated = matches!(
            view.source,
            spotibee_core::Collection::Playlist(_) | spotibee_core::Collection::Favorites
        );
        let mut columns = self.panels.table(screen).layout(x, width, dated);
        if matches!(view.source, spotibee_core::Collection::Artist(_)) && !columns.grid && h < 410.
        {
            columns.height = 32.;
            columns.stacked = false;
        }
        let height = columns.height;
        let across = columns.across;
        if self.sort_header(ui, x, screen, &columns) {
            ui.ctx().request_repaint();
            return;
        }
        ui.painter().rect_filled(rect(x, 168., width, 1.), 0., LINE);

        let mut bottom = h;
        if let Some(err) = self
            .player
            .error
            .as_ref()
            .or(self.catalog.error.as_ref())
            .or(self.catalog.warning.as_ref())
        {
            bottom -= 38.;
            cell(ui, x, x + width, bottom + 19., err, 14., Color32::LIGHT_RED);
            ui.interact(
                rect(x, bottom, width, 38.),
                ui.scope_id().with("error"),
                Sense::hover(),
            )
            .on_hover_text(err);
        }
        if count == 0 {
            if !self.catalog.loading() && self.catalog.error.is_none() {
                let message = if self.catalog.view.facets != Default::default() {
                    "Nenhum resultado. Revise os filtros."
                } else if searching {
                    "Nenhuma faixa encontrada."
                } else if self.import.busy() {
                    "Aguardando a importação…"
                } else {
                    "Use “Importar pasta” para adicionar músicas."
                };
                label(ui, x, 206., message, 15., MUTED);
            }
            return;
        }
        let body = rect(x - 8., 170., width + 23., bottom - 170.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.set_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("tracks")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.catalog.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(self.catalog.view.scroll);
        }
        let mut reveal = None;
        if let Some(key) = key {
            let selected = self.catalog.view.selected.as_ref();
            if key == Key::Enter {
                if let Some((index, track)) = selected {
                    self.player
                        .play(&self.config, &self.catalog, *index, track.clone());
                }
            } else {
                let index = selected.map_or(0, |(i, _)| {
                    if key == Key::ArrowUp {
                        i.saturating_sub(across)
                    } else {
                        (i + across).min(count - 1)
                    }
                });
                if let Some(row) = self.catalog.row(index) {
                    self.catalog
                        .select(index, row.track.clone(), ui.input(|i| i.modifiers));
                    reveal = Some(index);
                } else {
                    scroll = scroll.vertical_scroll_offset((index / across) as f32 * height);
                }
            }
        }
        let mut target = None;
        let track_rows = count.div_ceil(across);
        let cols = if h > 900. && width < 780. { 2 } else { 4 };
        let max_side = if ui.max_rect().width() < 1000. && h < 700. {
            125.
        } else {
            236.
        };
        let side = ((width + 12.) / cols as f32 - 12.).min(max_side);
        let extra = if self.catalog.albums().is_empty() {
            0
        } else {
            ((44. + (side + 44.) * self.catalog.albums().len().div_ceil(cols) as f32) / height)
                .ceil() as usize
        };
        let output = scroll.show_rows(&mut list, height, track_rows + extra, |ui, range| {
            self.catalog
                .visible((range.start * across).min(count)..(range.end * across).min(count));
            if range.end > track_rows {
                let y = ui.cursor().top() + (track_rows as f32 - range.start as f32) * height;
                label(ui, x, y + 22., "Álbuns", 18., WHITE);
                for (i, album) in self.catalog.albums().iter().enumerate() {
                    let area = rect(
                        x + (i % cols) as f32 * (width + 12.) / cols as f32,
                        y + 44. + (i / cols) as f32 * (side + 44.),
                        side,
                        side + 36.,
                    );
                    let img = Rect::from_min_size(area.min, Vec2::splat(side));
                    let r = ui
                        .interact(
                            area,
                            ui.make_persistent_id(("album", album.id)),
                            Sense::click(),
                        )
                        .on_hover_text(&album.description);
                    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &album.name));
                    focus_outline(ui, &r, area);
                    cover(ui, &mut self.artwork, album.cover.as_deref(), img);
                    stage::zoom_target(ui, album.cover.as_deref(), img);
                    cell(
                        ui,
                        area.left(),
                        area.right(),
                        img.bottom() + 14.,
                        &album.name,
                        13.,
                        WHITE,
                    );
                    if side > 105. {
                        let artist = album
                            .description
                            .split_once(" · ")
                            .map_or(album.description.as_str(), |(_, artist)| artist);
                        cell(
                            ui,
                            area.left(),
                            area.right(),
                            img.bottom() + 30.,
                            artist,
                            12.,
                            MUTED,
                        );
                    }
                    if r.clicked() {
                        target = Some((
                            spotibee_core::Collection::Album(album.id),
                            Some(album.name.clone()),
                        ));
                    }
                }
            }
            if let Some(index) = reveal {
                let y = ui.cursor().top() + ((index / across) as f32 - range.start as f32) * height;
                ui.scroll_to_rect(rect(x, y, width, height), None);
            }
            let mut row_area = Rect::NOTHING;
            for index in range.start * across..(range.end * across).min(count) {
                let col = index % across;
                if col == 0 {
                    row_area = ui.allocate_space(vec2(width + 16., height)).1;
                }
                let area = if columns.grid {
                    let stride = (width + 6.) / across as f32;
                    rect(
                        x + col as f32 * stride,
                        row_area.top(),
                        stride - 6.,
                        height - 7.,
                    )
                } else {
                    row_area
                };
                let Some(item) = self.catalog.row(index) else {
                    label(ui, x, area.center().y, "…", 14., MUTED);
                    continue;
                };
                let selected = self.catalog.view.selection.contains(index)
                    || self
                        .catalog
                        .view
                        .selected
                        .as_ref()
                        .is_some_and(|(i, t)| *i == index && t.id == item.track.id);
                let active = self
                    .player
                    .snapshot
                    .current_track
                    .as_ref()
                    .is_some_and(|t| {
                        t.id == item.track.id
                            && (item.occurrence_id.is_none()
                                || item.occurrence_id == self.player.snapshot.occurrence_id)
                    })
                    .then_some(self.player.snapshot.status);
                let action = if columns.grid {
                    rows::tile(ui, &mut self.artwork, area, item, index, selected, active)
                } else {
                    rows::draw(
                        ui,
                        &mut self.artwork,
                        area,
                        item,
                        index,
                        (selected, &columns),
                        active,
                    )
                };
                if !columns.grid
                    && let spotibee_core::Collection::Playlist(list) = self.catalog.view.source
                    && self.catalog.view.order.is_none()
                    && let Some(id) = item.occurrence_id
                    && let Some((from, after)) = drag::row(
                        ui,
                        Id::unique(("playlist", list)),
                        id,
                        area,
                        rect(area.left() + 52., area.top(), 34., area.height()),
                    )
                {
                    self.catalog
                        .playlist(crate::playlists::Task::Move(list, from, id, after));
                    break;
                }
                if !columns.grid
                    && matches!(
                        self.catalog.view.source,
                        spotibee_core::Collection::Album(_)
                    )
                    && !ui.rect_contains_pointer(area)
                    && active.is_none()
                {
                    let y = area.center().y;
                    let text = format!(
                        "D{} · {}",
                        item.track.disc_number,
                        item.track
                            .track_number
                            .map_or_else(|| "–".into(), |n| n.to_string())
                    );
                    cell(ui, x, x + 43., y + 13., &text, 9., MUTED);
                }
                if !selected
                    && ui.rect_contains_pointer(area)
                    && ui.input(|i| i.pointer.secondary_clicked())
                {
                    self.catalog
                        .select(index, item.track.clone(), Modifiers::NONE);
                    ui.ctx().request_repaint();
                    continue;
                }
                if selected
                    && total_selected > 1
                    && matches!(
                        action,
                        rows::Action::Play
                            | rows::Action::Enqueue(_)
                            | rows::Action::Remove
                            | rows::Action::Rate(_)
                            | rows::Action::Playlist
                    )
                {
                    self.batch_action(action);
                    break;
                }
                match action {
                    rows::Action::Select(id, double) => {
                        let modifiers = ui.input(|i| i.modifiers);
                        let play =
                            !modifiers.any() && double && self.catalog.last_click == Some(id);
                        let track = item.track.clone();
                        if play {
                            self.player
                                .play(&self.config, &self.catalog, index, track.clone());
                        }
                        self.catalog.select(index, track, modifiers);
                        self.catalog.last_click = (!play && !modifiers.any()).then_some(id);
                        ui.ctx().request_repaint();
                    }
                    rows::Action::Zoom => stage::zoom(ui, item.artwork_cache_path.as_deref()),
                    rows::Action::Inspect => {
                        self.catalog.inspect(item.track.id);
                        self.panels.inspect();
                        ui.ctx().request_repaint();
                    }
                    rows::Action::Play => {
                        self.player
                            .play(&self.config, &self.catalog, index, item.track.clone())
                    }
                    rows::Action::Enqueue(next) => {
                        let result = if self.player.snapshot.queue_len == 0 {
                            self.player
                                .controller
                                .stage_track(self.config.clone(), item.track.clone())
                        } else {
                            self.player.controller.enqueue(item.track.id, next)
                        };
                        self.player.command(result);
                    }
                    rows::Action::Remove => {
                        let task = match (self.catalog.view.source.clone(), item.occurrence_id) {
                            (spotibee_core::Collection::Playlist(id), Some(key)) => {
                                crate::playlists::Task::Remove(id, key)
                            }
                            (spotibee_core::Collection::Favorites, _) => {
                                crate::playlists::Task::Favorite(item.track.id, false)
                            }
                            _ => continue,
                        };
                        self.catalog.playlist(task);
                    }
                    rows::Action::Rate(value) => self.catalog.rate(item.track.id, value),
                    rows::Action::Playlist => self.catalog.picker(true, Some(item.track.id)),
                    rows::Action::Toggle => self.perform(transport::Action::Toggle),
                    rows::Action::None => continue,
                    rows::Action::Artist(id) => {
                        target = Some((
                            spotibee_core::Collection::Artist(id),
                            item.track.artist.clone(),
                        ))
                    }
                    rows::Action::Album(id) => {
                        target = Some((
                            spotibee_core::Collection::Album(id),
                            item.track.album.clone(),
                        ))
                    }
                }
                if !matches!(action, rows::Action::Select(..)) {
                    self.catalog.last_click = None;
                }
            }
        });
        self.catalog.view.scroll = output.state.clamped_offset().y;
        if let Some((source, title)) = target {
            self.catalog.visit(crate::catalog::View {
                source,
                title: title.unwrap_or_default(),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
    }
}
