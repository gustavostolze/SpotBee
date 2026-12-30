use super::*;

use serde::{Deserialize, Serialize};
use std::{fs, io};

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Side {
    open: bool,
    pinned: bool,
    width: f32,
}

impl Side {
    fn new(width: f32, expanded: bool) -> Self {
        Self {
            open: expanded,
            pinned: expanded,
            width,
        }
    }

    fn dismiss(&mut self) {
        if !self.pinned {
            self.open = false;
        }
    }

    fn toggle(&mut self, other: &mut Self) {
        self.open = !self.open;
        if self.open {
            other.dismiss();
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Profile {
    left: Side,
    right: Side,
    manual_left: bool,
    queue: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Panels {
    version: u32,
    #[serde(skip)]
    protected: bool,
    tables: [std::collections::BTreeMap<String, columns::Table>; 3],
    profiles: [Option<Profile>; 3],
    pub(crate) close_to_tray: bool,
    pub(crate) recursive: bool,
    reduced: bool,
    #[serde(skip)]
    profile: Option<usize>,
    #[serde(skip)]
    manual_left: bool,
    #[serde(skip)]
    left: Side,
    #[serde(skip)]
    right: Side,
    #[serde(skip)]
    reserved: bool,
    #[serde(skip)]
    pub(super) queue: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            version: 1,
            protected: false,
            tables: Default::default(),
            profiles: [None; 3],
            close_to_tray: true,
            recursive: true,
            profile: None,
            manual_left: false,
            left: Side::new(LEFT, false),
            right: Side::new(RIGHT, false),
            reserved: false,
            reduced: false,
            queue: false,
        }
    }
}

pub(super) struct Layout {
    pub left: f32,
    pub right: f32,
    nav: f32,
    info: f32,
}

impl Panels {
    pub(crate) fn load(db: &Path) -> Self {
        let path = db.with_file_name("desktop.json");
        let read = || -> io::Result<Self> {
            use std::io::Read;
            let file = fs::File::open(path)?;
            if file.metadata()?.len() > 65536 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let prefs: Self = serde_json::from_reader(io::BufReader::new(file.take(65536)))?;
            if prefs.version != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "versão de preferências incompatível",
                ));
            }
            Ok(prefs)
        };
        read().unwrap_or_else(|err| {
            if err.kind() != io::ErrorKind::NotFound {
                tracing::warn!(error=%err, "Usando preferências padrão");
                return Self {
                    protected: true,
                    ..Self::default()
                };
            }
            Self::default()
        })
    }

    pub(crate) fn save(&mut self, db: &Path) -> io::Result<()> {
        if self.protected || Self::load(db).protected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "preferências incompatíveis preservadas",
            ));
        }
        self.remember();
        let dir = db.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let mut file = tempfile::Builder::new()
            .prefix(".desktop.json-")
            .tempfile_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(db.with_file_name("desktop.json"))
            .map_err(|err| err.error)?;
        Ok(())
    }

    fn remember(&mut self) {
        if let Some(i) = self.profile {
            self.profiles[i] = Some(Profile {
                left: self.left,
                right: self.right,
                manual_left: self.manual_left,
                queue: self.queue,
            });
        }
    }

    fn switch(&mut self, w: f32) {
        let i = usize::from(w >= 900.) + usize::from(w >= 1280.);
        if self.profile != Some(i) {
            self.remember();
            self.profile = Some(i);
            let p = self.profiles[i].unwrap_or(Profile {
                left: Side::new(LEFT, w >= 1080.),
                right: Side::new(RIGHT, i == 2),
                manual_left: false,
                queue: false,
            });
            self.left = p.left;
            self.right = p.right;
            self.left.width = self.left.width.clamp(204., 340.);
            self.right.width = self.right.width.clamp(252., 400.);
            self.manual_left = p.manual_left;
            self.queue = p.queue;
        }
        if !self.manual_left {
            self.left = Side::new(self.left.width, w >= 1080.);
        }
    }

    pub(super) fn table(&mut self, screen: &str) -> &mut columns::Table {
        let tables = &mut self.tables[self.profile.unwrap_or_default()];
        let table = tables.entry(screen.into()).or_default();
        table.validate();
        table
    }

    fn reset_layout(&mut self) {
        self.tables = Default::default();
        self.profiles.fill(None);
        self.profile = None;
    }

    pub(super) fn toggle_queue(&mut self) {
        self.queue = !self.queue || !self.right.open;
        self.right.open = true;
        self.left.dismiss();
    }

    pub(super) fn right_reserved(&self) -> bool {
        self.reserved
    }

    pub(super) fn layout(&mut self, ui: &Ui, w: f32, h: f32) -> Layout {
        self.switch(w);
        let ctx = ui.ctx();
        if !shortcuts::overlay_open(ctx) && !ctx.text_edit_focused() {
            let escape = ((self.left.open && !self.left.pinned)
                || (self.right.open && !self.right.pinned))
                && !ctx.egui_is_using_pointer()
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            let click = ctx
                .input(|i| {
                    i.pointer
                        .primary_clicked()
                        .then(|| i.pointer.interact_pos())
                        .flatten()
                })
                .filter(|p| p.y < h);
            if escape || click.is_some_and(|p| p.x > self.left.width) {
                self.left.dismiss();
            }
            if escape || click.is_some_and(|p| p.x < w - self.right.width) {
                self.right.dismiss();
            }
        }
        let duration = if self.reduced { 0. } else { 0.16 };
        let l =
            ctx.animate_bool_with_time(ui.make_persistent_id("nav_open"), self.left.open, duration);
        let r = ctx.animate_bool_with_time(
            ui.make_persistent_id("info_open"),
            self.right.open,
            duration,
        );
        let nav = RAIL + (self.left.width - RAIL) * l;
        let info = self.right.width * r;
        let left = if self.left.pinned && w - self.left.width >= 400. {
            nav
        } else {
            RAIL
        };
        let right = if self.right.pinned && w - left - self.right.width >= 400. {
            info
        } else {
            0.
        };
        self.reserved = right >= 220.;
        Layout {
            left,
            right,
            nav,
            info,
        }
    }
}

fn button(ui: &Ui, area: Rect, key: &str, active: bool) -> Response {
    let r = hit(ui, area, key).on_hover_text(key);
    if r.hovered() || active {
        ui.painter().rect_filled(area, 6., LINE);
    }
    focus_outline(ui, &r, area);
    r
}

fn pin(ui: &Ui, side: &mut Side, area: Rect, key: &str) {
    let r = button(ui, area, key, side.pinned);
    let p = area.center();
    let stroke = Stroke::new(1.8, if side.pinned { GOLD } else { SUB });
    for (a, b) in [
        ((-5., -7.), (5., -7.)),
        ((-3., -7.), (-4., 2.)),
        ((3., -7.), (4., 2.)),
        ((-7., 2.), (7., 2.)),
        ((0., 2.), (0., 9.)),
    ] {
        ui.painter()
            .line_segment([p + vec2(a.0, a.1), p + vec2(b.0, b.1)], stroke);
    }
    if r.clicked() {
        side.pinned = !side.pinned;
    }
}

fn resize(ui: &Ui, side: &mut Side, x: f32, h: f32, right: bool) {
    let r = ui
        .interact(
            rect(x - 4., 0., 8., h),
            ui.make_persistent_id(("resize", right)),
            Sense::drag(),
        )
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let highlight = r.hovered() || r.dragged();
    ui.painter().rect_filled(
        rect(x, 0., if highlight { 2. } else { 1. }, h),
        0.,
        if highlight { GOLD } else { LINE },
    );
    if r.dragged() {
        let delta = r.drag_delta().x;
        side.width = if right {
            (side.width - delta).clamp(252., 400.)
        } else {
            (side.width + delta).clamp(204., 340.)
        };
    }
}

impl App {
    pub(super) fn draw_panels(&mut self, ui: &mut Ui, w: f32, h: f32, layout: Layout) {
        let nav = layout.nav;
        let info = layout.info;
        let area = rect(0., 0., nav, h);
        ui.interact(area, ui.make_persistent_id("nav_bg"), Sense::CLICK);
        let mut panel = ui.new_child(UiBuilder::new().max_rect(area));
        panel.set_clip_rect(area);
        self.nav(&mut panel, h, nav);
        let toggle = rect(18., 73., 36., 36.);
        let left = button(ui, toggle, "Biblioteca", self.panels.left.open);
        let left = left.on_hover_text("Botão direito ou F10 para opções");
        let options = ui.make_persistent_id("options");
        let by_key = !shortcuts::overlay_open(ui.ctx())
            && !self.import.choosing_folder()
            && ui.input_mut(|i| i.focused && i.consume_key(Modifiers::NONE, Key::F10));
        if by_key || left.secondary_clicked() {
            Popup::open_id(ui.ctx(), options);
        }
        Popup::menu(&left).id(options).open_memory(None).show(|ui| {
            let reset = ui.button("Restaurar layout padrão");
            if by_key {
                reset.request_focus();
            }
            if reset.clicked() {
                self.panels.reset_layout();
                ui.close();
            }
            if ui.button("Nova playlist").clicked() {
                self.catalog.picker(true, None);
                ui.close();
            }
            ui.menu_button("ReplayGain", |ui| {
                use spotibee_core::GainMode;
                let report = self.player.controller.replay_gain();
                for mode in [GainMode::Off, GainMode::Track, GainMode::Album] {
                    if ui
                        .selectable_label(mode == report.selected, mode.label())
                        .clicked()
                    {
                        self.catalog.save_gain(mode);
                        ui.close();
                    }
                }
                if self.player.snapshot.current_track.is_some() {
                    ui.separator();
                    ui.set_max_width(260.);
                    ui.label(report.to_string());
                }
            });
            ui.menu_button("Equalizador", |ui| {
                use spotibee_core::EqAction;
                ui.set_max_width(300.);
                let state = self.player.controller.equalizer();
                let offset = self.catalog.preset_offset;
                let mut choice = None;
                if ui
                    .button(if state.requested.enabled {
                        "Desligar"
                    } else {
                        "Ligar"
                    })
                    .clicked()
                {
                    choice = Some(EqAction::Enabled(!state.requested.enabled));
                }
                if ui.button("Restaurar Plano").clicked() {
                    choice = Some(EqAction::Flat);
                }
                eframe::egui::ScrollArea::vertical()
                    .max_height(180.)
                    .show(ui, |ui| {
                        for preset in &self.catalog.presets.items {
                            if ui.button(&preset.name).clicked() {
                                choice = Some(EqAction::Select(preset.key));
                            }
                        }
                    });
                if self.catalog.presets.invalid > 0 {
                    ui.label("Há presets inválidos ou incompatíveis.");
                }
                ui.horizontal(|ui| {
                    if offset > 0 && ui.button("Anterior").clicked() {
                        self.catalog.equalizer(None, offset.saturating_sub(100));
                    }
                    if ui.button("Atualizar").clicked() {
                        self.catalog.equalizer(None, offset);
                    }
                    if self.catalog.presets.more && ui.button("Próxima").clicked() {
                        self.catalog.equalizer(None, offset + 100);
                    }
                });
                if choice.is_some() {
                    self.catalog.equalizer(choice, offset);
                    ui.close();
                }
                ui.separator();
                ui.label(&self.catalog.eq_label);
                ui.label(state.describe(self.player.snapshot.volume));
                ui.label(format!(
                    "{} amostras limitadas",
                    self.player.controller.output_metrics().clipped_samples
                ));
            });
            ui.menu_button("Monitorar pastas", |ui| {
                self.import.monitoring(ui, &self.config)
            });
            ui.checkbox(&mut self.panels.reduced, "Reduzir movimento");
            ui.checkbox(
                &mut self.panels.close_to_tray,
                "Fechar tocando recolhe à bandeja",
            );
            if !self.window.available {
                ui.label("Sem bandeja, fechar encerra o aplicativo.");
            }
            if ui.button("Sair").clicked() {
                self.window.quit(ui.ctx());
                ui.close();
            }
            ui.menu_button("Atalhos", |ui| {
                for hint in [
                    "F5 · Atualizar biblioteca",
                    "Ctrl+K · Buscar na biblioteca",
                    "Ctrl+F · Filtrar coleção",
                    "Espaço · Reproduzir ou pausar",
                    "Esquerda e direita · 5 s, com Shift 15 s",
                    "Ctrl+Esquerda e direita · Trocar faixa",
                    "Ctrl+Cima e baixo · Volume",
                    "Ctrl+A · Selecionar tudo",
                    "Shift+F10 · Ações da seleção",
                    "Alt+Esquerda e direita · Histórico",
                ] {
                    ui.label(hint);
                }
            });
        });
        for y in [85., 91., 97.] {
            ui.painter()
                .line_segment([pos2(27., y), pos2(45., y)], Stroke::new(1.8, SUB));
        }
        if left.clicked() {
            self.panels.manual_left = true;
            self.panels.left.toggle(&mut self.panels.right);
        }
        if nav >= 200. {
            let pinned = self.panels.left.pinned;
            pin(
                ui,
                &mut self.panels.left,
                rect(nav - 46., 73., 36., 36.),
                "Fixar biblioteca",
            );
            self.panels.manual_left |= pinned != self.panels.left.pinned;
            resize(ui, &mut self.panels.left, nav, h, false);
        }
        if info > 0. {
            let area = rect(w - info, 0., info, h);
            ui.interact(area, ui.make_persistent_id("info_bg"), Sense::CLICK);
            let mut panel = ui.new_child(UiBuilder::new().max_rect(area));
            panel.set_clip_rect(area);
            if self.panels.queue {
                self.queue_panel(&mut panel, w, h, info.max(252.));
            } else {
                self.now(&panel, w, h, info.max(252.));
            }
            if info >= 240. {
                pin(
                    ui,
                    &mut self.panels.right,
                    rect(w - 87., 22., 36., 36.),
                    "Fixar painel",
                );
                resize(ui, &mut self.panels.right, w - info, h, true);
            }
        }
        let area = rect(w - 48., 22., 36., 36.);
        if button(ui, area, "Painel direito", self.panels.right.open).clicked() {
            self.panels.right.toggle(&mut self.panels.left);
        }
        icon(ui, Icon::Bars, area.shrink(5.));
        if ui.input(|i| i.pointer.any_click()) {
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporario_interrompido_nao_substitui_preferencias() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = tmp.path().join("library.db");
        let stale = tmp.path().join("desktop.json.tmp");
        fs::write(&stale, b"{")?;
        let mut panels = Panels::default();
        panels.save(&db)?;
        let mut loaded = Panels::load(&db);
        assert!(!loaded.protected);
        loaded.recursive = false;
        loaded.save(&db)?;
        assert!(!Panels::load(&db).recursive);
        assert_eq!(fs::read(stale)?, b"{");
        Ok(())
    }

    #[test]
    fn futuro_preserva_configuracao_incompativel() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = tmp.path().join("library.db");
        let path = tmp.path().join("desktop.json");
        let future = br#"{"version":2,"recursive":false,"novo":"preservar"}"#;
        fs::write(&path, future)?;
        let mut panels = Panels::load(&db);
        assert!(panels.recursive);
        assert!(panels.save(&db).is_err());
        assert_eq!(fs::read(path)?, future);
        Ok(())
    }

    #[test]
    fn perfis_retornam_apos_redimensionar_e_reabrir() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("library.db");
        let mut p = Panels::default();
        p.switch(1280.);
        p.left.width = 300.;
        p.manual_left = true;
        p.left.open = false;
        p.queue = true;
        p.switch(950.);
        assert!(!p.left.open);
        p.switch(1100.);
        assert!(p.left.open);
        p.switch(768.);
        assert!(!p.queue);
        p.right.width = 810.;
        p.save(&db)?;
        let mut p = Panels::load(&db);
        p.switch(1500.);
        assert!(p.queue && !p.left.open && p.left.pinned);
        assert_eq!(p.left.width, 300.);
        p.switch(600.);
        assert_eq!(p.right.width, 400.);
        p.reset_layout();
        p.switch(1280.);
        assert!(p.left.open && !p.queue);
        assert_eq!(p.left.width, LEFT);
        fs::write(db.with_file_name("desktop.json"), "{")?;
        assert!(Panels::load(&db).recursive);
        assert!(!db.exists());
        Ok(())
    }

    #[test]
    fn fixa_sem_roubar_espaco_e_fecha_so_o_painel_livre() {
        let mut panels = Panels::default();
        panels.left.toggle(&mut panels.right);
        panels.right.toggle(&mut panels.left);
        assert!(!panels.left.open);
        panels.right.pinned = true;
        panels.left.toggle(&mut panels.right);
        assert!(panels.right.open);
        panels.right.dismiss();
        assert!(panels.right.open);
    }

    #[test]
    fn movimento_reduzido_recolhe_sem_quadros_intermediarios() {
        let ctx = Context::default();
        let mut panels = Panels {
            reduced: true,
            ..Default::default()
        };
        for open in [true, false] {
            ctx.run_ui(RawInput::default(), |ui| {
                panels.switch(1280.);
                panels.right.open = open;
                let layout = panels.layout(ui, 1280., 700.);
                assert_eq!(layout.info, if open { RIGHT } else { 0. });
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn esc_dispensa_sobreposicao_e_animacao_termina() {
        let ctx = Context::default();
        let mut panels = Panels::default();
        for i in 0..10 {
            let events = if i == 5 {
                vec![Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    physical_key: None,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]
            } else {
                vec![]
            };
            let output = ctx.run_ui(
                RawInput {
                    time: Some(i as f64 * 0.2),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let layout = panels.layout(ui, 768., 1180.);
                    assert_eq!((layout.left, layout.right), (RAIL, 0.));
                    if i == 0 {
                        panels.right.open = true;
                    }
                    if i == 4 {
                        assert_eq!(layout.info, RIGHT);
                    }
                    if i == 9 {
                        assert_eq!(layout.info, 0.);
                    }
                },
            );
            if i == 9 {
                assert!(!ctx.has_requested_repaint());
            }
            output.drop_without_applying_deltas();
        }
    }
}
