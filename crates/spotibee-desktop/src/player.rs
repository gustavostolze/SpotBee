use std::time::{Duration, Instant};

use eframe::egui::Context;
use spotibee_core::{
    AppConfig, PlaybackSnapshot, PlaybackStatus, PlayerController, PlayerEvent, Result,
    TrackSummary,
};

use crate::catalog::Catalog;

pub struct Player {
    starts: spotibee_core::StartCursor,
    origin: Option<spotibee_core::Collection>,
    last_save: Instant,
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
    pub fn new(ctx: Context, config: AppConfig) -> Result<Self> {
        let controller =
            PlayerController::with_command_listener(0.7, move || ctx.request_repaint())?;
        controller.restore_desktop(config)?;
        Ok(Self {
            starts: Default::default(),
            origin: None,
            last_save: Instant::now(),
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
        self.origin = Some(catalog.view.source.clone());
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

    pub fn queue_selection(
        &mut self,
        config: &AppConfig,
        (batch, first, action): (
            spotibee_core::Batch,
            TrackSummary,
            crate::playlists::QueueAction,
        ),
    ) {
        use crate::playlists::QueueAction;
        let result = match action {
            QueueAction::Play => {
                self.origin = Some(batch.source.base().clone());
                self.controller.play_batch(config.clone(), batch, first)
            }
            QueueAction::Enqueue(next) => {
                self.controller
                    .enqueue_batch(config.clone(), batch, first, next)
            }
        };
        self.command(result);
    }

    pub fn start_card(
        &mut self,
        config: &AppConfig,
        source: spotibee_core::Collection,
        track: TrackSummary,
        index: usize,
        total: usize,
    ) {
        self.origin = Some(source.base().clone());
        self.command(self.controller.play_catalog(
            config.clone(),
            source,
            String::new(),
            track,
            index,
            total,
        ));
    }

    pub fn command(&mut self, result: Result<()>) {
        self.error = result.err().map(|err| err.to_string());
    }

    pub fn poll(&mut self, ctx: &Context, catalog: &mut Catalog) {
        if let Some(eq) = catalog.eq.take() {
            self.command(self.controller.set_equalizer(eq));
        }
        if let Some(mode) = catalog.gain.take() {
            self.command(self.controller.set_replay_gain(mode));
        }
        let mut save = false;
        loop {
            match self.controller.try_recv_event() {
                Ok(Some(PlayerEvent::TrackChanged { track, start, .. })) => {
                    if !self.starts.accept(start) {
                        continue;
                    }
                    self.queue = QueuePage {
                        reveal: true,
                        ..Default::default()
                    };
                    self.seek_preview = None;
                    save = true;
                    catalog.show_detail(track.id, true);
                    if let Some(source) = self.origin.take() {
                        catalog.home_task(crate::home::Task::Played(source));
                    } else if catalog.view.home {
                        catalog.home_task(crate::home::Task::Load);
                    }
                }
                Ok(Some(PlayerEvent::StateChanged(_) | PlayerEvent::PlaybackEnded)) => save = true,
                Ok(Some(PlayerEvent::QueueChanged)) => {
                    save = true;
                    self.queue = QueuePage {
                        reveal: true,
                        ..Default::default()
                    };
                }
                Ok(Some(PlayerEvent::QueuePage { offset, items })) => {
                    self.queue.offset = offset;
                    self.queue.items = items;
                    self.queue.pending = false;
                }
                Ok(Some(PlayerEvent::Error(message))) => {
                    self.error = Some(message.message);
                    self.queue.pending = false;
                }
                Ok(None) => break,
                Err(err) => {
                    self.error = Some(err.to_string());
                    return;
                }
            }
        }
        let next = self.controller.snapshot();
        if self.snapshot.current_track.is_none()
            && next.status == PlaybackStatus::Paused
            && let Some(track) = &next.current_track
        {
            catalog.show_detail(track.id, false);
        }
        if save
            || next.repeat_mode != self.snapshot.repeat_mode
            || next.volume != self.snapshot.volume
            || (next.status == PlaybackStatus::Playing
                && self.last_save.elapsed() >= Duration::from_secs(10))
            || (next.status == PlaybackStatus::Paused
                && next.position_ms != self.snapshot.position_ms)
        {
            self.last_save = Instant::now();
            if let Err(err) = self.controller.save_desktop() {
                self.error = Some(err.to_string());
            }
        }
        self.snapshot = next;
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
