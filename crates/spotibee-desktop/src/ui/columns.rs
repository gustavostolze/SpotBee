use super::*;
use serde::{Deserialize, Serialize};
use spotibee_core::{Collection, SortKey};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum Field {
    Artist,
    Album,
    Rating,
    Added,
    Duration,
    Year,
    Genre,
    Format,
    Bitrate,
    Frequency,
    Plays,
    Last,
}
use Field::*;

const FIELDS: [(Field, &str, f32, Option<SortKey>); 12] = [
    (Artist, "Artista", 176., Some(SortKey::Artist)),
    (Album, "Álbum", 154., Some(SortKey::Album)),
    (Rating, "Nota", 50., Some(SortKey::Rating)),
    (Added, "Inclusão", 114., Some(SortKey::Added)),
    (Duration, "Duração", 54., Some(SortKey::Duration)),
    (Year, "Ano", 60., Some(SortKey::Year)),
    (Genre, "Gênero", 104., None),
    (Format, "Formato", 78., None),
    (Bitrate, "Bitrate", 80., None),
    (Frequency, "Frequência", 94., None),
    (Plays, "Reproduções", 104., Some(SortKey::Plays)),
    (Last, "Última reprodução", 136., Some(SortKey::LastPlayed)),
];

impl Field {
    pub fn label(self) -> &'static str {
        FIELDS[self as usize].1
    }
    pub fn sort(self) -> Option<SortKey> {
        FIELDS[self as usize].3
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Column {
    field: Field,
    visible: bool,
    width: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Table {
    columns: [Column; 12],
    compact: bool,
    #[serde(default)]
    grid: bool,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            columns: FIELDS.map(|(field, _, width, _)| Column {
                field,
                visible: matches!(field, Artist | Album | Rating | Added | Duration),
                width,
            }),
            compact: false,
            grid: false,
        }
    }
}

pub(super) struct Layout {
    pub cells: Vec<(Field, f32, f32)>,
    pub title_end: f32,
    pub stacked: bool,
    pub height: f32,
    pub across: usize,
    pub grid: bool,
}

pub(super) fn screen(source: &Collection, search: bool) -> &'static str {
    match source.base() {
        Collection::Tracks if search => "search",
        Collection::Artist(_) => "artist",
        Collection::Album(_) => "album",
        Collection::Folder(..) => "folder",
        Collection::Playlist(_) => "playlist",
        Collection::Favorites => "favorites",
        Collection::TopTracks => "plays",
        Collection::RecentlyPlayed => "recent",
        Collection::Rated => "rated",
        _ => "tracks",
    }
}

impl Table {
    pub fn validate(&mut self) {
        for (field, ..) in FIELDS {
            if !self.columns.iter().any(|c| c.field == field) {
                *self = Self::default();
                return;
            }
        }
        for c in &mut self.columns {
            c.width = c.width.clamp(48., 360.);
        }
    }

    pub fn edit(&mut self, ui: &mut Ui, dated: bool) {
        ui.label("Arraste os valores para ajustar a largura.");
        ui.label("O título ocupa o espaço restante.");
        let visible: Vec<_> = self
            .columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| (dated || c.field != Added).then_some(i))
            .collect();
        let mut swap = None;
        ScrollArea::vertical().max_height(290.).show(ui, |ui| {
            for (position, &i) in visible.iter().enumerate() {
                let c = &mut self.columns[i];
                ui.horizontal(|ui| {
                    ui.add_sized([132., 22.], Checkbox::new(&mut c.visible, c.field.label()));
                    ui.add(
                        DragValue::new(&mut c.width)
                            .range(48..=360)
                            .fixed_decimals(0),
                    )
                    .accessible_name(format!("Largura de {}", c.field.label()));
                    if ui
                        .add_enabled(position > 0, Button::new("Subir"))
                        .accessible_name(format!("Subir {}", c.field.label()))
                        .on_hover_text("Mover para a esquerda")
                        .clicked()
                    {
                        swap = Some((i, visible[position - 1]));
                    }
                    if ui
                        .add_enabled(position + 1 < visible.len(), Button::new("Descer"))
                        .accessible_name(format!("Descer {}", c.field.label()))
                        .on_hover_text("Mover para a direita")
                        .clicked()
                    {
                        swap = Some((i, visible[position + 1]));
                    }
                });
            }
        });
        if let Some((a, b)) = swap {
            self.columns.swap(a, b);
        }
        if ui.button("Restaurar colunas").clicked() {
            self.columns = Self::default().columns;
        }
    }

    pub fn modes(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.add_space(((ui.available_width() - 284.) / 2.).max(0.));
            for (label, compact, grid, width) in [
                ("Lista", false, false, 81.),
                ("Compacta", true, false, 110.),
                ("Grade", false, true, 81.),
            ] {
                let active = (self.compact, self.grid) == (compact, grid);
                let color = if active { super::INK } else { super::SUB };
                let fill = if active { super::GOLD } else { super::SEARCH };
                let (area, r) = ui.allocate_exact_size(vec2(width, 31.), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, active, label));
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                let p = ui.painter();
                p.rect_filled(
                    area,
                    6.,
                    if r.hovered() && !active {
                        super::LINE
                    } else {
                        fill
                    },
                );
                super::focus_outline(ui, &r, area);
                let center = area.left_center() + vec2(16., 0.);
                if grid {
                    for x in [-4., 4.] {
                        for y in [-4., 4.] {
                            p.rect_filled(
                                Rect::from_center_size(center + vec2(x, y), Vec2::splat(6.)),
                                1.,
                                color,
                            );
                        }
                    }
                } else {
                    for i in -1..=1 {
                        let c = center + vec2(0., i as f32 * if compact { 3.5 } else { 5. });
                        p.line_segment(
                            [c - vec2(7., 0.), c + vec2(7., 0.)],
                            Stroke::new(if compact { 1.2 } else { 1.8 }, color),
                        );
                    }
                }
                p.text(
                    center + vec2(15., 0.),
                    Align2::LEFT_CENTER,
                    label,
                    super::semibold(12.),
                    color,
                );
                if r.clicked() {
                    self.compact = compact;
                    self.grid = grid;
                    changed = true;
                }
            }
        });
        changed
    }

    pub fn layout(&self, x: f32, width: f32, dated: bool) -> Layout {
        let mut space = width - 188.;
        let mut sizes = [0.; 12];
        // Preserve a duração e a data. Retire as colunas automáticas antes das escolhidas.
        for field in [
            Duration, Added, Year, Genre, Format, Bitrate, Frequency, Plays, Last, Rating, Artist,
            Album,
        ] {
            let Some(c) = self.columns.iter().find(|c| c.field == field && c.visible) else {
                continue;
            };
            if (field == Added && !dated)
                || (matches!(field, Artist | Album) && width < 680.)
                || (field == Rating && width < 420.)
            {
                continue;
            }
            let size = if matches!(field, Artist | Album) && space >= 76. {
                c.width.min(space)
            } else {
                c.width
            };
            if space >= size {
                sizes[field as usize] = size;
                space -= size;
            }
        }
        let title_end = x + 188. + space;
        let mut start = title_end;
        let mut cells = Vec::new();
        for c in &self.columns {
            let w = sizes[c.field as usize];
            if w > 0. {
                cells.push((c.field, start, w));
                start += w;
            }
        }
        Layout {
            cells,
            title_end,
            stacked: sizes[Artist as usize] == 0.
                && self.columns.iter().any(|c| c.field == Artist && c.visible),
            grid: self.grid,
            across: if self.grid {
                ((width + 6.) / 126.).floor().clamp(2., 5.) as usize
            } else {
                1
            },
            height: if self.grid {
                if width < 470. { 148. } else { 176. }
            } else if self.compact {
                if width < 470. { 35. } else { 37. }
            } else {
                50.
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordem_densidade_e_limites() {
        let mut t = Table::default();
        t.columns.swap(0, 1);
        t.columns[5].visible = true;
        t.compact = true;
        let l = t.layout(0., 800., false);
        assert_eq!(l.cells[0].0, Album);
        assert_eq!(l.height, 37.);
        assert!(l.cells.iter().any(|c| c.0 == Year));
        let narrow = t.layout(96., 360., true);
        assert!(narrow.stacked && narrow.title_end >= 284.);
        assert!(narrow.cells.iter().any(|c| c.0 == Duration));
        t.columns[0].field = Genre;
        t.validate();
        assert_eq!(t.layout(0., 740., false).height, 50.);
    }

    #[test]
    fn preferencias_anteriores_preservam_modo_compacto() -> serde_json::Result<()> {
        let mut old = serde_json::to_value(Table::default())?;
        if let Some(fields) = old.as_object_mut() {
            fields.remove("grid");
        }
        old["compact"] = true.into();
        let mut table: Table = serde_json::from_value(old)?;
        table.validate();
        assert_eq!(table.layout(0., 800., false).height, 37.);
        table.grid = true;
        assert_eq!(table.layout(0., 376., false).across, 3);
        Ok(())
    }
}
