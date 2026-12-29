use std::time::Duration;

use eframe::egui::Context;
use spotibee_core::{
    AppConfig, LibraryService, PlaybackSnapshot, PlaybackStatus, PlayerController, PlayerEvent,
    Result, TrackSummary,
};

use crate::catalog::Catalog;

pub struct Player {
    pub controller: PlayerController,
    pub snapshot: PlaybackSnapshot,
    pub error: Option<String>,
    pub seek_preview: Option<f32>,
}

impl Player {
    pub fn new(ctx: Context) -> Result<Self> {
        let controller =
            PlayerController::with_command_listener(0.7, move || ctx.request_repaint())?;
        Ok(Self {
            snapshot: controller.snapshot(),
            controller,
            error: None,
            seek_preview: None,
        })
    }

    pub fn play(
        &mut self,
        config: &AppConfig,
        catalog: &Catalog,
        index: usize,
        track: TrackSummary,
    ) {
        let config = config.clone();
        let query = catalog.query.clone();
        let lookup_config = config.clone();
        let mut lookup = None;
        let mut library = None;
        let result = self.controller.load_paged_queue(
            track,
            index,
            catalog.count(),
            move |limit, offset| {
                // A primeira página é antecipada enquanto a música toca.
                let service = match &library {
                    Some(service) => service,
                    None => library.insert(LibraryService::open(&config)?),
                };
                Ok(service
                    .track_page(&query, limit, offset)?
                    .into_iter()
                    .map(|row| row.track)
                    .collect())
            },
            move |id| {
                let service = match &lookup {
                    Some(service) => service,
                    None => lookup.insert(LibraryService::open(&lookup_config)?),
                };
                service
                    .get_track_summary(id)?
                    .filter(|track| !track.is_missing)
                    .ok_or_else(|| {
                        spotibee_core::SpotibeeError::NotFound(format!("faixa {id} indisponível"))
                    })
            },
        );
        self.command(result);
    }

    pub fn command(&mut self, result: Result<()>) {
        self.error = result.err().map(|err| err.to_string());
    }

    pub fn poll(&mut self, ctx: &Context, catalog: &mut Catalog) {
        loop {
            match self.controller.try_recv_event() {
                Ok(Some(PlayerEvent::TrackChanged { track, .. })) => {
                    self.seek_preview = None;
                    catalog.show_detail(track.id, true);
                }
                Ok(Some(PlayerEvent::StateChanged(_) | PlayerEvent::PlaybackEnded)) => {}
                Ok(Some(PlayerEvent::Error(message))) => {
                    self.error = Some(message);
                }
                Ok(None) => break,
                Err(err) => {
                    self.error = Some(err.to_string());
                    return;
                }
            }
        }
        self.snapshot = self.controller.snapshot();
        if let Some(track) = &self.snapshot.current_track
            && catalog.detail.as_ref().is_some_and(|d| d.id != track.id)
        {
            catalog.detail = None;
        }
        if self.snapshot.status == PlaybackStatus::Playing {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}
