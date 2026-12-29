use super::*;
use souvlaki::{
    MediaControlEvent as Event, MediaMetadata, MediaPlayback, MediaPosition, SeekDirection,
};
use std::time::Duration;

fn command(event: Event) -> Option<Control> {
    Some(match event {
        Event::Play => Control::Play,
        Event::Toggle => Control::Toggle,
        Event::Pause => Control::Pause,
        Event::Next => Control::Next,
        Event::Previous => Control::Previous,
        Event::Stop => Control::Stop,
        Event::Seek(SeekDirection::Forward) => Control::Seek(5000),
        Event::Seek(SeekDirection::Backward) => Control::Seek(-5000),
        Event::SeekBy(dir, delta) => {
            let ms = i64::try_from(delta.as_millis()).unwrap_or(i64::MAX);
            Control::Seek(if dir == SeekDirection::Forward {
                ms
            } else {
                -ms
            })
        }
        Event::SetPosition(MediaPosition(pos)) => {
            Control::Position(u64::try_from(pos.as_millis()).ok()?)
        }
        Event::Raise => Control::Raise,
        Event::Quit => Control::Quit,
        _ => return None,
    })
}

fn playback(s: &PlaybackSnapshot) -> MediaPlayback {
    let progress = Some(MediaPosition(Duration::from_millis(
        s.position_ms.min(s.duration_ms),
    )));
    match s.status {
        PlaybackStatus::Playing => MediaPlayback::Playing { progress },
        PlaybackStatus::Paused => MediaPlayback::Paused { progress },
        PlaybackStatus::Stopped => MediaPlayback::Stopped,
    }
}

fn metadata(s: &PlaybackSnapshot) -> MediaMetadata<'_> {
    let track = s.current_track.as_ref();
    // Campos vazios removem valores da faixa anterior no DisplayUpdater.
    MediaMetadata {
        title: Some(track.map_or("", |t| t.title.as_str())),
        artist: Some(track.and_then(|t| t.artist.as_deref()).unwrap_or_default()),
        album: Some(track.and_then(|t| t.album.as_deref()).unwrap_or_default()),
        duration: Some(Duration::from_millis(s.duration_ms)),
        cover_url: None,
    }
}

#[cfg(target_os = "windows")]
pub(super) fn start(
    cc: &eframe::CreationContext<'_>,
    controls: Controls,
    rx: Receiver<PlaybackSnapshot>,
) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use souvlaki::{MediaControls, PlatformConfig};
    let Some(RawWindowHandle::Win32(handle)) = cc.window_handle().ok().map(|h| h.as_raw()) else {
        tracing::warn!("Janela nativa indisponível para o SMTC");
        return;
    };
    let config = PlatformConfig {
        hwnd: Some(handle.hwnd.get() as *mut _),
        dbus_name: "spotibee",
        display_name: "Spotibee",
    };
    let mut smtc = match MediaControls::new(config) {
        Ok(value) => value,
        Err(err) => {
            tracing::warn!(error=%err,"SMTC indisponível");
            return;
        }
    };
    if let Err(err) = smtc.attach(move |event| {
        if let Some(action) = command(event) {
            controls.send(action);
        }
    }) {
        tracing::warn!(error=%err,"Falha ao registrar comandos SMTC");
        return;
    }
    if let Err(err) = std::thread::Builder::new()
        .name("spotibee-smtc".into())
        .spawn(move || {
            let mut previous: Option<PlaybackSnapshot> = None;
            for s in rx {
                if previous.as_ref().is_none_or(|p| {
                    p.current_track != s.current_track || p.duration_ms != s.duration_ms
                }) && let Err(err) = smtc.set_metadata(metadata(&s))
                {
                    tracing::warn!(error=%err,"Falha ao atualizar metadados do SMTC");
                }
                if let Err(err) = smtc.set_playback(playback(&s)) {
                    tracing::warn!(error=%err,"Falha ao atualizar reprodução do SMTC");
                }
                previous = Some(s);
            }
        })
    {
        tracing::warn!(error=%err,"Falha ao iniciar SMTC");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comandos_do_sistema_usam_milissegundos() {
        assert!(matches!(command(Event::Play), Some(Control::Play)));
        assert!(matches!(
            command(Event::Seek(SeekDirection::Backward)),
            Some(Control::Seek(-5000))
        ));
        assert!(matches!(
            command(Event::SetPosition(MediaPosition(Duration::from_millis(
                1234
            )))),
            Some(Control::Position(1234))
        ));
        assert!(command(Event::OpenUri("file:///test".into())).is_none());
    }

    #[test]
    fn pausa_limita_posicao_e_limpa_metadados() {
        let mut s = PlaybackSnapshot {
            status: PlaybackStatus::Paused,
            position_ms: 2010,
            duration_ms: 2000,
            queue_index: Some(0),
            queue_len: 1,
            shuffle: false,
            volume: 0.5,
            repeat_mode: spotibee_core::RepeatMode::Off,
            occurrence_id: None,
            current_track: None,
        };
        let progress = Some(MediaPosition(Duration::from_secs(2)));
        assert_eq!(playback(&s), MediaPlayback::Paused { progress });
        s.status = PlaybackStatus::Playing;
        assert_eq!(playback(&s), MediaPlayback::Playing { progress });
        s.status = PlaybackStatus::Stopped;
        assert_eq!(playback(&s), MediaPlayback::Stopped);
        assert_eq!(metadata(&s).duration, Some(Duration::from_secs(2)));
        assert_eq!(metadata(&s).artist, Some(""));
    }
}
