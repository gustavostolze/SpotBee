use anyhow::Result;
use spotibee_core::LibraryService;

use crate::format::print_track_table;

pub fn run(library: &LibraryService, query: &str, limit: u32) -> Result<()> {
    let tracks = library.search_tracks(query, limit)?;
    print_track_table(&tracks);
    Ok(())
}
