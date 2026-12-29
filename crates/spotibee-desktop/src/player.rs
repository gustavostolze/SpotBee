use std::time::Duration;

use eframe::egui::Context;
use spotibee_core::{
    AppConfig, PlaybackSnapshot, PlaybackStatus, PlayerController, PlayerEvent, Result,
    TrackSummary,
};

use crate::catalog::Catalog;

pub struct Player {
    pub queue: QueuePage,
    pub controller: PlayerController,
    pub snapshot: PlaybackSnapshot,
    pub error: Option<String>,
    pub seek_preview: Option<f32>,
}

#[derive(Default)]
pub struct QueuePage {
    pub items: Vec<spotibee_core::Occurrence>,
    pub offset: usize,
    pub pending: bool,
    pub reveal: bool,
}

impl Player {
    pub fn new(ctx: Context) -> Result<Self> {
        let controller =
            PlayerController::with_command_listener(0.7, move || ctx.request_repaint())?;
        Ok(Self {
            queue: QueuePage::default(),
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
        let result = self.controller.play_catalog(
            config.clone(),
            catalog.view.ordered_source(),
            catalog.view.query.clone(),
            track,
            index,
            catalog.count(),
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
                    self.queue = QueuePage {
                        reveal: true,
                        ..Default::default()
                    };
                    self.seek_preview = None;
                    catalog.show_detail(track.id, true);
                }
                Ok(Some(PlayerEvent::StateChanged(_) | PlayerEvent::PlaybackEnded)) => {}
                Ok(Some(PlayerEvent::QueueChanged)) => self.queue = QueuePage::default(),
                Ok(Some(PlayerEvent::QueuePage { offset, items })) => {
                    self.queue.offset = offset;
                    self.queue.items = items;
                    self.queue.pending = false;
                }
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
