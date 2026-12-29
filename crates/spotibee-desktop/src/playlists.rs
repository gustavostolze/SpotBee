use spotibee_core::{Directory, Entry, LibraryService, Result};

pub enum Task {
    Folder(String, spotibee_core::Collection, String),
    Remove(i64, i64),
    List(String, usize, Option<i64>),
    Create(String, Option<i64>),
    Append(i64, i64, bool),
    Favorite(i64, bool),
}

pub enum Update {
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
            Self::Folder(name, folder, filter) => {
                library.playlist_from_folder(&name, &folder, &filter)?;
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
