#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use eframe::egui::*;
use spotibee_demo::{art::*, *};

const BG: Color32 = Color32::from_rgb(20, 21, 25);
const PANEL: Color32 = Color32::from_rgb(26, 27, 32);
const LINE: Color32 = Color32::from_rgb(46, 47, 54);
const GOLD: Color32 = Color32::from_rgb(255, 191, 65);
const WHITE: Color32 = Color32::from_rgb(244, 244, 247);
const MUTED: Color32 = Color32::from_rgb(158, 161, 174);
const SUB: Color32 = Color32::from_rgb(202, 204, 214);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1280., 800.])
            .with_min_inner_size([1050., 680.]),
        ..Default::default()
    };
    eframe::run_native(
        "Spotibee · egui",
        options,
        Box::new(|cc| {
            let textures = assets()
                .map_err(|e| std::io::Error::other(e.to_string()))?
                .into_iter()
                .enumerate()
                .map(|(i, bitmap)| {
                    let size = bitmap.width() as usize;
                    cc.egui_ctx.load_texture(
                        format!("art-{i}"),
                        ColorImage::from_rgba_premultiplied([size, size], bitmap.data()),
                        TextureOptions::LINEAR,
                    )
                })
                .collect();
            Ok(Box::new(App {
                textures,
                demo: Demo::new().map_err(|e| std::io::Error::other(e.to_string()))?,
                left: 204.,
                right: 288.,
                query: String::new(),
                reset: false,
                offset: None,
            }))
        }),
    )
}

struct App {
    textures: Vec<TextureHandle>,
    demo: Demo,
    query: String,
    left: f32,
    right: f32,
    reset: bool,
    offset: Option<f32>,
}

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
fn hit(ui: &Ui, area: Rect, key: &str) -> Response {
    ui.interact(area, ui.make_persistent_id(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}
fn slider(ui: &Ui, key: &str, area: Rect, value: f32) -> Option<f32> {
    let r = ui
        .interact(area, ui.make_persistent_id(key), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let y = area.center().y;
    let width = area.width() * value;
    ui.painter()
        .rect_filled(rect(area.left(), y - 2., area.width(), 4.), 2., LINE);
    ui.painter()
        .rect_filled(rect(area.left(), y - 2., width, 4.), 2., GOLD);
    ui.painter()
        .circle_filled(pos2(area.left() + width, y), 5., GOLD);
    r.interact_pointer_pos()
        .map(|p| (p.x - area.left()) / area.width())
}

impl App {
    fn image(&self, ui: &Ui, index: usize, x: f32, y: f32, size: f32) {
        let area = rect(x, y, size, size);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        ui.painter().add(
            epaint::RectShape::filled(area, if index < COVERS { 6. } else { 0. }, Color32::WHITE)
                .with_texture(self.textures[index].id(), uv),
        );
    }

    fn nav(&mut self, ui: &Ui, h: f32) {
        ui.painter()
            .rect_filled(rect(0., 0., self.left, h), 0., PANEL);
        self.image(ui, LOGO, 21., 23., 34.);
        label(ui, 63., 39., "Spotibee", 25., WHITE);
        label(ui, 24., 104., "BIBLIOTECA", 12., MUTED);
        label(ui, 24., 255., "PLAYLISTS", 12., MUTED);
        for (i, name) in NAV.iter().enumerate() {
            let y = if i < 2 {
                124. + i as f32 * 45.
            } else {
                275. + (i - 2) as f32 * 48.
            };
            let area = rect(12., y, self.left - 24., 41.);
            let r = hit(ui, area, name);
            let active = self.demo.section == i;
            if active || r.hovered() {
                ui.painter().rect_filled(
                    area,
                    8.,
                    if active {
                        Color32::from_rgb(59, 49, 32)
                    } else {
                        LINE
                    },
                );
            }
            self.image(ui, [NOTES, HEART, 3, 6, 5][i], 24., y + 9., 23.);
            label(ui, 59., y + 20., name, 15., if active { GOLD } else { SUB });
            if r.clicked() {
                self.query.clear();
                self.demo.filter(i, "");
                self.reset = true;
            }
        }
        label(ui, 24., h - 47., "Spotibee  /  egui", 14., SUB);
        label(ui, 24., h - 25., "Áudio de teste silencioso", 12., MUTED);
    }

    fn now(&mut self, ui: &Ui, w: f32, h: f32) {
        let x = w - self.right;
        let s = song(self.demo.current);
        ui.painter()
            .rect_filled(rect(x, 0., self.right, h), 0., PANEL);
        label(ui, x + 22., 40., "Tocando agora", 18., WHITE);
        self.image(ui, BARS, w - 46., 28., 23.);
        let size = (self.right - 44.).min(h - 360.);
        self.image(ui, s.cover, x + (self.right - size) / 2., 76., size);
        let y = 76. + size;
        ui.painter()
            .with_clip_rect(rect(x + 22., y + 17., self.right - 80., 32.))
            .text(
                pos2(x + 22., y + 33.),
                Align2::LEFT_CENTER,
                &s.title,
                FontId::proportional(19.),
                WHITE,
            );
        label(ui, x + 22., y + 59., s.artist, 15., MUTED);
        let heart = hit(ui, rect(w - 56., y + 20., 38., 38.), "favorite");
        self.image(
            ui,
            if self.demo.favorite() { LIKED } else { HEART },
            w - 48.,
            y + 28.,
            22.,
        );
        if heart.clicked() {
            self.demo.act(Action::Favorite);
        }
        ui.painter()
            .rect_filled(rect(x + 22., y + 86., self.right - 44., 1.), 0., LINE);
        label(ui, x + 22., y + 115., "A seguir", 17., WHITE);
        self.image(ui, LIST, w - 46., y + 103., 22.);
        for n in 1..=4 {
            let yy = y + 136. + (n - 1) as f32 * 56.;
            if yy + 48. > h {
                break;
            }
            let item = song(self.demo.upcoming(n));
            let area = rect(x + 14., yy, self.right - 28., 50.);
            let r = hit(ui, area, &format!("queue{n}"));
            if r.hovered() {
                ui.painter().rect_filled(area, 6., LINE);
            }
            self.image(ui, item.cover, x + 22., yy + 5., 40.);
            ui.painter()
                .with_clip_rect(rect(x + 73., yy, self.right - 134., 29.))
                .text(
                    pos2(x + 73., yy + 15.),
                    Align2::LEFT_CENTER,
                    &item.title,
                    FontId::proportional(14.),
                    WHITE,
                );
            label(ui, x + 73., yy + 35., item.artist, 13., MUTED);
            label(ui, w - 54., yy + 25., &clock(item.seconds), 13., MUTED);
            if r.clicked() {
                self.demo.act(Action::Upcoming(n));
            }
        }
    }

    fn library(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let x = self.left + 24.;
        let width = w - self.left - self.right - 48.;
        let field = rect(x, 22., width, 38.);
        ui.painter()
            .rect_filled(field, 8., Color32::from_rgb(36, 37, 44));
        self.image(ui, SEARCH, x + 12., 31., 20.);
        let response = ui.put(
            field.shrink2(vec2(43., 8.)),
            TextEdit::singleline(&mut self.query)
                .font(FontId::proportional(15.))
                .hint_text(
                    RichText::new("Buscar músicas, artistas ou álbuns")
                        .color(MUTED)
                        .size(15.),
                )
                .align(Align2::LEFT_CENTER)
                .frame(Frame::NONE)
                .desired_width(width),
        );
        if response.changed() {
            self.demo.filter(self.demo.section, &self.query);
            self.reset = true;
        }
        label(ui, x, 103., NAV[self.demo.section], 27., WHITE);
        let count = self.demo.view.count();
        let num = if count >= 1000 {
            format!("{}.{:03}", count / 1000, count % 1000)
        } else {
            count.to_string()
        };
        let count_text = format!("{num} faixas");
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
        self.image(ui, TIME, x + width - 29., 140., 18.);
        ui.painter().rect_filled(rect(x, 168., width, 1.), 0., LINE);
        if count == 0 {
            label(ui, x, 206., "Nenhuma faixa encontrada.", 15., MUTED);
            return;
        }
        let body = rect(x - 8., 170., width + 23., h - 170.);
        let mut list = ui.new_child(UiBuilder::new().max_rect(body));
        list.set_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("tracks")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reset) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        if let Some(offset) = self.offset {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        scroll.show_rows(&mut list, 50., count, |ui, range| {
            for row in range {
                let Some(id) = self.demo.view.id(row) else {
                    continue;
                };
                let s = song(id);
                let (area, r) = ui.allocate_exact_size(vec2(width + 16., 50.), Sense::click());
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                let y = area.center().y;
                let active = id == self.demo.current;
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
                if active {
                    self.image(ui, BARS, x, y - 10., 20.);
                } else {
                    label(
                        ui,
                        x,
                        y,
                        &(row + 1).to_string(),
                        if row >= 99999 { 10. } else { 12. },
                        MUTED,
                    );
                }
                self.image(ui, s.cover, x + 44., y - 17., 34.);
                for (xx, end, txt, color) in [
                    (
                        x + 90.,
                        artist,
                        &s.title[..],
                        if active { GOLD } else { WHITE },
                    ),
                    (artist, album, s.artist, SUB),
                    (album, x + width - 42., s.album, MUTED),
                ] {
                    ui.painter()
                        .with_clip_rect(
                            rect(xx, y - 20., end - xx - 7., 40.).intersect(ui.clip_rect()),
                        )
                        .text(
                            pos2(xx, y),
                            Align2::LEFT_CENTER,
                            txt,
                            FontId::proportional(14.),
                            color,
                        );
                }
                label(ui, x + width - 36., y, &clock(s.seconds), 14., MUTED);
                if r.clicked() {
                    self.demo.act(Action::Select(row));
                }
            }
        });
    }

    fn controls(&mut self, ui: &Ui, w: f32, y: f32) {
        let s = song(self.demo.current);
        let cx = w / 2.;
        ui.painter()
            .rect_filled(rect(0., y, w, 96.), 0., Color32::from_rgb(30, 31, 37));
        ui.painter().rect_filled(rect(0., y, w, 1.), 0., LINE);
        self.image(ui, s.cover, 24., y + 18., 60.);
        ui.painter()
            .with_clip_rect(rect(99., y + 20., w * 0.305 - 133., 34.))
            .text(
                pos2(99., y + 37.),
                Align2::LEFT_CENTER,
                &s.title,
                FontId::proportional(16.),
                WHITE,
            );
        label(ui, 99., y + 59., s.artist, 14., MUTED);
        for (i, action) in [Action::Previous, Action::Play, Action::Next]
            .into_iter()
            .enumerate()
        {
            let center = pos2(cx + (i as f32 - 1.) * 62., y + 32.);
            let r = hit(
                ui,
                Rect::from_center_size(center, Vec2::splat(42.)),
                &format!("transport{i}"),
            );
            if i == 1 || r.hovered() {
                ui.painter()
                    .circle_filled(center, 21., if i == 1 { GOLD } else { LINE });
            }
            let icon = [PREV, if self.demo.playing { PAUSE } else { PLAY }, NEXT][i];
            self.image(ui, icon, center.x - 12., center.y - 12., 24.);
            if r.clicked() {
                self.demo.act(action);
            }
        }
        let span = w * 0.195;
        label(
            ui,
            cx - span - 45.,
            y + 72.,
            &clock(self.demo.elapsed),
            13.,
            SUB,
        );
        label(ui, cx + span + 16., y + 72., &clock(s.seconds), 13., SUB);
        if let Some(v) = slider(
            ui,
            "seek",
            rect(cx - span, y + 60., 2. * span, 24.),
            self.demo.elapsed as f32 / s.seconds as f32,
        ) {
            self.demo.act(Action::Seek(v));
        }
        self.image(ui, VOLUME, w - 187., y + 36., 24.);
        if let Some(v) = slider(
            ui,
            "volume",
            rect(w - 150., y + 36., 120., 24.),
            self.demo.volume,
        ) {
            self.demo.act(Action::Volume(v));
        }
        if !self.demo.error.is_empty() {
            label(ui, 16., y - 16., &self.demo.error, 13., Color32::LIGHT_RED);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let w = ui.max_rect().width();
        let h = ui.max_rect().height() - 96.;
        ui.painter().rect_filled(ui.max_rect(), 0., BG);
        match self.demo.step() {
            Step::Scroll(offset) => {
                self.offset = Some(offset);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
            }
            Step::Finish => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
            _ => (),
        }
        self.demo.tick();
        self.nav(ui, h);
        self.now(ui, w, h);
        self.library(ui, w, h);
        self.controls(ui, w, h);
        for (i, x) in [self.left, w - self.right].into_iter().enumerate() {
            let r = ui
                .interact(
                    rect(x - 4., 0., 8., h),
                    ui.make_persistent_id(("grip", i)),
                    Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            ui.painter().rect_filled(
                rect(x, 0., 1., h),
                0.,
                if r.hovered() { GOLD } else { LINE },
            );
            if r.dragged() {
                if i == 0 {
                    self.left = (self.left + r.drag_delta().x).clamp(182., 242.);
                } else {
                    self.right = (self.right - r.drag_delta().x).clamp(258., 330.);
                }
            }
        }
        if self.demo.playing || self.demo.benchmark.is_some() {
            ui.ctx().request_repaint_after(TICK);
        }
    }
}
