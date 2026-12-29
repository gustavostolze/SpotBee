use spotibee_core::{
    Collection, Directory, Entry, LibraryService, Result, SpotibeeError, TrackSummary,
};

pub enum Task {
    Load,
    Pin(Collection, bool),
    Move(i64, i64),
    Played(Collection),
    Play(Collection, usize, Option<i64>),
}

pub enum Update {
    Loaded(Home),
    Start(Collection, TrackSummary, usize, usize),
}

#[derive(Default)]
pub struct Home {
    pub links: Vec<Card>,
    pub sections: Vec<Section>,
    pub empty: bool,
}

pub struct Section {
    pub label: &'static str,
    pub directory: Option<Directory>,
    pub cards: Vec<Card>,
}

pub struct Card {
    pub entry: Entry,
    pub source: Collection,
    pub shortcut: Option<i64>,
    pub pinned: bool,
    pub index: Option<usize>,
}

impl Task {
    pub fn run(self, lib: &LibraryService) -> Result<Update> {
        match self {
            Self::Load => {}
            Self::Move(from, to) => lib.move_shortcut(from, to)?,
            Self::Pin(source, on) => lib.update_shortcut(&source, Some(on))?,
            Self::Played(source) => lib.update_shortcut(&source, None)?,
            Self::Play(source, index, expected) => {
                let order = match source {
                    Collection::Playlist(id) => lib.playlist_order(Some(id))?,
                    Collection::Favorites => lib.playlist_order(None)?,
                    _ => None,
                };
                let source = source.ordered(order);
                let (total, rows) = lib.collection_page(&source, "", 1, index)?;
                let track = rows
                    .into_iter()
                    .next()
                    .filter(|row| expected.is_none_or(|id| row.track.id == id))
                    .ok_or_else(|| SpotibeeError::InvalidInput("Coleção vazia ou alterada".into()))?
                    .track;
                return Ok(Update::Start(source, track, index, total));
            }
        }
        Ok(Update::Loaded(Home::read(lib)?))
    }
}

impl Home {
    fn read(lib: &LibraryService) -> Result<Self> {
        let mut links = Vec::new();
        for link in lib.shortcuts()? {
            let cover = match link.source {
                Collection::Playlist(id) => lib.playlist_covers(id)?.into_iter().next(),
                _ => lib
                    .collection_page(&link.source, "", 1, 0)?
                    .1
                    .into_iter()
                    .next()
                    .and_then(|row| row.artwork_cache_path),
            };
            links.push(Card {
                entry: Entry {
                    id: link.id,
                    name: link.name,
                    description: String::new(),
                    cover,
                },
                source: link.source,
                shortcut: Some(link.id),
                pinned: link.pinned,
                index: None,
            });
        }
        let mut home = Self {
            links,
            empty: lib.count_tracks("")? == 0,
            ..Default::default()
        };
        home.tracks(lib, "Ouvidos recentemente", Collection::RecentlyPlayed)?;
        home.directory(lib, "Suas playlists", Directory::RecentPlaylists)?;
        home.directory(
            lib,
            "Álbuns adicionados recentemente",
            Directory::RecentAlbums,
        )?;
        home.tracks(lib, "Mais reproduzidas", Collection::TopTracks)?;
        home.directory(lib, "Artistas mais ouvidos", Directory::TopArtists)?;
        home.tracks(lib, "Mais bem avaliadas", Collection::Rated)?;
        home.directory(lib, "Artistas", Directory::Artists)?;
        home.directory(lib, "Pastas", Directory::Roots)?;
        Ok(home)
    }

    fn tracks(
        &mut self,
        lib: &LibraryService,
        label: &'static str,
        source: Collection,
    ) -> Result<()> {
        let (_, rows) = lib.collection_page(&source, "", 12, 0)?;
        let cards = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| Card {
                entry: Entry {
                    id: row.track.id,
                    name: row.track.title,
                    description: if source == Collection::Rated {
                        let stars = (f32::from(row.rating.unwrap_or_default()) / 20.)
                            .to_string()
                            .replace('.', ",");
                        format!("{stars}/5 · {}", row.track.artist.unwrap_or_default())
                    } else {
                        row.track.artist.unwrap_or_default()
                    },
                    cover: row.artwork_cache_path,
                },
                source: source.clone(),
                shortcut: None,
                pinned: false,
                index: Some(i),
            })
            .collect();
        self.sections.push(Section {
            label,
            directory: None,
            cards,
        });
        Ok(())
    }

    fn directory(
        &mut self,
        lib: &LibraryService,
        label: &'static str,
        kind: Directory,
    ) -> Result<()> {
        let (_, entries) = lib.directory_page(&kind, "", 12, 0)?;
        let cards = entries
            .into_iter()
            .map(|entry| {
                let source = match kind {
                    Directory::RecentPlaylists => Collection::Playlist(entry.id),
                    Directory::Artists | Directory::TopArtists => Collection::Artist(entry.id),
                    Directory::Roots => Collection::Folder(
                        entry.id,
                        format!("{}/", entry.name.trim_end_matches('/')),
                        true,
                    ),
                    _ => Collection::Album(entry.id),
                };
                let pinned = self.links.iter().any(|c| c.pinned && c.source == source);
                Card {
                    entry,
                    source,
                    shortcut: None,
                    pinned,
                    index: None,
                }
            })
            .collect();
        self.sections.push(Section {
            label,
            directory: Some(kind),
            cards,
        });
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn sem_reproducao_ou_notas_nao_ha_destaques_artificiais() {
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        let home = Home::read(&lib).unwrap();
        assert!(home.empty);
        assert!(home.sections.iter().all(|s| s.cards.is_empty()));
        assert_eq!(home.sections[3].label, "Mais reproduzidas");
        assert_eq!(home.sections[4].directory, Some(Directory::TopArtists));
        assert_eq!(home.sections[5].label, "Mais bem avaliadas");
    }
}
