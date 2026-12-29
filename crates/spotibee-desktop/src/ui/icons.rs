use eframe::egui::*;

use super::{BG, GOLD, MUTED, SUB, WHITE};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Logo,
    Notes,
    Folder,
    Search,
    Time,
    Bars,
    Previous,
    Play,
    Pause,
    Next,
    Volume,
}

// Geometria dos ícones da PoC, desenhada em pontos para acompanhar a escala da janela.
pub(super) fn icon(ui: &Ui, icon: Icon, area: Rect) {
    let painter = ui.painter();
    let scale = area.width() / 24.;
    let p = |x, y| area.min + vec2(x, y) * scale;
    let line = |a, b, color| painter.line_segment([a, b], Stroke::new(1.9 * scale, color));
    let poly = |points, color| painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    let bars = |color| {
        for (x, height) in [(6., 6.), (10., 13.), (14., 9.), (18., 5.)] {
            line(p(x, 12. - height / 2.), p(x, 12. + height / 2.), color);
        }
    };
    match icon {
        Icon::Logo => {
            poly(
                vec![
                    p(12., 1.),
                    p(22., 6.5),
                    p(22., 17.5),
                    p(12., 23.),
                    p(2., 17.5),
                    p(2., 6.5),
                ],
                GOLD,
            );
            bars(BG);
        }
        Icon::Bars => bars(GOLD),
        Icon::Notes => {
            for (x, y) in [(9., 17.), (20., 15.)] {
                painter.circle_stroke(p(x - 3., y), 3. * scale, Stroke::new(1.8 * scale, GOLD));
                line(p(x, y), p(x, y - 12.), GOLD);
            }
            line(p(9., 5.), p(20., 3.), GOLD);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    p(2., 5.),
                    p(9., 5.),
                    p(11., 8.),
                    p(22., 8.),
                    p(22., 20.),
                    p(2., 20.),
                ],
                Stroke::new(1.7 * scale, SUB),
            ));
            line(p(12., 11.), p(12., 17.), SUB);
            line(p(9., 14.), p(15., 14.), SUB);
        }
        Icon::Search => {
            painter.circle_stroke(p(10.5, 10.5), 6.5 * scale, Stroke::new(2. * scale, MUTED));
            line(p(15., 15.), p(21., 21.), MUTED);
        }
        Icon::Time => {
            painter.circle_stroke(p(12., 12.), 9. * scale, Stroke::new(1.7 * scale, MUTED));
            line(p(12., 6.), p(12., 12.), MUTED);
            line(p(12., 12.), p(16., 15.), MUTED);
        }
        Icon::Play => {
            poly(vec![p(7., 4.), p(20., 12.), p(7., 20.)], BG);
        }
        Icon::Pause => {
            for x in [6., 14.] {
                painter.rect_filled(Rect::from_min_max(p(x, 5.), p(x + 4., 19.)), 0., BG);
            }
        }
        Icon::Previous | Icon::Next => {
            let (x, dir) = if matches!(icon, Icon::Next) {
                (18., -1.)
            } else {
                (6., 1.)
            };
            line(p(x, 5.), p(x, 19.), WHITE);
            poly(
                vec![
                    p(x + 13. * dir, 5.),
                    p(x + 2. * dir, 12.),
                    p(x + 13. * dir, 19.),
                ],
                WHITE,
            );
        }
        Icon::Volume => {
            painter.add(Shape::closed_line(
                vec![
                    p(3., 9.),
                    p(7., 9.),
                    p(12., 5.),
                    p(12., 19.),
                    p(7., 15.),
                    p(3., 15.),
                ],
                Stroke::new(1.7 * scale, SUB),
            ));
            for radius in [5., 9.] {
                let arc = (-5..=5)
                    .map(|i| {
                        let a = i as f32 * 0.15;
                        p(12. + radius * a.cos(), 12. + radius * a.sin())
                    })
                    .collect();
                painter.add(Shape::line(arc, Stroke::new(1.7 * scale, SUB)));
            }
        }
    }
}
