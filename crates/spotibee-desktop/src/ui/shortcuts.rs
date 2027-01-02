use eframe::egui::*;

use crate::App;

use super::transport::Action;

fn seek_step(shift: bool) -> i64 {
    if shift { 15_000 } else { 5_000 }
}

fn key_action(key: Key, modifiers: Modifiers) -> Option<Action> {
    use Key::*;

    if modifiers.matches_exact(Modifiers::CTRL) {
        return match key {
            ArrowLeft => Some(Action::Previous),
            ArrowRight => Some(Action::Next),
            ArrowUp => Some(Action::Volume(1)),
            ArrowDown => Some(Action::Volume(-1)),
            _ => None,
        };
    }
    if modifiers.any() && !modifiers.matches_exact(Modifiers::SHIFT) {
        return None;
    }
    match key {
        Space if !modifiers.shift => Some(Action::Toggle),
        ArrowLeft => Some(Action::Seek(-seek_step(modifiers.shift))),
        ArrowRight => Some(Action::Seek(seek_step(modifiers.shift))),
        _ => None,
    }
}

pub(super) fn fullscreen(ctx: &Context) {
    let command = ctx.input_mut(|i| {
        if !i.focused {
            return None;
        }
        let active = i.viewport().fullscreen.unwrap_or(false);
        if i.events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::F11,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                    ..
                }
            )
        }) && i.consume_key(Modifiers::NONE, Key::F11)
        {
            Some(!active)
        } else if active && i.consume_key(Modifiers::NONE, Key::Escape) {
            Some(false)
        } else {
            None
        }
    });
    if let Some(enabled) = command {
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(enabled));
    }
}

pub(super) fn overlay_open(ctx: &Context) -> bool {
    ctx.any_popup_open() || Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer().is_some())
}

pub(super) struct Keyboard {
    blocked: bool,
    had_focus: bool,
}

impl Keyboard {
    pub(super) fn before_widgets(ctx: &Context, dialog: bool) -> Self {
        if !ctx.input(|i| {
            i.events
                .iter()
                .any(|event| matches!(event, Event::Key { pressed: true, .. }))
        }) {
            return Self {
                blocked: true,
                had_focus: false,
            };
        }
        let editing = ctx.text_edit_focused();
        let active = ctx.input(|i| i.focused) && !dialog;
        let had_focus = ctx.egui_wants_keyboard_input();
        if had_focus && !editing {
            // O egui transforma Espaço/Enter em clique sem consumir o evento.
            // Uma tecla mantida não deve reativar a linha ou botão a cada quadro.
            ctx.input_mut(|i| {
                i.events.retain(|event| {
                    !matches!(event,
                        Event::Key { key: Key::Space | Key::Enter, pressed: true, repeat, .. }
                            if *repeat || !active
                    )
                });
            });
        }
        Self {
            blocked: !active || editing || overlay_open(ctx),
            had_focus,
        }
    }

    pub(super) fn list_key(&self, ctx: &Context) -> Option<Key> {
        if self.blocked || self.had_focus {
            return None;
        }
        ctx.input_mut(|i| {
            for key in [Key::ArrowDown, Key::ArrowUp] {
                if i.consume_key(Modifiers::SHIFT, key) {
                    return Some(key);
                }
            }
            [Key::Enter, Key::ArrowDown, Key::ArrowUp]
                .into_iter()
                .find(|&key| {
                    i.events.iter().any(|event| {
                        matches!(event,
                            Event::Key {key: k, modifiers, pressed: true, repeat, ..}
                            if *k == key && !modifiers.any() && (!repeat || key != Key::Enter)
                        )
                    }) && i.consume_key(Modifiers::NONE, key)
                })
        })
    }

    fn consume(self, ui: &Ui) -> Vec<Action> {
        let mut actions = Vec::new();
        let ctx = ui.ctx();
        if self.blocked || ctx.text_edit_focused() || overlay_open(ctx) {
            return actions;
        }
        let focus = ctx.memory(|m| m.focused());
        let volume = focus == Some(ui.make_persistent_id("volume"));
        if volume || focus == Some(ui.make_persistent_id("seek")) {
            ctx.input_mut(|i| {
                if i.modifiers.any() {
                    return;
                }
                for (key, sign) in [
                    (Key::ArrowLeft, -1),
                    (Key::ArrowDown, -1),
                    (Key::ArrowRight, 1),
                    (Key::ArrowUp, 1),
                ] {
                    if i.consume_key(Modifiers::NONE, key) {
                        actions.push(if volume {
                            Action::Volume(sign)
                        } else {
                            Action::Seek(i64::from(sign) * 5000)
                        });
                    }
                }
            });
            return actions;
        }
        let navigating = self.had_focus || focus.is_some();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                // Preserva a ativação e a navegação direcional do egui.
                // Ctrl + setas fica disponível se o controle não o consumiu.
                if navigating && !modifiers.ctrl {
                    return true;
                }
                let Some(action) = key_action(*key, *modifiers) else {
                    return true;
                };
                if !repeat || matches!(action, Action::Volume(_)) {
                    actions.push(action);
                }
                false
            });
        });
        actions
    }
}

#[derive(Default)]
pub(crate) struct Wheel {
    pub(super) progress: Option<Rect>,
    pub(super) volume: Option<Rect>,
    gesture: Option<Action>,
    fraction: f32,
    last_event: f64,
    last_step: Option<f64>,
    seek_ms: i64,
    volume_steps: i32,
}

impl Wheel {
    // Antes de o egui suavizar a roda e converter Shift + roda no eixo X,
    // retire somente os eventos sobre as áreas desenhadas no último quadro.
    pub(crate) fn capture(&mut self, ctx: &Context, input: &mut RawInput, dialog: bool) {
        if !input
            .events
            .iter()
            .any(|event| matches!(event, Event::MouseWheel { .. }))
        {
            return;
        }
        if !input.focused || dialog || overlay_open(ctx) || ctx.egui_is_using_pointer() {
            self.gesture = None;
            return;
        }
        let mut pointer = ctx.pointer_hover_pos();
        let time = input.time.unwrap_or_else(|| ctx.input(|i| i.time));
        input.events.retain(|event| {
            match event {
                Event::PointerMoved(pos) => pointer = Some(*pos),
                Event::PointerGone | Event::PointerButton { .. } => pointer = None,
                Event::MouseWheel {
                    delta,
                    unit,
                    modifiers,
                    source,
                    phase,
                } => {
                    if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                        self.gesture = None;
                        return true;
                    }
                    let Some(pos) = pointer else { return true };
                    let shift = modifiers.matches_exact(Modifiers::SHIFT);
                    if modifiers.any() && !shift {
                        return true;
                    }
                    let amount = if shift && delta.y == 0. {
                        delta.x
                    } else {
                        delta.y
                    };
                    if amount == 0. || !amount.is_finite() {
                        return true;
                    }
                    let direction = amount.signum() as i32;
                    let step = if self.progress.is_some_and(|r| r.contains(pos)) {
                        Action::Seek(seek_step(shift) * i64::from(direction))
                    } else if self.volume.is_some_and(|r| r.contains(pos)) {
                        Action::Volume(direction)
                    } else {
                        self.gesture = None;
                        return true;
                    };
                    if *source != MouseWheelSource::Momentum {
                        self.accumulate(step, *unit, amount, time);
                    }
                    return false;
                }
                _ => {}
            }
            true
        });
    }

    fn accumulate(&mut self, step: Action, unit: MouseWheelUnit, amount: f32, time: f64) {
        const GESTURE_TIMEOUT: f64 = 0.2;
        const STEP_INTERVAL: f64 = 0.08;

        if self.gesture != Some(step) || time - self.last_event > GESTURE_TIMEOUT {
            self.gesture = Some(step);
            self.fraction = 0.;
            self.last_step = None;
        }
        self.last_event = time;
        // Uma linha equivale a 40 pontos no egui nativo. Limite gestos
        // contínuos sem programar repaints depois que o movimento parar.
        let precise = unit == MouseWheelUnit::Point || amount.fract() != 0.;
        self.fraction += match unit {
            MouseWheelUnit::Point => amount.abs() / 40.,
            MouseWheelUnit::Line => amount.abs(),
            MouseWheelUnit::Page => 1.,
        };
        if self.fraction < 1. {
            return;
        }
        self.fraction = self.fraction.fract();
        // X11 pode entregar pressão e soltura da roda no mesmo quadro.
        if self
            .last_step
            .is_some_and(|last| time == last || (precise && time - last < STEP_INTERVAL))
        {
            return;
        }
        self.last_step = Some(time);
        match step {
            Action::Seek(ms) => self.seek_ms += ms,
            Action::Volume(delta) => self.volume_steps += delta,
            _ => {}
        }
    }
}

impl App {
    pub(super) fn shortcuts(&mut self, ui: &Ui, keyboard: Keyboard) {
        let seek = std::mem::take(&mut self.wheel.seek_ms);
        let volume = std::mem::take(&mut self.wheel.volume_steps);
        if self.import.choosing_folder()
            || ((seek != 0 || volume != 0) && overlay_open(ui.ctx()))
            || ui.ctx().dragged_id().is_some()
            || ui.ctx().drag_stopped_id().is_some()
            || self.player.seek_preview.is_some()
        {
            return;
        }
        if seek != 0 {
            self.perform(Action::Seek(seek));
        }
        if volume != 0 {
            self.perform(Action::Volume(volume));
        }
        for action in keyboard.consume(ui) {
            self.perform(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{GOLD, focus_outline, hit, rect};
    use Key::*;

    #[test]
    fn icone_de_importacao_tem_nome_na_arvore_acessivel() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let output = ctx.run_ui(RawInput::default(), |ui| {
            hit(ui, rect(15., 15., 40., 40.), "import");
        });
        assert!(
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .is_some_and(|tree| tree
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("Importar pasta")))
        );
        output.drop_without_applying_deltas();
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        }
    }

    fn frame(ctx: &Context, input: RawInput, draw: impl FnMut(&mut Ui)) {
        ctx.run_ui(input, draw).drop_without_applying_deltas();
    }

    fn input(events: Vec<Event>) -> RawInput {
        RawInput {
            events,
            ..Default::default()
        }
    }

    #[test]
    fn tela_cheia_respeita_estado_da_janela_e_modificadores() {
        for (active, key, modifiers, expected) in [
            (false, F11, Modifiers::NONE, Some(true)),
            (true, F11, Modifiers::NONE, Some(false)),
            (true, Escape, Modifiers::NONE, Some(false)),
            (false, Escape, Modifiers::NONE, None),
            (false, F11, Modifiers::CTRL, None),
        ] {
            let ctx = Context::default();
            let mut raw = input(vec![press(key, modifiers)]);
            raw.viewports
                .entry(ViewportId::ROOT)
                .or_default()
                .fullscreen = Some(active);
            let output = ctx.run_ui(raw, |ui| fullscreen(ui.ctx()));
            let state = output.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .find_map(|command| {
                    if let ViewportCommand::Fullscreen(value) = command {
                        Some(*value)
                    } else {
                        None
                    }
                });
            assert_eq!(state, expected);
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn mapeia_apenas_combinacoes_exatas() {
        use Action::*;
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        for (key, modifiers, action) in [
            (Space, Modifiers::NONE, Toggle),
            (ArrowLeft, Modifiers::NONE, Seek(-5_000)),
            (ArrowRight, Modifiers::NONE, Seek(5_000)),
            (ArrowLeft, Modifiers::SHIFT, Seek(-15_000)),
            (ArrowRight, Modifiers::SHIFT, Seek(15_000)),
            (ArrowLeft, ctrl, Previous),
            (ArrowRight, ctrl, Next),
            (ArrowUp, ctrl, Volume(1)),
            (ArrowDown, ctrl, Volume(-1)),
        ] {
            assert_eq!(key_action(key, modifiers), Some(action));
        }
        for (key, modifiers) in [
            (Space, Modifiers::SHIFT),
            (ArrowLeft, Modifiers::ALT),
            (ArrowRight, Modifiers::CTRL | Modifiers::SHIFT),
            (ArrowUp, Modifiers::NONE),
            (ArrowDown, Modifiers::SHIFT),
        ] {
            assert_eq!(key_action(key, modifiers), None);
        }
    }

    #[test]
    fn consome_uma_vez_e_preserva_eventos_dos_outros_controles() {
        let ctx = Context::default();
        let events = vec![
            press(Space, Modifiers::NONE),
            press(ArrowRight, Modifiers::CTRL),
            press(ArrowUp, Modifiers::NONE),
            press(ArrowLeft, Modifiers::SHIFT),
        ];
        let mut actions = Vec::new();
        // Sem soltar as teclas, a segunda passagem representa autorrepetição.
        for _ in 0..2 {
            frame(&ctx, input(events.clone()), |ui| {
                let keyboard = Keyboard::before_widgets(&ctx, false);
                assert!(ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, ArrowLeft)));
                actions.extend(keyboard.consume(ui));
                assert!(ui.input(|i| i.key_pressed(ArrowUp) && !i.key_pressed(Space)));
            });
        }
        assert_eq!(actions, [Action::Toggle, Action::Next]);
    }

    #[test]
    fn busca_recebe_espaco_selecao_e_navegacao_sem_atalhos() {
        let ctx = Context::default();
        let mut text = String::from("um dois");
        frame(&ctx, RawInput::default(), |ui| {
            ui.text_edit_singleline(&mut text).request_focus();
        });
        let events = vec![
            press(End, Modifiers::NONE),
            press(Space, Modifiers::NONE),
            Event::Text(" ".into()),
            press(ArrowLeft, Modifiers::SHIFT),
            press(ArrowRight, Modifiers::CTRL | Modifiers::COMMAND),
            press(ArrowUp, Modifiers::CTRL),
        ];
        frame(&ctx, input(events), |ui| {
            let keyboard = Keyboard::before_widgets(&ctx, false);
            let field = ui.text_edit_singleline(&mut text);
            assert!(field.has_focus());
            assert!(keyboard.consume(ui).is_empty());
        });
        assert_eq!(text, "um dois ");
    }

    #[test]
    fn tab_mostra_o_foco_e_espaco_ativa_apenas_o_botao_destacado() {
        let ctx = Context::default();
        let music = rect(12., 124., 180., 41.);
        let import = music.translate(vec2(0., 46.));
        let mut clicks = Vec::new();
        let mut draw = |events| {
            let output = ctx.run_ui(input(events), |ui| {
                let keyboard = Keyboard::before_widgets(&ctx, false);
                for (area, key) in [(music, "music"), (import, "import")] {
                    let response = hit(ui, area, key);
                    focus_outline(ui, &response, area);
                    if response.clicked() {
                        clicks.push(key);
                    }
                }
                assert!(keyboard.consume(ui).is_empty());
            });
            let outline = output.shapes.iter().find_map(|s| match &s.shape {
                Shape::Rect(r) if r.stroke.color == GOLD => Some(r.rect),
                _ => None,
            });
            output.drop_without_applying_deltas();
            outline
        };

        assert_eq!(draw(vec![]), None);
        assert_eq!(draw(vec![press(Tab, Modifiers::NONE)]), Some(music));
        assert_eq!(draw(vec![press(Tab, Modifiers::NONE)]), Some(import));
        draw(vec![press(Tab, Modifiers::SHIFT)]);
        assert_eq!(draw(vec![]), Some(music));
        assert_eq!(draw(vec![press(Space, Modifiers::NONE)]), Some(music));
        assert_eq!(draw(vec![press(Escape, Modifiers::NONE)]), None);
        assert_eq!(clicks, ["music"]);
    }

    #[test]
    fn botao_focado_ativa_uma_vez_e_deixa_ctrl_livre() {
        let ctx = Context::default();
        frame(&ctx, RawInput::default(), |ui| {
            ui.button("Teste").request_focus();
        });
        let mut clicks = 0;
        let mut actions = Vec::new();
        for _ in 0..2 {
            let events = vec![
                press(Space, Modifiers::NONE),
                press(ArrowRight, Modifiers::NONE),
                press(ArrowLeft, Modifiers::CTRL),
            ];
            frame(&ctx, input(events), |ui| {
                let keyboard = Keyboard::before_widgets(&ctx, false);
                if ui.button("Teste").clicked() {
                    clicks += 1;
                }
                actions.extend(keyboard.consume(ui));
            });
        }
        assert_eq!(clicks, 1);
        assert_eq!(actions, [Action::Previous]);
    }

    #[test]
    fn setas_no_controle_focado_ajustam_o_proprio_valor() {
        for (key, expected) in [("volume", Action::Volume(1)), ("seek", Action::Seek(5000))] {
            frame(
                &Context::default(),
                input(vec![press(ArrowRight, Modifiers::NONE)]),
                |ui| {
                    ui.memory_mut(|m| m.request_focus(ui.make_persistent_id(key)));
                    assert_eq!(
                        Keyboard::before_widgets(ui.ctx(), false).consume(ui),
                        [expected]
                    );
                },
            );
        }
    }

    #[test]
    fn janela_inativa_dialogo_menu_modal_e_slider_tem_prioridade() {
        let keys = || input(vec![press(ArrowRight, Modifiers::CTRL)]);
        let check = |ui: &mut Ui| {
            assert!(
                Keyboard::before_widgets(ui.ctx(), false)
                    .consume(ui)
                    .is_empty()
            );
        };
        frame(
            &Context::default(),
            RawInput {
                focused: false,
                ..keys()
            },
            check,
        );
        frame(&Context::default(), keys(), |ui| {
            assert!(
                Keyboard::before_widgets(ui.ctx(), true)
                    .consume(ui)
                    .is_empty()
            );
        });
        frame(&Context::default(), keys(), |ui| {
            Popup::open_id(ui.ctx(), Id::unique("menu"));
            check(ui);
        });
        let ctx = Context::default();
        frame(&ctx, RawInput::default(), |ui| {
            Modal::new(Id::unique("modal")).show(ui.ctx(), |_| {});
        });
        frame(&ctx, keys(), check);
        frame(&Context::default(), keys(), |ui| {
            ui.memory_mut(|m| m.request_focus(ui.make_persistent_id("volume")));
            check(ui);
        });
    }

    fn scroll(delta: Vec2, unit: MouseWheelUnit, modifiers: Modifiers) -> Event {
        Event::MouseWheel {
            delta,
            unit,
            modifiers,
            source: MouseWheelSource::Unknown,
            phase: TouchPhase::Move,
        }
    }

    #[test]
    fn roda_usa_posicao_do_evento_e_nao_vaza_para_a_lista() {
        let ctx = Context::default();
        let mut wheel = Wheel {
            progress: Some(rect(50., 100., 200., 30.)),
            volume: Some(rect(300., 100., 90., 30.)),
            ..Default::default()
        };
        let line = |y| scroll(vec2(0., y), MouseWheelUnit::Line, Modifiers::NONE);
        let mut raw = input(vec![
            Event::PointerMoved(pos2(100., 110.)),
            line(1.),
            line(1.),
            Event::PointerMoved(pos2(350., 110.)),
            line(-1.),
            Event::PointerMoved(pos2(275., 110.)),
            line(1.),
            Event::PointerMoved(pos2(100., 30.)),
            line(-1.),
        ]);
        wheel.capture(&ctx, &mut raw, false);
        assert_eq!((wheel.seek_ms, wheel.volume_steps), (5_000, -1));
        assert_eq!(
            raw.events
                .iter()
                .filter(|e| matches!(e, Event::MouseWheel { .. }))
                .count(),
            2
        );

        for delta in [vec2(0., -1.), vec2(-1., 0.)] {
            let mut raw = input(vec![
                Event::PointerMoved(pos2(100., 110.)),
                scroll(delta, MouseWheelUnit::Line, Modifiers::SHIFT),
            ]);
            raw.time = Some(wheel.last_event + 0.1);
            wheel.capture(&ctx, &mut raw, false);
            assert_eq!(raw.events.len(), 1);
        }
        assert_eq!(wheel.seek_ms, -25_000);
    }

    #[test]
    fn roda_respeita_janela_dialogo_zoom_e_rolagem_horizontal() {
        let ctx = Context::default();
        let mut wheel = Wheel {
            volume: Some(rect(0., 0., 100., 30.)),
            ..Default::default()
        };
        let vertical = vec2(0., 1.);
        for (focused, dialog, delta, modifiers) in [
            (false, false, vertical, Modifiers::NONE),
            (true, true, vertical, Modifiers::NONE),
            (true, false, vertical, Modifiers::CTRL | Modifiers::COMMAND),
            (true, false, vec2(1., 0.), Modifiers::NONE),
        ] {
            let mut raw = input(vec![
                Event::PointerMoved(pos2(50., 15.)),
                scroll(delta, MouseWheelUnit::Line, modifiers),
            ]);
            raw.focused = focused;
            wheel.capture(&ctx, &mut raw, dialog);
            assert_eq!(raw.events.len(), 2);
            assert_eq!(wheel.volume_steps, 0);
        }
    }

    #[test]
    fn touchpad_agrupa_fracoes_e_limita_a_frequencia() {
        let mut wheel = Wheel::default();
        for i in 0..100 {
            wheel.accumulate(
                Action::Seek(5000),
                MouseWheelUnit::Point,
                4.,
                i as f64 / 1000.,
            );
        }
        assert_eq!(wheel.seek_ms, 10_000);
        wheel.accumulate(Action::Volume(1), MouseWheelUnit::Line, 0.5, 0.11);
        wheel.accumulate(Action::Volume(1), MouseWheelUnit::Line, 0.5, 0.5);
        assert_eq!(wheel.volume_steps, 0);
        wheel.accumulate(Action::Volume(1), MouseWheelUnit::Line, 0.5, 0.51);
        assert_eq!(wheel.volume_steps, 1);
    }
}
