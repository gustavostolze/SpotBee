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
        }
    }
}

pub(super) struct Layout {
    pub cells: Vec<(Field, f32, f32)>,
    pub title_end: f32,
    pub stacked: bool,
    pub height: f32,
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
        ui.checkbox(&mut self.compact, "Linhas compactas");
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
                    );
                    if ui
                        .add_enabled(position > 0, Button::new("Subir"))
                        .on_hover_text("Mover para a esquerda")
                        .clicked()
                    {
                        swap = Some((i, visible[position - 1]));
                    }
                    if ui
                        .add_enabled(position + 1 < visible.len(), Button::new("Descer"))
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
        if ui.button("Restaurar colunas e densidade").clicked() {
            *self = Self::default();
        }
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
            height: if self.compact { 36. } else { 50. },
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
        assert_eq!(l.height, 36.);
        assert!(l.cells.iter().any(|c| c.0 == Year));
        let narrow = t.layout(96., 360., true);
        assert!(narrow.stacked && narrow.title_end >= 284.);
        assert!(narrow.cells.iter().any(|c| c.0 == Duration));
        t.columns[0].field = Genre;
        t.validate();
        assert_eq!(t.layout(0., 740., false).height, 50.);
    }
}
