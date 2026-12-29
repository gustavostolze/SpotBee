use anyhow::{Result, bail};
use spotibee_core::{LibraryService, PlaybackState, PlayerController, TrackSummary};

use crate::player_ui;

pub fn run(
    library: &mut LibraryService,
    target: &[String],
    playlist: Option<&str>,
    volume_pct: Option<u8>,
) -> Result<()> {
    let saved_state = library.load_playback_state()?;
    let initial_volume = volume_pct
        .map(|v| f32::from(v.min(150)) / 100.0)
        .unwrap_or(saved_state.volume);

    let (tracks, start_index, initial_seek_ms) =
        resolve_queue(library, target, playlist, &saved_state)?;
    if tracks.is_empty() {
        bail!("nenhuma faixa encontrada para reprodução");
    }

    let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
    library.replace_queue(&ids)?;

    let controller = PlayerController::new(initial_volume)?;
    controller.set_repeat_mode(saved_state.repeat_mode)?;
    controller.load_queue(tracks, start_index, initial_seek_ms)?;

    let final_state = player_ui::run_player_loop(library, &controller, saved_state.shuffle)?;
    library.save_playback_state(&final_state)?;

    Ok(())
}

fn resolve_queue(
    library: &LibraryService,
    target: &[String],
    playlist: Option<&str>,
    saved_state: &PlaybackState,
) -> Result<(Vec<TrackSummary>, usize, u64)> {
    if let Some(pl_name) = playlist {
        let tracks = library.get_playlist_tracks(pl_name)?;
        return Ok((tracks, 0, 0));
    }

    if target.is_empty() {
        let queue_items = library.load_queue()?;
        if queue_items.is_empty() {
            bail!("fila vazia — informe um ID de faixa, uma busca ou --playlist <nome>");
        }
        let tracks: Vec<TrackSummary> = queue_items.into_iter().map(|item| item.track).collect();
        let idx = saved_state
            .current_position
            .unwrap_or(0)
            .min(tracks.len().saturating_sub(1));
        return Ok((tracks, idx, saved_state.seek_ms));
    }

    if target.len() == 1
        && let Ok(track_id) = target[0].parse::<i64>()
    {
        let Some(track) = library.get_track_summary(track_id)? else {
            bail!("faixa id={track_id} não encontrada na biblioteca");
        };
        return Ok((vec![track], 0, 0));
    }

    let query = target.join(" ");
    let tracks = library.search_tracks(&query, 50)?;
    if tracks.is_empty() {
        bail!("nenhuma faixa encontrada para '{query}'");
    }

    Ok((tracks, 0, 0))
}
