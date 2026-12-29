use crate::App;
use eframe::egui::Context;
use spotibee_core::{PlaybackSnapshot, PlaybackStatus, RepeatMode};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};

mod mpris;

pub enum Control {
    Raise,
    Quit,
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    Seek(i64),
    Position(u64),
    Volume(f32),
    Repeat(RepeatMode),
    Shuffle(bool),
}

#[derive(Clone)]
struct Controls(Sender<Control>, Context);

impl Controls {
    fn send(&self, event: Control) {
        if self.0.send(event).is_ok() {
            self.1.request_repaint();
        }
    }
}

pub struct Media {
    events: Receiver<Control>,
    state: SyncSender<PlaybackSnapshot>,
    last: Option<PlaybackSnapshot>,
}

impl Media {
    pub fn new(ctx: &Context) -> Self {
        let (tx, events) = mpsc::channel();
        let (state, rx) = mpsc::sync_channel(2);
        let controls = Controls(tx, ctx.clone());
        if let Err(err) = std::thread::Builder::new()
            .name("spotibee-mpris".into())
            .spawn(move || {
                if let Err(err) = mpris::serve(controls, rx) {
                    tracing::warn!(error=%err,"MPRIS indisponível");
                }
            })
        {
            tracing::warn!(error=%err,"Falha ao iniciar MPRIS");
        }
        Self {
            events,
            state,
            last: None,
        }
    }

    fn publish(&mut self, ctx: &Context, snapshot: &PlaybackSnapshot) {
        if self.last.as_ref() == Some(snapshot) {
            return;
        }
        match self.state.try_send(snapshot.clone()) {
            Err(mpsc::TrySendError::Full(_)) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(200))
            }
            _ => self.last = Some(snapshot.clone()),
        }
    }
}

impl App {
    pub fn system_controls(&mut self, ctx: &Context) {
        let player = &mut self.player;
        self.media.publish(ctx, &player.snapshot);
        while let Ok(command) = self.media.events.try_recv() {
            let controller = &player.controller;
            let result = match command {
                Control::Raise => {
                    self.window.show(ctx);
                    continue;
                }
                Control::Quit => {
                    self.window.quit(ctx);
                    continue;
                }
                Control::Play => controller.resume(),
                Control::Pause => controller.pause(),
                Control::Toggle if controller.snapshot().status == PlaybackStatus::Stopped => {
                    controller.resume()
                }
                Control::Toggle => controller.toggle_pause(),
                Control::Stop => controller.stop(),
                Control::Next => controller.next(),
                Control::Previous => controller.previous(),
                Control::Seek(ms) => controller.seek_relative_ms(ms),
                Control::Position(ms) => controller.seek_ms(ms),
                Control::Volume(value) => controller.set_volume(value),
                Control::Repeat(mode) => controller.set_repeat_mode(mode),
                Control::Shuffle(on) => controller.set_shuffle(on),
            };
            player.command(result);
        }
    }
}
