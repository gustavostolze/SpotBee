use super::*;

struct Moving(Id, i64);

/// O payload do egui sobrevive à virtualização e é descartado por Esc.
pub(super) fn row(ui: &Ui, group: Id, id: i64, area: Rect, handle: Rect) -> Option<(i64, bool)> {
    let response = ui
        .interact(handle, group.with(id), Sense::drag())
        .on_hover_cursor(CursorIcon::Grab)
        .on_hover_text("Arraste para mover · Esc cancela");
    response.dnd_set_drag_payload(Moving(group, id));
    let moving = DragAndDrop::payload::<Moving>(ui.ctx())?;
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    if moving.0 != group || !area.contains(pos) || !ui.clip_rect().contains(pos) {
        return None;
    }
    let clip = ui.clip_rect();
    let speed = if pos.y < clip.top() + 26. {
        10.
    } else if pos.y > clip.bottom() - 26. {
        -10.
    } else {
        0.
    };
    if speed != 0. {
        ui.scroll_with_delta(vec2(0., speed));
        ui.ctx().request_repaint();
    }
    if moving.1 == id {
        return None;
    }
    ui.painter().rect_stroke(
        area.shrink(1.),
        5.,
        Stroke::new(1., GOLD),
        StrokeKind::Inside,
    );
    let after = pos.y >= area.center().y;
    let y = if after {
        area.bottom() - 2.
    } else {
        area.top() + 2.
    };
    ui.painter()
        .circle_filled(pos2(area.left() + 4., y), 4., GOLD);
    ui.painter().hline(area.x_range(), y, Stroke::new(3., GOLD));
    if ui.input(|i| i.pointer.primary_released()) {
        DragAndDrop::clear_payload(ui.ctx());
        return Some((moving.1, after));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn solta_uma_vez_e_esc_cancela() {
        let ctx = Context::default();
        let frame = |events| {
            let mut result = None;
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    for id in 1..=2 {
                        let area = rect(0., id as f32 * 50., 200., 50.);
                        if let Some(drop) = row(ui, Id::unique("lista"), id, area, area) {
                            result = Some(drop);
                        }
                    }
                },
            )
            .drop_without_applying_deltas();
            result
        };
        frame(vec![]);
        for cancel in [true, false] {
            let pos = pos2(10., 70.);
            let end = pos2(10., 135.);
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), button(pos, true)]);
            frame(vec![Event::PointerMoved(end)]);
            if cancel {
                frame(vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]);
            }
            assert_eq!(
                frame(vec![button(end, false)]),
                (!cancel).then_some((1, true))
            );
        }
    }
}
