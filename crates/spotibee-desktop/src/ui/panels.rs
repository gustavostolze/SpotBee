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
    covers: [bool; 3],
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
            covers: [false; 3],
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

    pub(super) fn covers(&mut self) -> &mut bool {
        &mut self.covers[self.profile.unwrap_or_default()]
    }

    fn reset_layout(&mut self) {
        self.covers.fill(false);
        self.tables = Default::default();
        self.profiles.fill(None);
        self.profile = None;
    }

    pub(super) fn inspect(&mut self) {
        self.queue = false;
        self.right.open = true;
        self.left.dismiss();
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

/// Destinos do trilho e do painel usam os mesmos alvos de clique e desenho.
pub(super) struct Navigation {
    pub large: bool,
    pub home: Rect,
    pub menu: Rect,
    pub music: Rect,
    pub artists: Rect,
    pub albums: Rect,
    pub favorites: Rect,
    pub folders: Rect,
    pub import: Rect,
    pub add: Option<Rect>,
}

impl Navigation {
    pub fn new(left: f32, h: f32) -> Self {
        let expanded = left >= 200.;
        let large = expanded && h >= 452.;
        let short = h < 355.;
        let first = if large {
            179.
        } else if short {
            104.
        } else {
            124.
        };
        let row = |i: f32| {
            rect(
                12.,
                first + i * if short { 42. } else { 45. },
                left - 24.,
                41.,
            )
        };
        let favorites = row(3.);
        let menu = rect(
            18.,
            if large {
                128.
            } else if short {
                62.
            } else {
                75.
            },
            36.,
            36.,
        );
        let add = if large {
            Some(rect(left - 54., 368., 32., 32.))
        } else if expanded {
            Some(rect(left - 48., 17., 32., 32.))
        } else if h >= 396. {
            Some(rect(20., 311., 32., 32.))
        } else {
            None
        };
        let top = h - if short { 48. } else { 50. };
        let paired = top < if large { 448. } else { 390. };
        let (folders, import) = if paired {
            (rect(2., top, 32., 41.), rect(36., top, left - 38., 41.))
        } else {
            (
                rect(12., top - 45., left - 24., 41.),
                rect(12., top, left - 24., 41.),
            )
        };
        Self {
            large,
            home: rect(
                10.,
                8.,
                left - if expanded && !large { 62. } else { 20. },
                menu.top() - 10.,
            ),
            menu,
            music: row(0.),
            artists: row(1.),
            albums: row(2.),
            favorites,
            folders,
            import,
            add,
        }
    }
}

fn button(ui: &Ui, area: Rect, key: &str, active: bool) -> Response {
    let r = hit(ui, area, key).on_hover_text(key);
    if r.hovered() || active || key == "Biblioteca" {
        ui.painter()
            .rect_filled(area, 6., if r.hovered() { LINE } else { SEARCH });
    }
    focus_outline(ui, &r, area);
    r
}

fn pin(ui: &Ui, side: &mut Side, area: Rect, key: &str) {
    let r = button(ui, area, key, side.pinned);
    pin_icon(ui, area, side.pinned);
    if r.clicked() {
        side.pinned = !side.pinned;
    }
}

pub(super) fn pin_icon(ui: &Ui, area: Rect, pinned: bool) {
    let p = area.center();
    let stroke = Stroke::new(1.8, if pinned { GOLD } else { SUB });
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
}
fn resize(ui: &Ui, side: &mut Side, x: f32, h: f32, right: bool) {
    let r = ui
        .interact(
            rect(x - 4., 0., 8., h),
            ui.make_persistent_id(("resize", right)),
            Sense::drag(),
        )
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let name = if right {
        "Largura do painel direito (px)"
    } else {
        "Largura da biblioteca (px)"
    };
    r.widget_info(|| WidgetInfo::slider(true, side.width.round() as f64, name));
    let mut delta = r.drag_delta().x;
    if r.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        delta += ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                -8.
            } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                8.
            } else {
                0.
            }
        });
    }
    let highlight = r.hovered() || r.dragged() || r.has_focus();
    ui.painter().rect_filled(
        rect(x, 0., if highlight { 2. } else { 1. }, h),
        0.,
        if highlight { GOLD } else { LINE },
    );
    if delta != 0. {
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
        let navigation = Navigation::new(nav, h);
        self.nav(&mut panel, nav, &navigation);
        let toggle = navigation.menu;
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
            if ui
                .add_enabled(
                    !self.catalog.smart_busy,
                    Button::new("Nova playlist inteligente"),
                )
                .clicked()
            {
                self.catalog.smart = Some(Default::default());
                ui.close();
            }
            if ui.button("Nova playlist").clicked() {
                self.catalog.picker(true, None);
                ui.close();
            }
            if ui.button("Áudio…").clicked() {
                self.open_audio();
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
                    "Alt+Enter · Ver detalhes da seleção",
                    "F11 · Tela cheia",
                ] {
                    ui.label(hint);
                }
            });
        });
        for y in [-6., 0., 6.] {
            let y = toggle.center().y + y;
            ui.painter()
                .line_segment([pos2(27., y), pos2(45., y)], Stroke::new(1.8, SUB));
        }
        if nav < 200. && !self.panels.left.open {
            Popup::menu(&left)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_width(213.);
                    ui.horizontal(|ui| {
                        self.cover_toggle(ui);
                        if ui.button("Biblioteca").clicked() {
                            self.panels.manual_left = true;
                            self.panels.left.toggle(&mut self.panels.right);
                            ui.close();
                        }
                        if ui.button("×").clicked() {
                            ui.close();
                        }
                    });
                    self.side_list(ui, 148.);
                });
        } else if left.clicked() {
            self.panels.manual_left = true;
            self.panels.left.toggle(&mut self.panels.right);
        }
        if nav >= 200. {
            let pinned = self.panels.left.pinned;
            pin(
                ui,
                &mut self.panels.left,
                rect(nav - 46., toggle.top(), 36., 36.),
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
    fn capas_por_perfil_sobrevivem_a_reabertura() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = tmp.path().join("library.db");
        let mut p = Panels::default();
        p.switch(900.);
        *p.covers() = true;
        p.switch(480.);
        assert!(!*p.covers());
        p.save(&db)?;
        let mut p = Panels::load(&db);
        p.switch(900.);
        assert!(*p.covers());
        p.reset_layout();
        p.switch(900.);
        assert!(!*p.covers());
        Ok(())
    }

    #[test]
    fn trilho_mantem_destinos_separados_durante_redimensionamento() {
        for width in [72., 136., 204., 340.] {
            for height in 324..=710 {
                let nav = Navigation::new(width, height as f32);
                let mut areas = vec![
                    nav.home,
                    nav.menu,
                    nav.music,
                    nav.artists,
                    nav.albums,
                    nav.favorites,
                    nav.folders,
                    nav.import,
                ];
                areas.extend(nav.add);
                for (i, r) in areas.iter().enumerate() {
                    assert!(r.bottom() <= height as f32 && r.right() <= width);
                    assert!(
                        areas[..i].iter().all(|a| !a.intersects(*r)),
                        "{width} × {height} {r:?}"
                    );
                }
            }
        }
    }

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
    fn setas_redimensionam_divisores_focados_em_sentidos_opostos() {
        for right in [false, true] {
            let ctx = Context::default();
            let mut side = Side::new(300., true);
            for key in [None, Some(Key::ArrowRight)] {
                let events = key
                    .into_iter()
                    .map(|key| Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        physical_key: None,
                        modifiers: Modifiers::NONE,
                    })
                    .collect();
                ctx.run_ui(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let id = ui.make_persistent_id(("resize", right));
                        ui.memory_mut(|m| m.request_focus(id));
                        resize(ui, &mut side, 300., 650., right);
                    },
                )
                .drop_without_applying_deltas();
            }
            assert_eq!(side.width, if right { 292. } else { 308. });
        }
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
