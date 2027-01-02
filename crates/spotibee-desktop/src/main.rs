#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod artwork;
mod catalog;
mod home;
mod import;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod media;
mod player;
mod playlists;
mod smart;
mod ui;
mod window;

use std::path::PathBuf;

use clap::Parser;
use eframe::egui::{self, ViewportBuilder};
use spotibee_core::AppConfig;
use tracing_subscriber::EnvFilter;

use artwork::Artwork;
use catalog::Catalog;
use import::Import;
use player::Player;

#[derive(Parser)]
#[command(version, about = "SpotBee · Biblioteca de músicas locais")]
struct Args {
    /// Diretório alternativo para o banco e o cache de capas, como na CLI.
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

fn main() -> eframe::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    let config = match args.data_dir {
        Some(dir) => AppConfig::from_base_dir(dir),
        None => {
            AppConfig::from_system_dirs().map_err(|e| eframe::Error::AppCreation(Box::new(e)))?
        }
    };
    spotibee_core::LibraryService::check_compatibility(&config)
        .map_err(|e| eframe::Error::AppCreation(Box::new(e)))?;
    config
        .ensure_dirs()
        .map_err(|e| eframe::Error::AppCreation(Box::new(e)))?;
    let Some(instance) = window::Instance::acquire(config.db_path())
        .map_err(|e| eframe::Error::AppCreation(Box::new(e)))?
    else {
        return Ok(());
    };
    let mut viewport = ViewportBuilder::default();
    if let Ok(img) = image::load_from_memory(ui::assets::BEE) {
        let img = img.to_rgba8();
        viewport = viewport.with_icon(egui::IconData {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        });
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_inner_size([1280., 800.])
            .with_min_inner_size([480., 480.]),
        ..Default::default()
    };
    eframe::run_native(
        "SpotBee",
        options,
        Box::new(move |cc| {
            ui::theme::configure(&cc.egui_ctx);
            let panels = ui::Panels::load(config.db_path());
            let mut catalog = Catalog::new(config.clone(), cc.egui_ctx.clone())?;
            catalog.recursive = panels.recursive;
            let mut import = Import::default();
            import.refresh(config.clone(), cc.egui_ctx.clone());
            Ok(Box::new(App {
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                media: media::Media::new(cc),
                window: window::Window::new(instance, &cc.egui_ctx)?,
                catalog,
                artwork: Artwork::with_library(cc.egui_ctx.clone(), Some(config.clone()))?,
                player: Player::new(cc.egui_ctx.clone(), config.clone())?,
                import,
                audio: Default::default(),
                stage: Default::default(),
                wheel: ui::Wheel::default(),
                panels,
                config,
            }))
        }),
    )
}

struct App {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    media: media::Media,
    window: window::Window,
    config: AppConfig,
    catalog: Catalog,
    artwork: Artwork,
    player: Player,
    import: Import,
    audio: ui::audio::Audio,
    stage: ui::Stage,
    wheel: ui::Wheel,
    panels: ui::Panels,
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.panels.recursive = self.catalog.recursive;
        if let Err(err) = self.panels.save(self.config.db_path()) {
            tracing::warn!(error=%err, "Falha ao salvar preferências");
        }
        if let Err(err) = self.player.controller.flush_desktop() {
            tracing::error!(error=%err,"Falha ao salvar a sessão");
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.wheel
            .capture(ctx, input, self.import.choosing_folder());
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let completed = self.import.poll();
        self.import.schedule(&self.config, ctx);
        self.catalog.check_revision(ctx, completed);
        self.catalog.poll(ctx);
        if std::mem::take(&mut self.catalog.changed) {
            self.stage.invalidate_wave();
            self.artwork.retry_failures();
            if let Some(track) = &self.player.snapshot.current_track {
                self.catalog.show_detail(track.id, false);
            }
        }
        if let Some(queue) = self.catalog.lists.queued.take() {
            self.player.queue_selection(&self.config, *queue);
        }
        if let Some((source, track, index, total)) = self.catalog.start.take() {
            self.player
                .start_card(&self.config, source, track, index, total);
        }
        self.player.poll(ctx, &mut self.catalog);
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        self.system_controls(ctx);
        if self.window.poll(
            ctx,
            self.player.snapshot.status == spotibee_core::PlaybackStatus::Playing,
            self.panels.close_to_tray,
        ) {
            self.import.handle_close(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        // Mede somente a construção da UI. O compositor apresenta o quadro depois.
        let start = tracing::enabled!(target: "spotbee::ui", tracing::Level::TRACE)
            .then(std::time::Instant::now);
        self.artwork.poll(ui.ctx());
        self.draw(ui);
        if let Some(start) = start {
            tracing::trace!(target: "spotbee::ui", draw_us = start.elapsed().as_micros() as u64);
        }
    }
}
