use spotibee_core::{Directory, Entry, LibraryService, Result};

use spotibee_core::{Batch, BatchAction, Destination, TrackSummary};

pub enum Task {
    Apply(Box<Batch>, BatchAction),
    Enqueue(Box<Batch>, bool),
    Edit(i64, String, String, spotibee_core::CoverEdit),
    ChooseCover(i64),
    Folder(String, spotibee_core::Collection, String),
    Move(i64, i64, i64, bool),
    Remove(i64, i64),
    List(String, usize, Option<i64>),
    Create(String, Option<i64>),
    Append(i64, i64, bool),
    Favorite(i64, bool),
}

pub enum Update {
    Queue(Box<(Batch, TrackSummary, bool)>),
    Applied,
    Chosen(i64, Option<Vec<u8>>),
    Page {
        query: String,
        offset: usize,
        total: usize,
        entries: Vec<Entry>,
        track: Option<i64>,
        favorite: bool,
    },
    Confirm(i64, i64),
    Saved,
}

impl Task {
    pub fn run(self, library: &LibraryService) -> Result<Update> {
        match self {
            Self::Apply(batch, action) => {
                library.apply_batch(&batch, action)?;
                return Ok(Update::Applied);
            }
            Self::Enqueue(batch, next) => {
                let index = batch.selection.first().ok_or_else(|| {
                    spotibee_core::SpotibeeError::InvalidInput("Seleção vazia".into())
                })?;
                let rows = if batch.source == spotibee_core::Collection::Tracks {
                    library.track_page(&batch.query, 1, index)?
                } else {
                    library
                        .collection_page(&batch.source, &batch.query, 1, index)?
                        .1
                };
                let first = rows.into_iter().next().ok_or_else(|| {
                    spotibee_core::SpotibeeError::NotFound("Seleção alterada".into())
                })?;
                return Ok(Update::Queue(Box::new((*batch, first.track, next))));
            }
            Self::Edit(id, name, description, cover) => {
                library.edit_playlist(id, &name, &description, &cover)?
            }
            Self::ChooseCover(id) => {
                let selection = rfd::FileDialog::new()
                    .set_title("Capa da playlist")
                    .add_filter("Imagem", &["jpg", "jpeg", "png", "webp"])
                    .pick_file();
                return Ok(Update::Chosen(
                    id,
                    selection.as_deref().map(read_cover).transpose()?,
                ));
            }
            Self::Folder(name, folder, filter) => {
                library.playlist_from_folder(&name, &folder, &filter)?;
            }
            Self::Move(list, id, target, after) => {
                library.move_playlist_occurrence(list, id, target, after)?
            }
            Self::Remove(id, occurrence) => library.remove_playlist_occurrence(id, occurrence)?,
            Self::List(query, offset, track) => {
                let (total, entries) =
                    library.directory_page(&Directory::Playlists, &query, 32, offset)?;
                let favorite = track
                    .map(|id| library.is_favorite(id))
                    .transpose()?
                    .unwrap_or(false);
                return Ok(Update::Page {
                    query,
                    offset,
                    total,
                    entries,
                    track,
                    favorite,
                });
            }
            Self::Create(name, Some(id)) => {
                library.create_with_track(&name, id)?;
            }
            Self::Create(name, None) => {
                library.create_playlist(&name, None)?;
            }
            Self::Append(id, track, confirmed) => {
                if !library.append_checked(id, track, confirmed)? {
                    return Ok(Update::Confirm(id, track));
                }
            }
            Self::Favorite(id, on) => library.set_favorite(id, on)?,
        }
        Ok(Update::Saved)
    }
}

#[derive(Default)]
pub struct Lists {
    pub batch: Option<Box<Batch>>,
    pub destination: Option<Destination>,
    pub queued: Option<Box<(Batch, TrackSummary, bool)>>,
    pub editing: Option<i64>,
    pub description: String,
    pub cover: spotibee_core::CoverEdit,
    pub folder: bool,
    pub total: usize,
    pub offset: usize,
    pub entries: Vec<Entry>,
    pub dialog: bool,
    pub track: Option<i64>,
    pub favorite: bool,
    pub query: String,
    pub name: String,
    pub confirm: Option<(i64, i64)>,
    pub error: Option<String>,
    pub busy: bool,
}

impl Lists {
    pub fn apply(&mut self, result: Result<Update>) -> bool {
        match result {
            Ok(Update::Applied) => return true,
            Ok(Update::Queue(queue)) => {
                self.queued = Some(queue);
                self.busy = false;
            }
            Ok(Update::Chosen(id, bytes)) => {
                if self.editing == Some(id) {
                    if let Some(bytes) = bytes {
                        self.cover = spotibee_core::CoverEdit::Replace(bytes);
                    }
                    self.busy = false;
                }
            }
            Ok(Update::Page {
                query,
                track,
                offset,
                total,
                entries,
                favorite,
            }) => {
                if self.query == query && self.track == track && self.offset == offset {
                    self.total = total;
                    self.entries = entries;
                    self.favorite = favorite;
                    self.busy = false;
                }
            }
            Ok(Update::Saved) => return true,
            Ok(Update::Confirm(id, track)) => {
                self.confirm = Some((id, track));
                self.busy = false;
            }
            Err(e) => {
                self.error = Some(e.to_string());
                self.busy = false;
            }
        }
        false
    }
}

fn read_cover(path: &std::path::Path) -> Result<Vec<u8>> {
    use spotibee_core::SpotibeeError;
    use std::io::Read;
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(SpotibeeError::InvalidInput("Capa maior que 32 MiB".into()));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(LIMIT);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|e| SpotibeeError::InvalidInput(format!("Capa inválida ({e})")))?;
    Ok(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn valida_imagem_antes_de_salvar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("teste.png");
        std::fs::write(&path, b"\x89PNGquebrada").unwrap();
        assert!(super::read_cover(&path).is_err());
        image::RgbImage::new(16, 16).save(&path).unwrap();
        let bytes = super::read_cover(&path).unwrap();
        let library = super::LibraryService::open_in_memory(dir.path().to_owned()).unwrap();
        let id = library.create_playlist("Original", None).unwrap();
        super::Task::Edit(
            id,
            "Editada".into(),
            String::new(),
            spotibee_core::CoverEdit::Replace(bytes),
        )
        .run(&library)
        .unwrap();
        let paths = library.playlist_covers(id).unwrap();
        assert_eq!(image::open(&paths[0]).unwrap().width(), 16);
    }
}
