use crate::model::{RepeatMode, TrackSummary};

/// Gerenciador de fila de reprodução em memória (agnóstico de UI e persistência).
#[derive(Debug, Clone, Default)]
pub struct QueueManager {
    tracks: Vec<TrackSummary>,
    current_index: Option<usize>,
    repeat_mode: RepeatMode,
    shuffle: bool,
}

impl QueueManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Substitui a fila inteira e posiciona o cursor no índice inicial desejado.
    pub fn load(&mut self, tracks: Vec<TrackSummary>, start_index: usize) {
        if tracks.is_empty() {
            self.tracks.clear();
            self.current_index = None;
            return;
        }
        let clamped = start_index.min(tracks.len() - 1);
        self.tracks = tracks;
        self.current_index = Some(clamped);
    }

    pub fn current(&self) -> Option<&TrackSummary> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn tracks(&self) -> &[TrackSummary] {
        &self.tracks
    }

    pub fn repeat_mode(&self) -> RepeatMode {
        self.repeat_mode
    }

    pub fn set_repeat_mode(&mut self, mode: RepeatMode) {
        self.repeat_mode = mode;
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        self.shuffle = enabled;
    }

    /// Move o cursor para uma posição específica, se válida.
    pub fn jump_to(&mut self, index: usize) -> Option<&TrackSummary> {
        if index < self.tracks.len() {
            self.current_index = Some(index);
            self.tracks.get(index)
        } else {
            None
        }
    }

    /// Avança para a próxima faixa conforme o `RepeatMode` atual.
    /// Quando `manual` é `true` (usuário pressionou "próxima"), `RepeatMode::One` avança normalmente.
    pub fn advance_next(&mut self, manual: bool) -> Option<&TrackSummary> {
        if self.tracks.is_empty() {
            return None;
        }

        let current = match self.current_index {
            Some(idx) => idx,
            None => {
                self.current_index = Some(0);
                return self.tracks.first();
            }
        };

        if !manual && self.repeat_mode == RepeatMode::One {
            return self.tracks.get(current);
        }

        if current + 1 < self.tracks.len() {
            self.current_index = Some(current + 1);
            self.tracks.get(current + 1)
        } else if self.repeat_mode == RepeatMode::All {
            self.current_index = Some(0);
            self.tracks.first()
        } else {
            None
        }
    }

    /// Volta para a faixa anterior conforme o `RepeatMode` atual.
    pub fn advance_previous(&mut self) -> Option<&TrackSummary> {
        if self.tracks.is_empty() {
            return None;
        }

        let current = self.current_index?;
        if current > 0 {
            self.current_index = Some(current - 1);
            self.tracks.get(current - 1)
        } else if self.repeat_mode == RepeatMode::All {
            let last = self.tracks.len() - 1;
            self.current_index = Some(last);
            self.tracks.get(last)
        } else {
            self.tracks.first()
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn fake_track(id: i64, title: &str) -> TrackSummary {
        TrackSummary {
            id,
            path: PathBuf::from(format!("/music/{title}.flac")),
            title: title.to_string(),
            artist: None,
            album: None,
            track_number: None,
            disc_number: 1,
            year: None,
            duration_ms: 180_000,
            codec: "flac".to_string(),
            is_missing: false,
        }
    }

    #[test]
    fn navega_fila_respeitando_modos_de_repeticao() {
        let mut queue = QueueManager::new();
        queue.load(vec![fake_track(1, "A"), fake_track(2, "B")], 0);

        assert_eq!(queue.current().unwrap().id, 1);
        assert_eq!(queue.advance_next(false).unwrap().id, 2);
        assert!(queue.advance_next(false).is_none());

        queue.set_repeat_mode(RepeatMode::All);
        assert_eq!(queue.advance_next(false).unwrap().id, 1);
        assert_eq!(queue.advance_previous().unwrap().id, 2);

        queue.set_repeat_mode(RepeatMode::One);
        assert_eq!(queue.advance_next(false).unwrap().id, 2);
        // Avanço manual ignora RepeatMode::One.
        assert!(queue.advance_next(true).is_none());
    }
}
