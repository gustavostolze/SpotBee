use anyhow::Result;
use spotibee_core::{LibraryService, PlayerController, QueueSource};

use crate::player_ui;

pub fn run(
    library: LibraryService,
    target: &[String],
    playlist: Option<&str>,
    volume_pct: Option<u8>,
    output: Option<&str>,
) -> Result<()> {
    let query = target.join(" ");
    let source = match (playlist, target) {
        (Some(name), _) => QueueSource::Playlist(name),
        (None, []) => QueueSource::Resume,
        (None, [value]) => value
            .parse()
            .map(QueueSource::Track)
            .unwrap_or(QueueSource::Search(&query)),
        _ => QueueSource::Search(&query),
    };
    let gain = library
        .gain_preference(spotibee_core::AudioClient::Cli)
        .unwrap_or_else(|err| {
            eprintln!("{err} Usando ReplayGain desligado.");
            spotibee_core::GainMode::Off
        });
    let eq = library
        .eq_preference(spotibee_core::AudioClient::Cli)
        .unwrap_or_else(|err| {
            eprintln!("{err} Usando EQ desligado.");
            Default::default()
        });
    let queue = library.capture_queue(source)?;
    let state = queue.state();
    let volume = volume_pct
        .map(|v| f32::from(v.min(150)) / 100.)
        .unwrap_or(state.volume.min(1.5));
    let controller = PlayerController::with_equalizer(volume, eq.settings)?;
    if let Some(id) = output {
        controller.select_output((id != "default").then_some(id))?;
    }
    controller.set_replay_gain(gain)?;
    controller.set_repeat_mode(state.repeat_mode)?;
    controller.load_session_queue(&queue)?;
    player_ui::run_player_loop(&queue, &controller, state.shuffle)
}
