use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::Context;
use spotibee_core::{AppConfig, LibraryService, Result, ScanOptions, ScanProgress, ScanReport};

enum Event {
    Reconnected,
    Activity(spotibee_core::RootActivity),
    Observing(Result<spotibee_core::RootObserver>),
    Progress(ScanProgress),
    Finished(Result<ScanReport>),
    Selected(Option<std::path::PathBuf>, AppConfig, Context),
}

#[derive(Default)]
pub struct Import {
    observer: Option<spotibee_core::RootObserver>,
    activity: Option<spotibee_core::RootActivity>,
    monitor_error: Option<String>,
    refresh_pending: bool,
    progress_pending: Arc<AtomicBool>,
    cancel: Option<Arc<AtomicBool>>,
    events: Option<Receiver<Event>>,
    scanner: Option<thread::JoinHandle<()>>,
    verification: Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>,
    verify_config: Option<AppConfig>,
    closing: bool,
    pub status: String,
    pub warning: bool,
}

impl Import {
    #[cfg(test)]
    fn with_events(events: Receiver<Event>) -> Self {
        let mut state = Self::default();
        state.events = Some(events);
        state
    }

    pub fn busy(&self) -> bool {
        self.events.is_some()
    }

    pub fn choosing_folder(&self) -> bool {
        self.busy() && self.scanner.is_none()
    }

    pub fn start(&mut self, config: AppConfig, ctx: Context) {
        if self.busy() {
            return;
        }
        let (tx, events) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("spotibee-import".into())
            .spawn(move || {
                let folder = rfd::FileDialog::new()
                    .set_title("Importar pasta de músicas")
                    .pick_folder();
                let _ = tx.send(Event::Selected(folder, config, ctx.clone()));
                ctx.request_repaint();
            });
        self.warning = worker.is_err();
        match worker {
            Ok(_) => {
                self.events = Some(events);
                self.status = "Selecione uma pasta…".into();
            }
            Err(err) => self.status = err.to_string(),
        }
    }

    pub fn refresh(&mut self, config: AppConfig, ctx: Context) {
        if self.closing {
            return;
        }
        if self.busy() {
            self.refresh_pending = true;
        } else {
            self.scan(None, config, ctx, None, None);
        }
    }

    pub fn schedule(&mut self, config: &AppConfig, ctx: &Context) {
        if self.closing || self.busy() {
            return;
        }
        if std::mem::take(&mut self.refresh_pending) {
            self.refresh(config.clone(), ctx.clone());
        } else if let Some(observer) = &mut self.observer {
            if let Some(id) = observer.take_due() {
                self.scan(None, config.clone(), ctx.clone(), None, Some(id));
            } else if let Some(delay) = observer.next_delay() {
                ctx.request_repaint_after(delay);
            }
        }
    }

    fn stop_verification(&mut self) {
        if let Some((cancel, worker)) = self.verification.take() {
            let _ = cancel.send(());
            if worker.join().is_err() {
                tracing::warn!("Verificação interrompida");
            }
        }
    }

    fn verify(&mut self) {
        let Some(config) = self.verify_config.take() else {
            return;
        };
        let (cancel, rx) = mpsc::channel();
        match thread::Builder::new()
            .name("spotibee-verify".into())
            .spawn(move || {
                let result = LibraryService::open(&config).and_then(|library| {
                    library.verify_content(false, || {
                        !matches!(rx.try_recv(), Err(TryRecvError::Empty))
                    })
                });
                if let Err(error) = result {
                    tracing::warn!(%error,"Verificação adiada");
                }
            }) {
            Ok(worker) => self.verification = Some((cancel, worker)),
            Err(error) => tracing::warn!(%error,"Falha ao iniciar verificação"),
        }
    }

    pub fn monitoring(&mut self, ui: &mut eframe::egui::Ui, config: &AppConfig) {
        ui.set_max_width(360.);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.busy(), eframe::egui::Button::new("Adicionar pasta"))
                .clicked()
            {
                self.start(config.clone(), ui.ctx().clone());
            }
            if ui.button("Atualizar todas · F5").clicked() {
                self.refresh(config.clone(), ui.ctx().clone());
            }
        });
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        if let Some(error) = &self.monitor_error {
            ui.label(error);
        }
        let roots = self
            .activity
            .as_ref()
            .map(|o| o.status())
            .unwrap_or_default();
        if roots.is_empty() {
            ui.label("Nenhuma pasta disponível para monitoramento.");
        }
        ui.add_enabled_ui(!self.busy(), |ui| {
            eframe::egui::ScrollArea::vertical()
                .max_height(260.)
                .show(ui, |ui| {
                    for mut root in roots {
                        if ui
                            .checkbox(&mut root.enabled, root.path.to_string_lossy())
                            .changed()
                        {
                            self.scan(
                                None,
                                config.clone(),
                                ui.ctx().clone(),
                                Some((root.id, root.enabled)),
                                None,
                            );
                        }
                        if let Some(stamp)=&root.last_scan_local {ui.label(format!("Última atualização · {stamp}"));}
                        if root.running {
                            ui.label("Verificando…");
                        }
                        if root.unavailable {
                            ui.label("Origem indisponível · confira a montagem e use F5");
                        }
                        if let Some(r) = root.last {
                            if r.failed>0 {ui.colored_label(eframe::egui::Color32::LIGHT_RED,"Atualização incompleta · confira a pasta e tente F5");}
                            ui.label(format!(
                                "Inclusões {} · Alterações {} · Movimentos {} · Ausências {} · Falhas {}",
                                r.added, r.updated, r.moved, r.missing, r.failed
                            ));
                            ui.label(format!(
                                "Eventos {} · Passagens {}",
                                root.events, root.passes
                            ));
                        }
                        if root.pending {
                            ui.label("Verificação pendente");
                        }
                        if let Some(err) = root.error {
                            ui.label(err);
                        } else if root.active {
                            ui.label("Monitoramento ativo");
                        }
                    }
                });
        });
        ui.label("F5 atualiza todas as pastas.");
    }

    fn scan(
        &mut self,
        folder: Option<std::path::PathBuf>,
        config: AppConfig,
        ctx: Context,
        change: Option<(i64, bool)>,
        only: Option<i64>,
    ) {
        let cancel = Arc::new(AtomicBool::default());
        self.cancel = folder.is_none().then(|| cancel.clone());
        let previous = self.observer.take();
        self.stop_verification();
        self.verify_config = Some(config.clone());
        // Reserva espaço para a atividade, o observador e o resultado final,
        // inclusive quando a janela encerra antes de consumir o progresso.
        let (tx, events) = mpsc::sync_channel(8);
        self.progress_pending.store(false, Ordering::Release);
        let pending = self.progress_pending.clone();
        let worker = thread::Builder::new()
            .name("spotibee-scan".into())
            .spawn(move || {
                let mut last = Instant::now();
                let mut previous = previous;
                let recovering = only.is_some_and(|id| {
                    previous.as_ref().is_some_and(|o| {
                        o.status()
                            .iter()
                            .any(|r| r.id == id && r.enabled && r.unavailable)
                    })
                });
                let result = LibraryService::open(&config).and_then(|mut library| {
                    let preference = change
                        .map(|(id, on)| library.set_monitoring(id, on))
                        .transpose();
                    if folder.is_none() && only.is_none() {
                        drop(previous.take());
                        let ui = ctx.clone();
                        match library.observe_roots(move || ui.request_repaint()) {
                            Ok(obs) => previous = Some(obs),
                            Err(error) => {
                                let _ = tx.send(Event::Observing(Err(error)));
                            }
                        }
                    }
                    if let Some(o) = &previous {
                        let _ = tx.send(Event::Activity(o.activity()));
                        ctx.request_repaint();
                    }
                    let progress = |progress: ScanProgress| {
                        if (progress.scanned_files == 1
                            || last.elapsed() >= Duration::from_millis(100))
                            && !pending.swap(true, Ordering::AcqRel)
                        {
                            let _ = tx.try_send(Event::Progress(progress));
                            ctx.request_repaint();
                            last = Instant::now();
                        }
                    };
                    preference?;
                    match folder {
                        Some(path) => {
                            let result =
                                library.scan_directory(&path, ScanOptions::default(), progress);
                            if let Some(observer) = &mut previous {
                                observer.reload_roots(&library)?;
                            }
                            result
                        }
                        None => library.refresh_observed(
                            previous.as_ref(),
                            only,
                            || cancel.load(Ordering::Acquire),
                            progress,
                        ),
                    }
                });
                ctx.request_repaint();
                // Depois da volta comprovada, restaura as assinaturas antes
                // da passagem de cobertura. Falhas não reiniciam as tentativas.
                if recovering && result.as_ref().is_ok_and(|r| r.failed == 0) {
                    let _ = tx.send(Event::Reconnected);
                }
                if let Some(observer) = previous {
                    let _ = tx.send(Event::Observing(Ok(observer)));
                }
                let _ = tx.send(Event::Finished(result));
                ctx.request_repaint();
            });
        match worker {
            Ok(handle) => {
                self.events = Some(events);
                self.scanner = Some(handle);
                self.status = "Iniciando importação…".into();
            }
            Err(err) => {
                self.warning = true;
                self.status = err.to_string();
            }
        }
    }

    pub fn handle_close(&mut self, ctx: &Context) {
        if self.scanner.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::CancelClose);
            self.closing = true;
            if let Some(cancel) = &self.cancel {
                cancel.store(true, Ordering::Release);
            }
        }
        if self.closing {
            if self.scanner.is_some() {
                self.status = if self.cancel.is_some() {
                    "Cancelando atualização…"
                } else {
                    "A janela fechará ao terminar a importação."
                }
                .into();
            } else {
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
        }
    }

    fn join_scanner(&mut self) {
        if let Some(handle) = self.scanner.take()
            && handle.join().is_err()
        {
            self.warning = true;
            self.status = "Importação interrompida.".into();
        }
    }

    /// Indica se o catálogo precisa ser relido, inclusive após commits parciais.
    pub fn poll(&mut self) -> bool {
        let Some(events) = &self.events else {
            return false;
        };
        loop {
            match events.try_recv() {
                Ok(Event::Reconnected) => self.refresh_pending = true,
                Ok(Event::Activity(activity)) => self.activity = Some(activity),
                Ok(Event::Observing(result)) => match result {
                    Ok(observer) => {
                        self.monitor_error = None;
                        self.activity = Some(observer.activity());
                        self.observer = Some(observer);
                    }
                    Err(error) => {
                        self.activity = None;
                        self.monitor_error = Some(error.to_string());
                    }
                },
                Ok(Event::Progress(progress)) => {
                    self.progress_pending.store(false, Ordering::Release);
                    self.status = format!(
                        "Importando · {} arquivos\n{}",
                        progress.scanned_files,
                        progress
                            .current_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                    );
                }
                Ok(Event::Selected(folder, config, ctx)) => {
                    self.status.clear();
                    self.events = None;
                    if let Some(folder) = folder {
                        self.scan(Some(folder), config, ctx, None, None);
                    }
                    return false;
                }
                Ok(Event::Finished(result)) => {
                    self.events = None;
                    match result {
                        Ok(r)
                            if r.root_id == 0
                                && r.scanned_files == 0
                                && r.failed == 0
                                && r.missing == 0 =>
                        {
                            self.status.clear();
                            self.warning = false;
                        }
                        Ok(r) => {
                            self.warning = r.failed > 0;
                            self.status = format!(
                                "Analisados {}\nNovos {} · Alterados {}\nInalterados {}",
                                r.scanned_files,
                                r.added,
                                r.updated + r.moved,
                                r.unchanged
                            );
                            if self.warning {
                                self.status.push_str(&format!(
                                    "\nFalhas de leitura: {}\nRaízes incompletas foram protegidas.",
                                    r.failed
                                ));
                                if let Some(error) = r.first_error {
                                    self.status.push_str(&format!("\n{error}"));
                                }
                            }
                            if r.missing > 0 {
                                self.status.push_str(&format!("\n{} ausentes", r.missing));
                            }
                        }
                        Err(err) => {
                            self.warning = true;
                            self.status = err.to_string();
                        }
                    }
                    self.join_scanner();
                    if !self.closing {
                        self.verify();
                    }
                    return true;
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    self.events = None;
                    self.warning = true;
                    self.status = "Importação interrompida.".into();
                    self.join_scanner();
                    return true;
                }
            }
        }
    }
}

impl Drop for Import {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
        self.stop_verification();
        self.join_scanner();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn encerramento_aguarda_o_trabalho_em_andamento() {
        let (tx, rx) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let mut import = Import::with_events(rx);
        import.scanner = Some(thread::spawn(move || {
            tx.send(Event::Finished(Ok(ScanReport::default()))).unwrap();
            done.send(()).unwrap();
        }));
        drop(import);
        assert_eq!(finished.try_recv(), Ok(()));
    }

    #[test]
    fn progresso_e_erro_parcial_atualizam_o_catalogo_so_ao_final() {
        let (tx, rx) = mpsc::channel();
        let mut import = Import::with_events(rx);
        tx.send(Event::Progress(ScanProgress {
            scanned_files: 37,
            current_path: "pasta/a.wav".into(),
        }))
        .unwrap();
        assert!(!import.poll());
        assert!(import.busy());
        assert!(import.status.contains("37") && import.status.contains("a.wav"));

        tx.send(Event::Finished(Ok(ScanReport {
            scanned_files: 37,
            added: 36,
            failed: 1,
            first_error: Some("a.wav".into()),
            ..ScanReport::default()
        })))
        .unwrap();
        assert!(import.poll());
        assert!(!import.busy());
        assert!(import.warning && import.status.contains("a.wav"));
        assert!(!import.poll());
    }
}

#[test]
fn f5_durante_varredura_acumula_um_pedido() {
    let (_tx, rx) = mpsc::channel();
    let mut state = Import::with_events(rx);
    let config = AppConfig::from_base_dir("nao-abre-este-caminho");
    let ctx = Context::default();
    for _ in 0..100 {
        state.refresh(config.clone(), ctx.clone());
    }
    assert!(state.refresh_pending && state.scanner.is_none());
    state.closing = true;
    state.schedule(&config, &ctx);
    assert!(state.scanner.is_none());
}
