use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use spotibee_core::{
    FailureKind, PlaybackSnapshot, PlaybackState, PlaybackStatus, PlayerController, PlayerEvent,
    RepeatMode, SessionQueue,
};

use crate::format::{format_duration, truncate_chars};

const POLL_INTERVAL: Duration = Duration::from_millis(60);
const SEEK_STEP_MS: i64 = 5_000;
const VOLUME_STEP: f32 = 0.05;

struct RawModeGuard {
    active: bool,
}

impl RawModeGuard {
    fn enter() -> Self {
        let active = io::stdin().is_terminal() && terminal::enable_raw_mode().is_ok();
        Self { active }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = terminal::disable_raw_mode();
        }
    }
}

pub fn list_outputs() -> Result<()> {
    let outputs = PlayerController::output_devices()?;
    anyhow::ensure!(!outputs.is_empty(), "Nenhuma saída disponível");
    for d in outputs {
        println!(
            "{}  {}{}",
            d.id,
            d.name,
            if d.system_default { " (padrão)" } else { "" }
        );
        if d.formats.is_empty() {
            println!("  Sem configuração compatível disponível");
        }
        for f in d.formats {
            println!(
                "  {} · {} canal(is) · {}–{} Hz",
                f.sample_type, f.channels, f.min_rate, f.max_rate
            );
        }
    }
    Ok(())
}

/// Executa o loop interativo leve do player no terminal (sem framework TUI).
pub fn run_player_loop(
    queue: &SessionQueue,
    controller: &PlayerController,
    shuffle: bool,
) -> Result<()> {
    let is_tty = io::stdout().is_terminal() && io::stdin().is_terminal();
    let _raw_guard = RawModeGuard::enter();

    if is_tty {
        println!(
            "Controles: [Space] Pausar  [←/→] ±5s  [+/-] Volume  [0] Reiniciar  [n/p] Faixa  [r] Repeat  [g] ReplayGain  [e] Recarregar EQ  [o] Saída  [d] Padrão  [t] Tentar novamente  [q] Sair\r"
        );
    }

    let mut choosing = None::<Vec<spotibee_core::OutputDevice>>;
    let mut digits = String::new();
    let mut last_rendered = String::new();
    let mut starts = spotibee_core::StartCursor::default();
    let mut started = false;
    let mut exit_requested = false;
    let mut fatal_error: Option<String> = None;

    while !exit_requested {
        while let Some(ev) = controller.try_recv_event()? {
            match ev {
                PlayerEvent::TrackChanged { start, track, .. } => {
                    record_start(
                        queue,
                        controller,
                        shuffle,
                        &mut starts,
                        &mut started,
                        start,
                        track.id,
                    )?;
                }
                PlayerEvent::PlaybackEnded => {
                    exit_requested = true;
                }
                PlayerEvent::Error(msg) => {
                    let needs_action = matches!(
                        msg.kind,
                        FailureKind::Seek
                            | FailureKind::OutputRestored
                            | FailureKind::OutputUnavailable
                    );
                    if needs_action && started {
                        queue.save_state(&playback_state(&controller.snapshot(), shuffle))?;
                    }
                    if msg.recoverable && (is_tty || (started && !needs_action)) {
                        eprintln!("{}", msg.message);
                        continue;
                    }
                    fatal_error = Some(msg.message);
                    exit_requested = true;
                }
                PlayerEvent::QueueChanged
                | PlayerEvent::StateChanged(_)
                | PlayerEvent::QueuePage { .. } => {}
            }
        }

        if exit_requested {
            break;
        }

        let snap = controller.snapshot();
        if is_tty {
            let mut line = render_status_line(&snap);
            let status = controller.output_status();
            if let Some(active) = &status.active {
                line.push_str(&format!(
                    " · {} [{}] {} Hz {}",
                    active.name, active.id, status.rate, status.sample_type
                ));
            }
            let report = controller.replay_gain();
            if report.selected != spotibee_core::GainMode::Off || report.moving {
                line.push_str(&format!(" · {report}"));
            }
            let eq = controller.equalizer();
            let clipped = controller.output_metrics().clipped_samples;
            if eq.requested.enabled || eq.active.enabled || eq.target.is_some() || clipped > 0 {
                line.push_str(&format!(
                    " · {} · {clipped} amostras limitadas",
                    eq.describe(snap.volume)
                ));
            }
            if line != last_rendered {
                let _ = write!(io::stdout(), "\r{line}\x1b[K");
                let _ = io::stdout().flush();
                last_rendered = line;
            }
        }

        if io::stdin().is_terminal() && event::poll(POLL_INTERVAL)? {
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                if let Some(devices) = &choosing {
                    match key.code {
                        KeyCode::Char(c) if c.is_ascii_digit() && digits.len() < 6 => {
                            digits.push(c)
                        }
                        KeyCode::Backspace => {
                            digits.pop();
                        }
                        KeyCode::Enter => {
                            if let Some(device) = digits
                                .parse::<usize>()
                                .ok()
                                .and_then(|n| n.checked_sub(1))
                                .and_then(|i| devices.get(i))
                            {
                                controller.select_output(Some(&device.id))?;
                            }
                            choosing = None;
                        }
                        KeyCode::Esc => choosing = None,
                        _ => {}
                    }
                    println!("\rSaída escolhida {}\r", digits);
                    last_rendered.clear();
                    continue;
                }
                match key.code {
                    KeyCode::Char('e') => match queue.eq_preference() {
                        Ok(pref) => {
                            controller.set_equalizer(pref.settings)?;
                            println!("\r{}", pref.label());
                        }
                        Err(err) => eprintln!("{err}"),
                    },
                    KeyCode::Char('g') => {
                        use spotibee_core::GainMode::*;
                        let next = match controller.replay_gain().selected {
                            Off => Track,
                            Track => Album,
                            Album => Off,
                        };
                        if let Err(err) = queue
                            .save_gain(next)
                            .and_then(|()| controller.set_replay_gain(next))
                        {
                            eprintln!("Falha ao ajustar ReplayGain. {err}");
                        }
                    }
                    KeyCode::Char('t') => controller.retry_output()?,
                    KeyCode::Char('d') => controller.select_output(None)?,
                    KeyCode::Char('o') => {
                        let devices = PlayerController::output_devices()?;
                        for (i, d) in devices.iter().enumerate() {
                            println!("\r{}  {} [{}]\r", i + 1, d.name, d.id);
                        }
                        println!("\rDigite o número e Enter ou Esc para cancelar\r");
                        digits.clear();
                        choosing = Some(devices);
                    }
                    KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => {
                        exit_requested = true;
                    }
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        exit_requested = true;
                    }
                    KeyCode::Char(' ') => {
                        controller.toggle_pause()?;
                    }
                    KeyCode::Char('0') => {
                        controller.seek_ms(0)?;
                    }
                    KeyCode::Right => {
                        controller.seek_relative_ms(SEEK_STEP_MS)?;
                    }
                    KeyCode::Left => {
                        controller.seek_relative_ms(-SEEK_STEP_MS)?;
                    }
                    KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Up => {
                        let next_vol = (snap.volume + VOLUME_STEP).min(1.5);
                        controller.set_volume(next_vol)?;
                    }
                    KeyCode::Char('-') | KeyCode::Down => {
                        let next_vol = (snap.volume - VOLUME_STEP).max(0.0);
                        controller.set_volume(next_vol)?;
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') => {
                        controller.next()?;
                    }
                    KeyCode::Char('p') | KeyCode::Char('P') => {
                        controller.previous()?;
                    }
                    KeyCode::Char('r') | KeyCode::Char('R') => {
                        let next_mode = match snap.repeat_mode {
                            RepeatMode::Off => RepeatMode::All,
                            RepeatMode::All => RepeatMode::One,
                            RepeatMode::One => RepeatMode::Off,
                        };
                        controller.set_repeat_mode(next_mode)?;
                    }
                    _ => {}
                }
            }
        } else {
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    let ended = controller.freeze_at_exit()?;
    while let Some(event) = controller.try_recv_event()? {
        match event {
            PlayerEvent::TrackChanged { start, track, .. } => record_start(
                queue,
                controller,
                shuffle,
                &mut starts,
                &mut started,
                start,
                track.id,
            )?,
            PlayerEvent::Error(err) if !err.recoverable => fatal_error = Some(err.message),
            _ => {}
        }
    }
    let final_snap = controller.snapshot();
    let _ = controller.stop();

    if is_tty {
        let _ = write!(io::stdout(), "\r\n");
        let _ = io::stdout().flush();
    }

    if let Some(err_msg) = fatal_error {
        anyhow::bail!("{err_msg}");
    }

    if started {
        queue.save_at_exit(&playback_state(&final_snap, shuffle), ended)?;
    }
    Ok(())
}

fn record_start(
    queue: &SessionQueue,
    controller: &PlayerController,
    shuffle: bool,
    starts: &mut spotibee_core::StartCursor,
    started: &mut bool,
    start: spotibee_core::PlaybackStart,
    track_id: i64,
) -> Result<()> {
    let queue_index = start.index;
    if !starts.accept(start) {
        return Ok(());
    }
    if !*started {
        let mut state = playback_state(&controller.snapshot(), shuffle);
        // Uma faixa curta pode ter acabado antes do consumo do evento.
        if state.current_position != Some(queue_index) {
            state.current_position = Some(queue_index);
            state.seek_ms = 0;
        }
        queue.confirm(&state)?;
        *started = true;
    }
    Ok(queue.record_play(track_id)?)
}

fn playback_state(final_snap: &PlaybackSnapshot, shuffle: bool) -> PlaybackState {
    PlaybackState {
        current_position: final_snap.queue_index,
        seek_ms: final_snap.position_ms,
        volume: final_snap.volume,
        repeat_mode: final_snap.repeat_mode,
        shuffle,
    }
}

fn render_status_line(snap: &PlaybackSnapshot) -> String {
    let icon = match snap.status {
        PlaybackStatus::Playing => "▶",
        PlaybackStatus::Paused => "⏸",
        PlaybackStatus::Stopped => "■",
    };

    let track_label = match &snap.current_track {
        Some(track) => match &track.artist {
            Some(artist) => format!("{artist} - {}", track.title),
            None => track.title.clone(),
        },
        None => "Carregando...".to_string(),
    };

    let bar = render_progress_bar(snap.position_ms, snap.duration_ms, 18);
    let vol_pct = (snap.volume * 100.0).round() as u32;
    let queue_pos = match snap.queue_index {
        Some(idx) if snap.queue_len > 0 => format!("{}/{}", idx + 1, snap.queue_len),
        _ => "0/0".to_string(),
    };
    let repeat_tag = match snap.repeat_mode {
        RepeatMode::Off => "",
        RepeatMode::All => " [Rep:All]",
        RepeatMode::One => " [Rep:1]",
    };

    format!(
        "[{icon}] {:<30} {} / {} [{bar}] Vol:{vol_pct:>3}% ({queue_pos}){repeat_tag}",
        truncate_chars(&track_label, 30),
        format_duration(snap.position_ms),
        format_duration(snap.duration_ms),
    )
}

fn render_progress_bar(pos_ms: u64, dur_ms: u64, width: usize) -> String {
    if dur_ms == 0 || width == 0 {
        return "░".repeat(width);
    }
    let ratio = (pos_ms.min(dur_ms) as f64) / (dur_ms as f64);
    let filled = ((ratio * width as f64).round() as usize).min(width);
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}
