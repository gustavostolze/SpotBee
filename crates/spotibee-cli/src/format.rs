use spotibee_core::TrackSummary;

/// Formata milissegundos como `MM:SS` ou `H:MM:SS`.
pub fn format_duration(ms: u64) -> String {
    let total_secs = ms / 1_000;
    let hours = total_secs / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;

    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Trunca uma string com reticências respeitando fronteiras de caracteres UTF-8.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

/// Imprime uma tabela compacta de faixas no terminal.
pub fn print_track_table(tracks: &[TrackSummary]) {
    if tracks.is_empty() {
        println!("Nenhuma faixa encontrada.");
        return;
    }

    println!(
        "{:>5}  {:<32}  {:<24}  {:<24}  {:>6}  {:<5}",
        "ID", "TÍTULO", "ARTISTA", "ÁLBUM", "DUR.", "CODEC"
    );
    println!("{}", "-".repeat(106));

    print_track_rows(tracks);
}

pub fn print_track_rows(tracks: &[TrackSummary]) {
    for track in tracks {
        let artist = track.artist.as_deref().unwrap_or("-");
        let album = track.album.as_deref().unwrap_or("-");
        println!(
            "{:>5}  {:<32}  {:<24}  {:<24}  {:>6}  {:<5}",
            track.id,
            truncate_chars(&track.title, 32),
            truncate_chars(artist, 24),
            truncate_chars(album, 24),
            format_duration(track.duration_ms),
            track.codec.to_uppercase(),
        );
    }
}
