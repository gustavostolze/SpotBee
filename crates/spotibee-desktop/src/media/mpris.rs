use super::*;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Instant,
};
use zbus::{
    blocking::{Connection, connection::Builder},
    fdo, interface,
    zvariant::{ObjectPath, Value},
};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
type Properties = HashMap<&'static str, Value<'static>>;

struct Root(Controls);

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        self.0.send(Control::Raise);
    }
    fn quit(&self) {
        self.0.send(Control::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Spotibee"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec![]
    }
}

fn micros(ms: u64) -> i64 {
    i64::try_from(ms.saturating_mul(1000)).unwrap_or(i64::MAX)
}

fn track_path(s: &PlaybackSnapshot) -> Option<ObjectPath<'static>> {
    let track = s.current_track.as_ref()?;
    ObjectPath::try_from(format!(
        "{PATH}/track/t{}_{}",
        track.id,
        s.queue_index.unwrap_or_default()
    ))
    .ok()
}

fn metadata(s: &PlaybackSnapshot) -> Properties {
    let mut fields = Properties::new();
    if let (Some(track), Some(id)) = (&s.current_track, track_path(s)) {
        fields.insert("mpris:trackid", id.into());
        fields.insert("mpris:length", micros(s.duration_ms).into());
        fields.insert("xesam:title", track.title.clone().into());
        if let Some(artist) = &track.artist {
            fields.insert("xesam:artist", vec![artist.clone()].into());
        }
        if let Some(album) = &track.album {
            fields.insert("xesam:album", album.clone().into());
        }
    }
    fields
}

fn status(s: PlaybackStatus) -> &'static str {
    match s {
        PlaybackStatus::Playing => "Playing",
        PlaybackStatus::Paused => "Paused",
        PlaybackStatus::Stopped => "Stopped",
    }
}

fn repeat(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::All => "Playlist",
        RepeatMode::One => "Track",
        RepeatMode::Off => "None",
    }
}

#[derive(Clone)]
struct Player {
    controls: Controls,
    state: Arc<RwLock<PlaybackSnapshot>>,
}

impl Player {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, PlaybackSnapshot> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        self.controls.send(Control::Play);
    }
    fn pause(&self) {
        self.controls.send(Control::Pause);
    }
    fn play_pause(&self) {
        self.controls.send(Control::Toggle);
    }
    fn stop(&self) {
        self.controls.send(Control::Stop);
    }
    fn next(&self) {
        self.controls.send(Control::Next);
    }
    fn previous(&self) {
        self.controls.send(Control::Previous);
    }
    fn seek(&self, offset: i64) {
        let s = self.read();
        if micros(s.position_ms).saturating_add(offset) > micros(s.duration_ms) {
            self.next();
        } else {
            self.controls.send(Control::Seek(offset / 1000));
        }
    }
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let s = self.read();
        if track_path(&s).as_ref() == Some(&track_id)
            && (0..=micros(s.duration_ms)).contains(&position)
        {
            self.controls
                .send(Control::Position(position as u64 / 1000));
        }
    }
    fn open_uri(&self, _uri: &str) -> fdo::Result<()> {
        Err(fdo::Error::NotSupported("Use o catálogo local".into()))
    }

    #[zbus(signal)]
    async fn seeked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        position: i64,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        status(self.read().status)
    }
    #[zbus(property)]
    fn metadata(&self) -> Properties {
        metadata(&self.read())
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        micros(self.read().position_ms)
    }
    // O canal entrega pedidos ao player. Só o snapshot confirmado anuncia o novo valor.
    #[zbus(property(emits_changed_signal = "invalidates"))]
    fn volume(&self) -> f64 {
        self.read().volume.into()
    }
    #[zbus(property)]
    fn set_volume(&mut self, v: f64) -> fdo::Result<()> {
        if !v.is_finite() {
            return Err(fdo::Error::InvalidArgs("Volume inválido".into()));
        }
        self.controls.send(Control::Volume(v.clamp(0., 1.) as f32));
        Ok(())
    }
    #[zbus(property(emits_changed_signal = "invalidates"))]
    fn loop_status(&self) -> &str {
        repeat(self.read().repeat_mode)
    }
    #[zbus(property)]
    fn set_loop_status(&mut self, v: &str) -> fdo::Result<()> {
        self.controls.send(Control::Repeat(match v {
            "None" => RepeatMode::Off,
            "Playlist" => RepeatMode::All,
            "Track" => RepeatMode::One,
            _ => return Err(fdo::Error::InvalidArgs("Repetição inválida".into())),
        }));
        Ok(())
    }
    #[zbus(property(emits_changed_signal = "invalidates"))]
    fn shuffle(&self) -> bool {
        self.read().shuffle
    }
    #[zbus(property)]
    fn set_shuffle(&mut self, on: bool) {
        self.controls.send(Control::Shuffle(on));
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.
    }
    #[zbus(property)]
    fn set_rate(&mut self, value: f64) -> fdo::Result<()> {
        if value == 0. {
            self.pause();
        } else if value != 1. {
            return Err(fdo::Error::NotSupported("Velocidade fixa".into()));
        }
        Ok(())
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.read().current_track.is_some()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.can_play()
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.read().queue_len > 1
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.can_play()
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.read().duration_ms > 0
    }
}

fn notify(
    bus: &Connection,
    prev: &PlaybackSnapshot,
    s: &PlaybackSnapshot,
    elapsed: u64,
) -> zbus::Result<()> {
    let mut changed = Properties::new();
    if s.status != prev.status {
        changed.insert("PlaybackStatus", status(s.status).into());
    }
    if s.volume != prev.volume {
        changed.insert("Volume", f64::from(s.volume).into());
    }
    if s.shuffle != prev.shuffle {
        changed.insert("Shuffle", s.shuffle.into());
    }
    if s.repeat_mode != prev.repeat_mode {
        changed.insert("LoopStatus", repeat(s.repeat_mode).into());
    }
    if s.current_track != prev.current_track
        || s.queue_index != prev.queue_index
        || s.duration_ms != prev.duration_ms
    {
        changed.insert("Metadata", metadata(s).into());
        for key in ["CanPlay", "CanPause", "CanGoPrevious"] {
            changed.insert(key, s.current_track.is_some().into());
        }
        changed.insert("CanSeek", (s.duration_ms > 0).into());
    } else {
        let expected = prev
            .position_ms
            .saturating_add(if prev.status == PlaybackStatus::Playing {
                elapsed
            } else {
                0
            });
        if (s.status == prev.status && expected.abs_diff(s.position_ms) > 400)
            || (s.status == PlaybackStatus::Paused
                && prev.status == s.status
                && s.position_ms != prev.position_ms)
        {
            bus.emit_signal(
                None::<&str>,
                PATH,
                PLAYER,
                "Seeked",
                &(micros(s.position_ms),),
            )?;
        }
    }
    if s.queue_len != prev.queue_len {
        changed.insert("CanGoNext", (s.queue_len > 1).into());
    }
    if !changed.is_empty() {
        bus.emit_signal(
            None::<&str>,
            PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(PLAYER, changed, Vec::<String>::new()),
        )?;
    }
    Ok(())
}

pub(super) fn serve(controls: Controls, rx: Receiver<PlaybackSnapshot>) -> zbus::Result<()> {
    let Ok(mut previous) = rx.recv() else {
        return Ok(());
    };
    let state = Arc::new(RwLock::new(previous.clone()));
    let bus = Builder::session()?
        .name("org.mpris.MediaPlayer2.spotibee")?
        .serve_at(PATH, Root(controls.clone()))?
        .serve_at(
            PATH,
            Player {
                controls,
                state: state.clone(),
            },
        )?
        .build()?;
    let mut now = Instant::now();
    for current in rx {
        *state.write().unwrap_or_else(|e| e.into_inner()) = current.clone();
        notify(&bus, &previous, &current, now.elapsed().as_millis() as u64)?;
        previous = current;
        now = Instant::now();
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn posicao_em_microssegundos_recusa_faixa_obsoleta_e_limites() {
        let (tx, rx) = mpsc::channel();
        let s = PlaybackSnapshot {
            current_track: Some(spotibee_core::TrackSummary {
                id: 1,
                title: "A".into(),
                path: "a.wav".into(),
                album: None,
                artist: None,
                year: None,
                duration_ms: 3000,
                codec: "wav".into(),
                disc_number: 1,
                track_number: None,
                is_missing: false,
            }),
            status: PlaybackStatus::Paused,
            position_ms: 250,
            duration_ms: 3000,
            queue_index: Some(1),
            queue_len: 2,
            occurrence_id: Some(23),
            shuffle: false,
            volume: 0.8,
            repeat_mode: RepeatMode::Off,
        };
        let id = track_path(&s).unwrap();
        let mut p = Player {
            controls: Controls(tx, Context::default()),
            state: Arc::new(RwLock::new(s)),
        };
        assert_eq!(p.position(), 250_000);
        p.set_position(ObjectPath::try_from("/old").unwrap(), 1);
        p.set_position(id.clone(), -1);
        p.set_position(id.clone(), 3_000_001);
        assert!(p.set_volume(f64::NAN).is_err());
        assert!(p.set_loop_status("invalido").is_err());
        assert!(rx.try_recv().is_err());
        p.set_position(id, 1_500_000);
        assert!(matches!(rx.try_recv(), Ok(Control::Position(1500))));
        p.seek(-500_000);
        assert!(matches!(rx.try_recv(), Ok(Control::Seek(-500))));
        p.seek(5_000_000);
        assert!(matches!(rx.try_recv(), Ok(Control::Next)));
    }
}
