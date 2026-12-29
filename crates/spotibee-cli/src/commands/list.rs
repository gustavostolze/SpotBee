use anyhow::Result;
use spotibee_core::{LibraryService, ListTracksFilter};

use crate::format::print_track_table;

pub fn run(
    library: &LibraryService,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<()> {
    let filter = ListTracksFilter {
        artist,
        album,
        genre,
        include_missing: false,
        limit,
        offset,
    };

    let tracks = library.list_tracks(&filter)?;
    print_track_table(&tracks);
    Ok(())
}
