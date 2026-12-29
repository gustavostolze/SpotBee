use super::*;
use crate::catalog::View;
use spotibee_core::{Collection, Directory};

impl App {
    pub(super) fn destinations(&mut self, ui: &Ui, left: f32) {
        let area = rect(12., 216., left - 24., 41.);
        let r = hit(ui, area, "Artistas").on_hover_text("Artistas");
        if matches!(
            self.catalog.view.directory,
            Some(Directory::Artists | Directory::Discography(_))
        ) || matches!(self.catalog.view.source, Collection::Artist(_))
        {
            ui.painter()
                .rect_filled(area, 6., Color32::from_rgb(59, 49, 32));
        } else if r.hovered() {
            ui.painter().rect_filled(area, 6., LINE);
        }
        focus_outline(ui, &r, area);
        ui.painter()
            .circle_stroke(pos2(35., 231.), 5., Stroke::new(1.6, SUB));
        ui.painter()
            .line_segment([pos2(27., 242.), pos2(43., 242.)], Stroke::new(2., SUB));
        if left > RAIL {
            label(ui, 59., 236., "Artistas", 15., SUB);
        }
        if r.clicked() {
            self.catalog.visit(View {
                title: "Artistas".into(),
                directory: Some(Directory::Artists),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
        let area = area.translate(vec2(0., 46.));
        let r = hit(ui, area, "Álbuns").on_hover_text("Álbuns");
        if matches!(self.catalog.view.directory, Some(Directory::Albums))
            || matches!(self.catalog.view.source, Collection::Album(_))
        {
            ui.painter()
                .rect_filled(area, 6., Color32::from_rgb(59, 49, 32));
        } else if r.hovered() {
            ui.painter().rect_filled(area, 6., LINE);
        }
        focus_outline(ui, &r, area);
        for radius in [3., 10.] {
            ui.painter()
                .circle_stroke(pos2(35., 282.), radius, Stroke::new(1.6, SUB));
        }
        if left > RAIL {
            label(ui, 59., 282., "Álbuns", 15., SUB);
        }
        if r.clicked() {
            self.catalog.visit(View {
                title: "Álbuns".into(),
                directory: Some(Directory::Albums),
                ..Default::default()
            });
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn directory(&mut self, ui: &mut Ui, x: f32, width: f32, h: f32) {
        let count = self.catalog.count();
        cell(
            ui,
            x,
            x + width - 80.,
            103.,
            &self.catalog.view.title,
            25.,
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
        let output = scroll.show_rows(&mut list, 56., count, |ui, range| {
            self.catalog.visible(range.clone());
            for i in range {
                let (_, area) = ui.allocate_space(vec2(width + 12., 56.));
                let Some(entry) = self.catalog.entry(i) else {
                    continue;
                };
                let r = ui.interact(
                    area,
                    ui.make_persistent_id(("entry", entry.id)),
                    Sense::click(),
                );
                if r.hovered() {
                    ui.painter().rect_filled(area, 6., LINE);
                }
                focus_outline(ui, &r, area);
                let y = area.center().y;
                cover(
                    ui,
                    &mut self.artwork,
                    entry.cover.as_deref(),
                    rect(x, y - 21., 42., 42.),
                );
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
                    target = Some(View {
                        title: entry.name.clone(),
                        source: if matches!(self.catalog.view.directory, Some(Directory::Artists)) {
                            Collection::Artist(entry.id)
                        } else {
                            Collection::Album(entry.id)
                        },
                        ..Default::default()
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
