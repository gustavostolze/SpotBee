use super::*;
use ViewportCommand as Cmd;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use transport::Action;

#[derive(Clone)]
struct Zoom(std::path::PathBuf, Option<Id>);

pub(super) fn zoom(ui: &Ui, path: Option<&Path>) {
    if let Some(path) = path {
        let focus = ui.memory(|m| m.focused());
        ui.data_mut(|d| d.insert_temp(Id::unique("zoom"), Zoom(path.into(), focus)));
        ui.ctx().request_repaint();
    }
}

pub(super) fn zoom_target(ui: &Ui, path: Option<&Path>, area: Rect) {
    if path.is_none() {
        return;
    }
    let r = ui
        .interact(
            area,
            ui.scope_id()
                .with(("zoom", area.left().to_bits(), area.top().to_bits())),
            Sense::click(),
        )
        .on_hover_text("Ampliar capa")
        .on_hover_cursor(CursorIcon::ZoomIn);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Ampliar capa"));
    focus_outline(ui, &r, area);
    if r.clicked() {
        zoom(ui, path);
    }
}

pub(super) fn zoom_dialog(ui: &Ui, art: &mut Artwork) {
    let id = Id::unique("zoom");
    let Some(Zoom(path, focus)) = ui.data(|d| d.get_temp(id)) else {
        return;
    };
    let size = (ui.max_rect().size().min_elem() - 108.).clamp(64., 500.);
    let out = Modal::new(id)
        .frame(Frame::NONE)
        .backdrop_color(Color32::from_black_alpha(205))
        .show(ui.ctx(), |ui| {
            let (_, area) = ui.allocate_space(vec2(size, size + 40.));
            cover(
                ui,
                art,
                Some(&path),
                rect(area.left(), area.top() + 40., size, size),
            );
            button(
                ui,
                pos2(area.right() - 18., area.top() + 18.),
                "Fechar capa",
                "×",
            )
        });
    if out.inner || out.should_close() {
        ui.data_mut(|d| d.remove::<Zoom>(id));
        if let Some(id) = focus {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    position: Option<Pos2>,
    size: Vec2,
    maximized: bool,
    monitor: Option<Vec2>,
}

impl Geometry {
    fn read(ctx: &Context) -> Self {
        ctx.input(|i| {
            let v = i.viewport();
            Self {
                position: v.outer_rect.map(|r| r.min),
                size: i.content_rect().size(),
                maximized: v.maximized.unwrap_or(false),
                monitor: v.monitor_size,
            }
        })
    }
}

#[derive(Default)]
pub(crate) struct Stage {
    pub(super) active: bool,
    origin_full: bool,
    direct: bool,
    mini: Option<(Geometry, bool)>,
    before_full: Option<Geometry>,
    volume: bool,
    focus: Option<Id>,
    wave: Option<Wave>,
}

struct Wave {
    id: i64,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<[f32; 395]>>,
    peaks: Option<[f32; 395]>,
}

impl Drop for Wave {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn full(ctx: &Context) -> bool {
    ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

impl Stage {
    pub(crate) fn invalidate_wave(&mut self) {
        self.wave = None;
    }

    pub(super) fn enter(&mut self, ctx: &Context, direct: bool) {
        self.active = true;
        self.focus = ctx.memory(|m| m.focused());
        self.origin_full = full(ctx);
        self.direct = direct;
        if direct {
            self.before_full = (!self.origin_full).then(|| Geometry::read(ctx));
            ctx.send_viewport_cmd(Cmd::Fullscreen(true));
        }
        ctx.request_repaint();
    }

    fn pin(&mut self, ctx: &Context) {
        self.volume = false;
        if let Some((saved, fullscreen)) = self.mini.take() {
            let current = Geometry::read(ctx);
            let size = saved
                .size
                .min(current.monitor.unwrap_or(saved.size))
                .max(vec2(480., 480.));
            for cmd in [
                Cmd::WindowLevel(WindowLevel::Normal),
                Cmd::Decorations(true),
                Cmd::Resizable(true),
                Cmd::MinInnerSize(vec2(480., 480.)),
                Cmd::InnerSize(size),
            ] {
                ctx.send_viewport_cmd(cmd);
            }
            if let Some(p) = saved.position
                && current.monitor == saved.monitor
            {
                ctx.send_viewport_cmd(Cmd::OuterPosition(p));
            }
            ctx.send_viewport_cmd(Cmd::Maximized(saved.maximized));
            ctx.send_viewport_cmd(Cmd::Fullscreen(fullscreen));
        } else {
            let fullscreen = full(ctx);
            let saved = if fullscreen {
                self.before_full.unwrap_or_else(|| Geometry::read(ctx))
            } else {
                Geometry::read(ctx)
            };
            self.mini = Some((saved, fullscreen));
            for cmd in [
                Cmd::Fullscreen(false),
                Cmd::Maximized(false),
                Cmd::MinInnerSize(vec2(340., 406.)),
                Cmd::Decorations(false),
                Cmd::InnerSize(vec2(340., 406.)),
                Cmd::Resizable(false),
                Cmd::WindowLevel(WindowLevel::AlwaysOnTop),
            ] {
                ctx.send_viewport_cmd(cmd);
            }
        }
    }

    fn back(&mut self, ctx: &Context) {
        if self.mini.is_some() {
            self.pin(ctx);
            return;
        }
        ctx.send_viewport_cmd(Cmd::Fullscreen(self.origin_full));
        if let Some(id) = self.focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        *self = Self::default();
    }

    fn update(&mut self, ctx: &Context, track: &spotibee_core::TrackSummary) {
        if self.wave.as_ref().is_none_or(|v| v.id != track.id) {
            self.wave = None;
            let cancel = Arc::new(AtomicBool::new(false));
            let worker = cancel.clone();
            let (tx, result) = mpsc::channel();
            let item = track.clone();
            let repaint = ctx.clone();
            if let Err(err) = std::thread::Builder::new()
                .name("spotbee-wave".into())
                .spawn(move || {
                    let data = spotibee_core::LibraryService::waveform(&item, &worker)
                        .inspect_err(|e| tracing::warn!(error=%e,"Forma de onda indisponível"))
                        .ok()
                        .flatten();
                    if tx.send(data).is_ok() {
                        repaint.request_repaint();
                    }
                })
            {
                tracing::warn!(error=%err,"Análise indisponível");
            }
            self.wave = Some(Wave {
                id: track.id,
                cancel,
                result,
                peaks: None,
            });
        }
        if let Some(w) = &mut self.wave
            && let Ok(p) = w.result.try_recv()
        {
            w.peaks = p;
        }
    }
}

fn button(ui: &Ui, p: Pos2, key: &str, text: &str) -> bool {
    let area = Rect::from_center_size(p, Vec2::splat(36.));
    let r = hit(ui, area, key).on_hover_text(key);
    if r.hovered() {
        ui.painter().rect_filled(area, 6., LINE);
    }
    focus_outline(ui, &r, area);
    ui.painter().text(
        p,
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(22.),
        WHITE,
    );
    r.clicked()
}

fn bars(ui: &Ui, area: Rect, vertical: bool, peaks: &[f32; 395], value: f32) {
    let n = if !vertical && area.width() < 480. {
        55
    } else {
        79
    };
    let step = if vertical {
        area.height()
    } else {
        area.width()
    } / n as f32;
    for i in 0..n {
        let peak = peaks[i * 395 / n..(i + 1) * 395 / n]
            .iter()
            .copied()
            .fold(0f32, f32::max);
        let offset = (i as f32 + 0.5) * step;
        let (center, span) = if vertical {
            (
                pos2(area.center().x, area.top() + offset),
                vec2(area.width(), 0.),
            )
        } else {
            (
                pos2(area.left() + offset, area.center().y),
                vec2(0., area.height()),
            )
        };
        let d = span * (peak * 0.48).max(0.005);
        let color = if (i as f32) < value * n as f32 {
            GOLD
        } else {
            Color32::from_rgb(176, 215, 220)
        };
        ui.painter()
            .line_segment([center - d, center + d], Stroke::new(step * 0.48, color));
    }
}

impl App {
    pub(super) fn draw_stage(&mut self, ui: &mut Ui, keyboard: shortcuts::Keyboard) {
        let context = ui.ctx().clone();
        let ctx = &context;
        let Some(track) = self.player.snapshot.current_track.as_ref() else {
            self.stage.back(ctx);
            return;
        };
        let mini = self.stage.mini.is_some();
        let w = ui.max_rect().width();
        let h = ui.max_rect().height();
        let wide = w >= 740. && w > h * 1.15;
        let panel = if wide && !mini { w * 0.638 } else { w };
        let cx = panel * 0.5;
        let y = h - if mini { 33. } else { 46. };
        let size = if mini {
            w.min(h - 66.)
        } else if wide {
            (h * 0.716).min(h - 110.)
        } else {
            (w * 0.78).min(h * 0.58)
        };
        let area = Rect::from_center_size(
            pos2(
                cx,
                if mini {
                    size / 2.
                } else if wide {
                    (h - 100.) / 2.
                } else {
                    h * 0.38
                },
            ),
            Vec2::splat(size),
        );
        let painter = ui.painter();
        if mini {
            if self
                .stage
                .wave
                .as_ref()
                .is_some_and(|wave| wave.id != track.id)
            {
                self.stage.wave = None;
            }
            painter.rect_filled(ui.max_rect(), 0., PANEL);
        } else {
            let mut mesh = Mesh::default();
            for p in [pos2(0., 0.), pos2(w, 0.), pos2(w, h), pos2(0., h)] {
                mesh.colored_vertex(
                    p,
                    if p.y == 0. {
                        Color32::from_rgb(32, 83, 97)
                    } else {
                        Color32::from_rgb(10, 40, 56)
                    },
                );
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(Shape::mesh(mesh));
            self.stage.update(ctx, track);
        }
        let path = self
            .catalog
            .detail
            .as_ref()
            .filter(|d| d.id == track.id)
            .and_then(|d| d.artwork_cache_path.as_deref());
        cover(ui, &mut self.artwork, path, area);
        let art = ui.interact(area, Id::unique("stage_art"), Sense::click_and_drag());
        art.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("Voltar · {}", track.title))
        });
        focus_outline(ui, &art, area);
        if mini && art.drag_started() {
            ctx.send_viewport_cmd(Cmd::StartDrag);
        }
        let dur = self.player.snapshot.duration_ms;
        let pos = self.player.snapshot.position_ms;
        let value = self
            .player
            .seek_preview
            .unwrap_or(pos as f32 / dur.max(1) as f32)
            .clamp(0., 1.);
        if !mini && let Some(peaks) = self.stage.wave.as_ref().and_then(|v| v.peaks.as_ref()) {
            let region = if wide {
                rect(w * 0.69, 0., w * 0.265, h)
            } else {
                rect(
                    w * 0.05,
                    h * 0.71,
                    w * 0.9,
                    (h * 0.29 - 110.).clamp(30., 170.),
                )
            };
            bars(ui, region, wide, peaks, value);
        }
        let sy = if mini { h - 66. } else { y - 43. };
        let margin = if mini { 0. } else { (panel * 0.095).max(55.) };
        let progress = rect(margin, sy - 10., panel - 2. * margin, 20.);
        self.wheel.progress = Some(progress);
        let (r, input) = transport::slider(ui, "seek", progress, value, dur > 0);
        if let Some(v) = input {
            self.player.seek_preview = Some(v);
        }
        if r.clicked() || r.drag_stopped() {
            if let Some(v) = self.player.seek_preview.take() {
                self.player.command(
                    self.player
                        .controller
                        .seek_ms(((v * dur as f32) as u64).min(dur.saturating_sub(1))),
                );
            }
        } else if !r.is_pointer_button_down_on() {
            self.player.seek_preview = None;
        }
        if !mini {
            label(
                ui,
                margin - 40.,
                sy,
                &clock((value * dur as f32) as u64),
                12.,
                SUB,
            );
            label(ui, panel - margin + 9., sy, &clock(dur), 12., SUB);
        }
        let back = button(ui, pos2(25., y), "Voltar", "⌄") || art.clicked();
        let pin = button(
            ui,
            pos2(68., y),
            if mini { "Desafixar" } else { "Fixar no topo" },
            "",
        );
        panels::pin_icon(ui, rect(50., y - 18., 36., 36.), mini);
        let mut action = None;
        for (x, key, ic, a) in [
            (cx - 54., "Anterior", Icon::Previous, Action::Previous),
            (cx + 54., "Próxima", Icon::Next, Action::Next),
        ] {
            if button(ui, pos2(x, y), key, "") {
                action = Some(a);
            }
            icon(ui, ic, rect(x - 12., y - 12., 24., 24.));
        }
        let playing = self.player.snapshot.status == PlaybackStatus::Playing;
        if button(
            ui,
            pos2(cx, y),
            if playing { "Pausar" } else { "Reproduzir" },
            "",
        ) {
            action = Some(Action::Toggle);
        }
        painter.circle_filled(pos2(cx, y), if mini { 17. } else { 21. }, GOLD);
        icon(
            ui,
            if playing { Icon::Pause } else { Icon::Play },
            rect(cx - 12., y - 12., 24., 24.),
        );
        if let Some(a) = action {
            self.perform(a);
        }
        let vx = panel - if mini { 29. } else { 81. };
        let speaker = button(ui, pos2(vx, y), "Volume", "");
        icon(ui, Icon::Volume, rect(vx - 12., y - 12., 24., 24.));
        let volume = rect(vx - 20., y - 153., 40., 124.);
        self.wheel.volume = Some(rect(
            vx - 20.,
            if self.stage.volume { y - 153. } else { y - 20. },
            40.,
            if self.stage.volume { 173. } else { 40. },
        ));
        let esc = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if speaker {
            self.stage.volume = !self.stage.volume;
        }
        if self.stage.volume {
            painter.rect_filled(volume, 16., TILE);
            let mut v = self.player.snapshot.volume;
            let mut child = ui.new_child(UiBuilder::new().max_rect(volume.shrink(10.)));
            if child
                .add(
                    Slider::new(&mut v, 0.0..=1.0)
                        .vertical()
                        .show_value(false)
                        .text(""),
                )
                .accessible_name("Nível de volume")
                .changed()
            {
                self.player.command(self.player.controller.set_volume(v));
            }
            if esc
                || (!speaker
                    && ui.input(|i| {
                        i.pointer.any_click()
                            && !i.pointer.hover_pos().is_some_and(|p| volume.contains(p))
                    }))
            {
                self.stage.volume = false;
                return;
            }
        }
        let f11 = ui.input_mut(|i| {
            let once = i.events.iter().any(|e| {
                matches!(
                    e,
                    Event::Key {
                        key: Key::F11,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            });
            once && i.consume_key(Modifiers::NONE, Key::F11)
        });
        let toggle = !mini && (button(ui, pos2(panel - 26., y), "Alternar tela cheia", "") || f11);
        if !mini {
            transport::fullscreen_icon(ui, rect(panel - 44., y - 18., 36., 36.), full(ctx));
        }
        if pin {
            self.stage.pin(ctx);
        } else if back || (esc && (mini || !full(ctx))) || ((toggle || esc) && self.stage.direct) {
            self.stage.back(ctx);
        } else if toggle || esc {
            let enter = !full(ctx);
            self.stage.before_full = enter.then(|| Geometry::read(ctx));
            ctx.send_viewport_cmd(Cmd::Fullscreen(enter));
        } else {
            self.shortcuts(ui, keyboard);
        }
    }
}
