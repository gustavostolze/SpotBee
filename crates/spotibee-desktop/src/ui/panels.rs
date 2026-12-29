use super::*;

#[derive(Clone, Copy)]
struct Side {
    open: bool,
    pinned: bool,
    width: f32,
}

impl Side {
    fn new(width: f32, expanded: bool) -> Self {
        Self {
            open: expanded,
            pinned: expanded,
            width,
        }
    }

    fn dismiss(&mut self) {
        if !self.pinned {
            self.open = false;
        }
    }

    fn toggle(&mut self, other: &mut Self) {
        self.open = !self.open;
        if self.open {
            other.dismiss();
        }
    }
}

pub(crate) struct Panels {
    profile: Option<(bool, bool)>,
    left: Side,
    right: Side,
    reserved: bool,
    reduced: bool,
    pub(super) queue: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            profile: None,
            left: Side::new(LEFT, false),
            right: Side::new(RIGHT, false),
            reserved: false,
            reduced: false,
            queue: false,
        }
    }
}

pub(super) struct Layout {
    pub left: f32,
    pub right: f32,
    nav: f32,
    info: f32,
}

impl Panels {
    pub(super) fn toggle_queue(&mut self) {
        self.queue = !self.queue || !self.right.open;
        self.right.open = true;
        self.left.dismiss();
    }

    pub(super) fn right_reserved(&self) -> bool {
        self.reserved
    }

    pub(super) fn layout(&mut self, ui: &Ui, w: f32, h: f32) -> Layout {
        let profile = (w >= 1080., w >= 1280.);
        if self.profile != Some(profile) {
            self.profile = Some(profile);
            self.left = Side::new(self.left.width, profile.0);
            self.right = Side::new(self.right.width, profile.1);
        }
        let ctx = ui.ctx();
        if !shortcuts::overlay_open(ctx) && !ctx.text_edit_focused() {
            let escape = ctx.input(|i| i.key_pressed(Key::Escape));
            let click = ctx
                .input(|i| {
                    i.pointer
                        .primary_clicked()
                        .then(|| i.pointer.interact_pos())
                        .flatten()
                })
                .filter(|p| p.y < h);
            if escape || click.is_some_and(|p| p.x > self.left.width) {
                self.left.dismiss();
            }
            if escape || click.is_some_and(|p| p.x < w - self.right.width) {
                self.right.dismiss();
            }
        }
        let duration = if self.reduced { 0.001 } else { 0.16 };
        let l =
            ctx.animate_bool_with_time(ui.make_persistent_id("nav_open"), self.left.open, duration);
        let r = ctx.animate_bool_with_time(
            ui.make_persistent_id("info_open"),
            self.right.open,
            duration,
        );
        let nav = RAIL + (self.left.width - RAIL) * l;
        let info = self.right.width * r;
        let left = if self.left.pinned && w - self.left.width >= 400. {
            nav
        } else {
            RAIL
        };
        let right = if self.right.pinned && w - left - self.right.width >= 400. {
            info
        } else {
            0.
        };
        self.reserved = right >= 220.;
        Layout {
            left,
            right,
            nav,
            info,
        }
    }
}

fn button(ui: &Ui, area: Rect, key: &str, active: bool) -> Response {
    let r = hit(ui, area, key).on_hover_text(key);
    if r.hovered() || active {
        ui.painter().rect_filled(area, 6., LINE);
    }
    focus_outline(ui, &r, area);
    r
}

fn pin(ui: &Ui, side: &mut Side, area: Rect, key: &str) {
    let r = button(ui, area, key, side.pinned);
    let p = area.center();
    let stroke = Stroke::new(1.8, if side.pinned { GOLD } else { SUB });
    for (a, b) in [
        ((-5., -7.), (5., -7.)),
        ((-3., -7.), (-4., 2.)),
        ((3., -7.), (4., 2.)),
        ((-7., 2.), (7., 2.)),
        ((0., 2.), (0., 9.)),
    ] {
        ui.painter()
            .line_segment([p + vec2(a.0, a.1), p + vec2(b.0, b.1)], stroke);
    }
    if r.clicked() {
        side.pinned = !side.pinned;
    }
}

fn resize(ui: &Ui, side: &mut Side, x: f32, h: f32, right: bool) {
    let r = ui
        .interact(
            rect(x - 4., 0., 8., h),
            ui.make_persistent_id(("resize", right)),
            Sense::drag(),
        )
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let highlight = r.hovered() || r.dragged();
    ui.painter().rect_filled(
        rect(x, 0., if highlight { 2. } else { 1. }, h),
        0.,
        if highlight { GOLD } else { LINE },
    );
    if r.dragged() {
        let delta = r.drag_delta().x;
        side.width = if right {
            (side.width - delta).clamp(252., 400.)
        } else {
            (side.width + delta).clamp(204., 340.)
        };
    }
}

impl App {
    pub(super) fn draw_panels(&mut self, ui: &mut Ui, w: f32, h: f32, layout: Layout) {
        let nav = layout.nav;
        let info = layout.info;
        let area = rect(0., 0., nav, h);
        ui.interact(area, ui.make_persistent_id("nav_bg"), Sense::CLICK);
        let mut panel = ui.new_child(UiBuilder::new().max_rect(area));
        panel.set_clip_rect(area);
        self.nav(&mut panel, h, nav);
        let toggle = rect(18., 73., 36., 36.);
        let left = button(ui, toggle, "Biblioteca", self.panels.left.open);
        left.context_menu(|ui| {
            ui.checkbox(&mut self.panels.reduced, "Reduzir movimento");
        });
        for y in [85., 91., 97.] {
            ui.painter()
                .line_segment([pos2(27., y), pos2(45., y)], Stroke::new(1.8, SUB));
        }
        if left.clicked() {
            self.panels.left.toggle(&mut self.panels.right);
        }
        if nav >= 200. {
            pin(
                ui,
                &mut self.panels.left,
                rect(nav - 46., 73., 36., 36.),
                "Fixar biblioteca",
            );
            resize(ui, &mut self.panels.left, nav, h, false);
        }
        if info > 0. {
            let area = rect(w - info, 0., info, h);
            ui.interact(area, ui.make_persistent_id("info_bg"), Sense::CLICK);
            let mut panel = ui.new_child(UiBuilder::new().max_rect(area));
            panel.set_clip_rect(area);
            if self.panels.queue {
                self.queue_panel(&mut panel, w, h, info.max(252.));
            } else {
                self.now(&panel, w, h, info.max(252.));
            }
            if info >= 240. {
                pin(
                    ui,
                    &mut self.panels.right,
                    rect(w - 87., 22., 36., 36.),
                    "Fixar painel",
                );
                resize(ui, &mut self.panels.right, w - info, h, true);
            }
        }
        let area = rect(w - 48., 22., 36., 36.);
        if button(ui, area, "Painel direito", self.panels.right.open).clicked() {
            self.panels.right.toggle(&mut self.panels.left);
        }
        icon(ui, Icon::Bars, area.shrink(5.));
        if ui.input(|i| i.pointer.any_click()) {
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixa_sem_roubar_espaco_e_fecha_so_o_painel_livre() {
        let mut panels = Panels::default();
        panels.left.toggle(&mut panels.right);
        panels.right.toggle(&mut panels.left);
        assert!(!panels.left.open);
        panels.right.pinned = true;
        panels.left.toggle(&mut panels.right);
        assert!(panels.right.open);
        panels.right.dismiss();
        assert!(panels.right.open);
    }

    #[test]
    fn esc_dispensa_sobreposicao_e_animacao_termina() {
        let ctx = Context::default();
        let mut panels = Panels::default();
        for i in 0..10 {
            let events = if i == 5 {
                vec![Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    physical_key: None,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]
            } else {
                vec![]
            };
            let output = ctx.run_ui(
                RawInput {
                    time: Some(i as f64 * 0.2),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let layout = panels.layout(ui, 768., 1180.);
                    assert_eq!((layout.left, layout.right), (RAIL, 0.));
                    if i == 0 {
                        panels.right.open = true;
                    }
                    if i == 4 {
                        assert_eq!(layout.info, RIGHT);
                    }
                    if i == 9 {
                        assert_eq!(layout.info, 0.);
                    }
                },
            );
            if i == 9 {
                assert!(!ctx.has_requested_repaint());
            }
            output.drop_without_applying_deltas();
        }
    }
}
