use anyhow::{Result, bail};
use spotibee_core::LibraryService;

use crate::format::format_duration;

pub fn run(library: &LibraryService, track_id: i64) -> Result<()> {
    let Some(detail) = library.get_track_detail(track_id)? else {
        bail!("faixa id={track_id} não encontrada na biblioteca");
    };

    println!("Faixa #{}", detail.id);
    println!("  Título        : {}", detail.title);
    if let Some(album) = &detail.album {
        println!("  Álbum         : {album}");
    }
    if let Some(aa) = &detail.album_artist {
        println!("  Album Artist  : {aa}");
    }
    if !detail.artists.is_empty() {
        let formatted: Vec<String> = detail
            .artists
            .iter()
            .map(|a| format!("{} ({})", a.name, a.role))
            .collect();
        println!("  Artistas      : {}", formatted.join(", "));
    }
    if !detail.genres.is_empty() {
        println!("  Gêneros       : {}", detail.genres.join(", "));
    }
    if let Some(year) = detail.year {
        println!("  Ano           : {year}");
    }
    if let Some(num) = detail.track_number {
        match detail.track_total {
            Some(total) => println!(
                "  Faixa / Disco : {num}/{total} (Disco {})",
                detail.disc_number
            ),
            None => println!("  Faixa / Disco : {num} (Disco {})", detail.disc_number),
        }
    }

    println!(
        "  Duração       : {}",
        format_duration(detail.audio.duration_ms)
    );
    println!(
        "  Áudio         : {} | {} Hz | {} ch | {} kbps | {} bits",
        detail.audio.codec.to_uppercase(),
        detail
            .audio
            .sample_rate
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
        detail
            .audio
            .channels
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
        detail
            .audio
            .bitrate_kbps
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
        detail
            .audio
            .bit_depth
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
    );

    if detail.replay_gain.track_gain_db.is_some() || detail.replay_gain.album_gain_db.is_some() {
        println!(
            "  ReplayGain    : track={:?} dB, album={:?} dB",
            detail.replay_gain.track_gain_db, detail.replay_gain.album_gain_db
        );
    }

    if let Some(cover) = &detail.artwork_cache_path {
        println!("  Capa (cache)  : {}", cover.display());
    }

    println!("  Reproduções   : {}", detail.play_count);
    println!("  Arquivo       : {}", detail.path.display());
    println!("  Tamanho       : {} bytes", detail.file_size);

    if !detail.extra_tags.is_empty() {
        println!("  Tags extras   :");
        for tag in &detail.extra_tags {
            println!("    - {}: {}", tag.key, tag.value);
        }
    }

    Ok(())
}
