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

    let controller = PlayerController::new(initial_volume)?;
    controller.set_repeat_mode(saved_state.repeat_mode)?;
    controller.load_queue(tracks, start_index, initial_seek_ms)?;

    player_ui::run_player_loop(library, &controller, &ids, saved_state.shuffle)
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
        let position = saved_state.current_position.unwrap_or(0);
        let idx = queue_items
            .partition_point(|item| item.position < position)
            .min(queue_items.len() - 1);
        let seek = if queue_items[idx].position == position {
            saved_state.seek_ms
        } else {
            0
        };
        let tracks = queue_items.into_iter().map(|item| item.track).collect();
        return Ok((tracks, idx, seek));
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
