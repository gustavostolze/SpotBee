mod icons;
mod shortcuts;
mod transport;

use std::path::Path;
use std::time::Duration;

use eframe::egui::*;
use spotibee_core::PlaybackStatus;

use crate::{App, Artwork};
use icons::{Icon, icon};
pub(super) use shortcuts::Wheel;

const BG: Color32 = Color32::from_rgb(20, 21, 25);
const PANEL: Color32 = Color32::from_rgb(26, 27, 32);
const LINE: Color32 = Color32::from_rgb(46, 47, 54);
const GOLD: Color32 = Color32::from_rgb(255, 191, 65);
const WHITE: Color32 = Color32::from_rgb(244, 244, 247);
const MUTED: Color32 = Color32::from_rgb(158, 161, 174);
const SUB: Color32 = Color32::from_rgb(202, 204, 214);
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
    ui.painter().with_clip_rect(clip).text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        text.lines().next().unwrap_or_default(),
        FontId::proportional(size),
        color,
    );
}

fn hit(ui: &Ui, area: Rect, key: &str) -> Response {
    ui.interact(area, ui.make_persistent_id(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn focus_outline(ui: &Ui, response: &Response, area: Rect) {
    if response.has_focus() && response.focused_via() != Some(FocusDirection::None) {
        ui.painter()
            .rect_stroke(area, 7., Stroke::new(2., GOLD), StrokeKind::Inside);
    }
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn cover(ui: &Ui, art: &mut Artwork, path: Option<&Path>, area: Rect) {
    if let Some(texture) = path.and_then(|p| art.texture(ui.ctx(), p, area.width() > 72.)) {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        ui.painter()
            .add(epaint::RectShape::filled(area, 6., WHITE).with_texture(texture, uv));
    } else {
        ui.painter().rect_filled(area, 6., LINE);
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
        let h = ui.max_rect().height() - 96.;
        ui.painter().rect_filled(ui.max_rect(), 0., BG);
        let keyboard = shortcuts::Keyboard::before_widgets(ui.ctx(), self.import.choosing_folder());
        self.nav(ui, h);
        self.now(ui, w, h);
        self.library(ui, w, h);
        self.controls(ui, w, h);
        self.shortcuts(ui, keyboard);
        for x in [LEFT, w - RIGHT] {
            ui.painter().rect_filled(rect(x, 0., 1., h), 0., LINE);
        }
    }

    fn nav(&mut self, ui: &mut Ui, h: f32) {
        ui.painter().rect_filled(rect(0., 0., LEFT, h), 0., PANEL);
        icon(ui, Icon::Logo, rect(21., 23., 34., 34.));
        label(ui, 63., 39., "Spotibee", 25., WHITE);
        label(ui, 24., 104., "BIBLIOTECA", 12., MUTED);
        let music = rect(12., 124., LEFT - 24., 41.);
        ui.painter()
            .rect_filled(music, 8., Color32::from_rgb(59, 49, 32));
        icon(ui, Icon::Notes, rect(24., 133., 23., 23.));
        label(ui, 59., 144., "Músicas", 15., GOLD);
        let response = hit(ui, music, "music");
        focus_outline(ui, &response, music);
        if response.clicked() {
            self.catalog.query.clear();
            self.catalog.refresh(Duration::ZERO);
            ui.ctx().request_repaint();
        }
        let area = music.translate(vec2(0., 46.));
        let busy = self.import.busy();
        if !busy {
            let r = hit(ui, area, "import");
            if r.hovered() {
                ui.painter().rect_filled(area, 8., LINE);
            }
            focus_outline(ui, &r, area);
            if r.clicked() {
                self.import.start(self.config.clone(), ui.ctx().clone());
            }
        }
        icon(ui, Icon::Folder, rect(24., 179., 23., 23.));
        label(
            ui,
            59.,
            190.,
            if busy { "Aguarde…" } else { "Importar pasta" },
            15.,
            SUB,
        );
        if !self.import.status.is_empty() {
            label(ui, 24., 258., "IMPORTAÇÃO", 12., MUTED);
            let color = if self.import.warning {
                Color32::LIGHT_RED
            } else {
                SUB
            };
            let region = rect(24., 278., LEFT - 46., h - 300.);
            let text = ui.painter().layout(
                self.import.status.clone(),
                FontId::proportional(14.),
                color,
                region.width(),
            );
            ui.painter()
                .with_clip_rect(region)
                .galley(region.min, text, color);
            ui.interact(region, ui.scope_id().with("report"), Sense::hover())
                .on_hover_text(&self.import.status);
        }
    }

    fn now(&mut self, ui: &Ui, w: f32, h: f32) {
        let x = w - RIGHT;
        let left = x + 22.;
        ui.painter().rect_filled(rect(x, 0., RIGHT, h), 0., PANEL);
        let snapshot = &self.player.snapshot;
        let caption = match snapshot.status {
            PlaybackStatus::Playing => "Tocando agora",
            PlaybackStatus::Paused => "Em pausa",
            PlaybackStatus::Stopped => "Reprodução",
        };
        label(ui, left, 40., caption, 18., WHITE);
        icon(ui, Icon::Bars, rect(w - 46., 28., 23., 23.));
        let size = (RIGHT - 44.).min(h - 325.).max(80.);
        let detail = self.catalog.detail.as_deref();
        cover(
            ui,
            &mut self.artwork,
            detail.and_then(|d| d.artwork_cache_path.as_deref()),
            rect(x + (RIGHT - size) / 2., 76., size, size),
        );
        let y = 76. + size;
        let Some(track) = &snapshot.current_track else {
            label(ui, left, y + 34., "Nenhuma faixa selecionada", 16., SUB);
            label(
                ui,
                left,
                y + 60.,
                "Clique em uma música para tocar.",
                14.,
                MUTED,
            );
            return;
        };
        cell(ui, left, w - 18., y + 33., &track.title, 19., WHITE);
        cell(
            ui,
            left,
            w - 18.,
            y + 59.,
            track.artist.as_deref().unwrap_or("Artista desconhecido"),
            15.,
            MUTED,
        );
        ui.painter()
            .rect_filled(rect(left, y + 86., RIGHT - 44., 1.), 0., LINE);
        let mut row = y + 116.;
        let mut field = |title: &str, value: &str| {
            if row + 22. < h {
                label(ui, left, row, title, 12., MUTED);
                cell(ui, left, w - 18., row + 22., value, 15., SUB);
                row += 58.;
            }
        };
        field("ÁLBUM", track.album.as_deref().unwrap_or("—"));
        let mut format = track.codec.to_uppercase();
        if let Some(detail) = detail {
            if let Some(rate) = detail.audio.sample_rate {
                format.push_str(&format!("  ·  {} kHz", rate as f32 / 1000.));
            }
            if let Some(bits) = detail.audio.bit_depth {
                format.push_str(&format!("  ·  {bits} bits"));
            }
        }
        field("ÁUDIO", &format);
        if let Some(year) = track.year {
            field("ANO", &year.to_string());
        }
        if let Some(detail) = detail
            && !detail.genres.is_empty()
        {
            field("GÊNERO", &detail.genres.join(", "));
        }
        field(
            "ARQUIVO",
            &track.path.file_name().unwrap_or_default().to_string_lossy(),
        );
    }

    fn library(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let x = LEFT + 24.;
        let width = w - LEFT - RIGHT - 48.;
        let field = rect(x, 22., width, 38.);
        ui.painter()
            .rect_filled(field, 8., Color32::from_rgb(36, 37, 44));
        icon(ui, Icon::Search, rect(x + 12., 31., 20., 20.));
        let response = ui.put(
            field.shrink2(vec2(43., 8.)),
            TextEdit::singleline(&mut self.catalog.query)
                .font(FontId::proportional(15.))
                .hint_text(
                    RichText::new("Buscar músicas, artistas ou álbuns")
                        .color(MUTED)
                        .size(15.),
                )
                .text_color(WHITE)
                .align(Align2::LEFT_CENTER)
                .frame(Frame::NONE)
                .desired_width(width),
        );
        focus_outline(ui, &response, field);
        if response.changed() {
            self.catalog.refresh(Duration::from_millis(100));
            ui.ctx().request_repaint();
        }
        let searching = !self.catalog.query.trim().is_empty();
        label(
            ui,
            x,
            103.,
            if searching { "Resultados" } else { "Músicas" },
            27.,
            WHITE,
        );
        let count = self.catalog.count();
        let count_text = match count {
            0 if self.catalog.loading() => "Consultando…".to_owned(),
            1 => "1 faixa".to_owned(),
            n if n >= 1000 => format!("{}.{:03} faixas", n / 1000, n % 1000),
            n => format!("{n} faixas"),
        };
        ui.painter().text(
            pos2(x + width, 104.),
            Align2::RIGHT_CENTER,
            count_text,
            FontId::proportional(14.),
            MUTED,
        );
        let artist = x + width * 0.433;
        let album = x + width * 0.685;
        for (xx, name) in [
            (x + 6., "#"),
            (x + 44., "TÍTULO"),
            (artist, "ARTISTA"),
            (album, "ÁLBUM"),
        ] {
            label(ui, xx, 149., name, 12., MUTED);
        }
        icon(ui, Icon::Time, rect(x + width - 29., 140., 18., 18.));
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
                let message = if searching {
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
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(&mut list, 50., count, |ui, range| {
            self.catalog.visible(range.clone());
            for index in range {
                let (id, area) = ui.allocate_space(vec2(width + 16., 50.));
                let y = area.center().y;
                let Some(item) = self.catalog.row(index) else {
                    label(ui, x, y, "…", 14., MUTED);
                    continue;
                };
                let track = &item.track;
                let active = self
                    .player
                    .snapshot
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == track.id);
                // show_rows também prepara uma linha fora da área visível.
                let sense = if ui.clip_rect().contains(area.center()) {
                    Sense::click()
                } else {
                    Sense::CLICK
                };
                let r = ui
                    .interact(area, id, sense)
                    .on_hover_cursor(CursorIcon::PointingHand);
                if active || r.hovered() {
                    ui.painter().rect_filled(
                        area.shrink2(vec2(0., 1.)),
                        6.,
                        if active {
                            Color32::from_rgb(57, 47, 32)
                        } else {
                            LINE
                        },
                    );
                }
                focus_outline(ui, &r, area.shrink(1.));
                if active {
                    icon(ui, Icon::Bars, rect(x, y - 10., 20., 20.));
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
                    &mut self.artwork,
                    item.artwork_cache_path.as_deref(),
                    rect(x + 44., y - 17., 34., 34.),
                );
                cell(
                    ui,
                    x + 90.,
                    artist - 7.,
                    y,
                    &track.title,
                    14.,
                    if active { GOLD } else { WHITE },
                );
                cell(
                    ui,
                    artist,
                    album - 7.,
                    y,
                    track.artist.as_deref().unwrap_or("—"),
                    14.,
                    SUB,
                );
                cell(
                    ui,
                    album,
                    x + width - 56.,
                    y,
                    track.album.as_deref().unwrap_or("—"),
                    14.,
                    MUTED,
                );
                ui.painter().text(
                    pos2(x + width - 5., y),
                    Align2::RIGHT_CENTER,
                    clock(track.duration_ms),
                    FontId::proportional(14.),
                    MUTED,
                );
                if r.clicked() {
                    self.player
                        .play(&self.config, &self.catalog, index, track.clone());
                    ui.ctx().request_repaint();
                }
                if r.hovered() {
                    r.on_hover_text(track.path.display().to_string());
                }
            }
        });
    }
}
