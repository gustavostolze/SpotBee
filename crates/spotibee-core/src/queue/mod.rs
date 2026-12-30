pub(crate) mod active;

use crate::error::{Result, SpotibeeError};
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
        let next = next_index(self.current_index, self.len(), self.repeat_mode, manual)?;
        self.jump_to(next)
    }

    /// Volta para a faixa anterior conforme o `RepeatMode` atual.
    pub fn advance_previous(&mut self) -> Option<&TrackSummary> {
        let previous = previous_index(self.current_index?, self.len(), self.repeat_mode);
        self.jump_to(previous)
    }
}

pub(crate) fn next_index(
    current: Option<usize>,
    len: usize,
    mode: RepeatMode,
    manual: bool,
) -> Option<usize> {
    match current {
        _ if len == 0 => None,
        None => Some(0),
        Some(i) if !manual && mode == RepeatMode::One => Some(i),
        Some(i) if i + 1 < len => Some(i + 1),
        _ if mode == RepeatMode::All => Some(0),
        _ => None,
    }
}

fn previous_index(current: usize, len: usize, mode: RepeatMode) -> usize {
    if current == 0 && mode == RepeatMode::All {
        len - 1
    } else {
        current.saturating_sub(1)
    }
}

type FetchPage = Box<dyn FnMut(usize, usize) -> Result<Vec<TrackSummary>> + Send>;

/// O cursor é global. A engine mantém só a página atual quando há uma fonte paginada.
#[derive(Default)]
pub(crate) struct PlaybackQueue {
    pub active_id: Option<i64>,
    pub cycle_seed: Option<i64>,
    pub shuffled: bool,
    pub occurrence_id: Option<i64>,
    page: QueueManager,
    offset: usize,
    len: usize,
    fetch: Option<FetchPage>,
}

impl PlaybackQueue {
    pub fn new(tracks: Vec<TrackSummary>, start: usize) -> Self {
        let mut page = QueueManager::new();
        page.load(tracks, start);
        Self {
            len: page.len(),
            page,
            ..Self::default()
        }
    }

    pub fn paged(track: TrackSummary, index: usize, len: usize, fetch: FetchPage) -> Result<Self> {
        if index >= len {
            return Err(SpotibeeError::Queue("posição fora do catálogo".into()));
        }
        Ok(Self {
            offset: index,
            len,
            fetch: Some(fetch),
            ..Self::new(vec![track], 0)
        })
    }

    pub fn current_index(&self) -> Option<usize> {
        self.page.current_index().map(|i| self.offset + i)
    }

    pub fn current(&self) -> Option<&TrackSummary> {
        self.page.current()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn repeat_mode(&self) -> RepeatMode {
        self.page.repeat_mode()
    }

    pub fn set_repeat_mode(&mut self, mode: RepeatMode) {
        self.page.set_repeat_mode(mode);
    }

    pub fn preview(&mut self, mode: RepeatMode) -> Result<Option<Self>> {
        let Some(index) = next_index(self.current_index(), self.len, mode, false) else {
            return Ok(None);
        };
        let cached = index
            .checked_sub(self.offset)
            .and_then(|i| self.page.tracks().get(i));
        let track = match cached {
            Some(t) => t.clone(),
            None => {
                let fetch = self
                    .fetch
                    .as_mut()
                    .ok_or_else(|| SpotibeeError::Queue("sem leitor de página".into()))?;
                fetch(1, index)?
                    .into_iter()
                    .next()
                    .ok_or_else(|| SpotibeeError::Queue("ocorrência indisponível".into()))?
            }
        };
        Ok(Some(Self::single(track, index, self.len)))
    }

    pub fn advance_next(&mut self, manual: bool) -> Result<bool> {
        self.select(next_index(
            self.current_index(),
            self.len,
            self.repeat_mode(),
            manual,
        ))
    }

    pub fn advance_previous(&mut self) -> Result<bool> {
        self.select(
            self.current_index()
                .map(|i| previous_index(i, self.len, self.repeat_mode())),
        )
    }

    pub fn current_only(&self, track: TrackSummary) -> Self {
        Self {
            offset: self.current_index().unwrap_or(0),
            len: self.len,
            ..Self::new(vec![track], 0)
        }
    }

    pub fn single(track: TrackSummary, index: usize, len: usize) -> Self {
        Self {
            offset: index,
            len,
            ..Self::new(vec![track], 0)
        }
    }

    pub fn restore(&mut self, index: usize, track: TrackSummary) {
        self.offset = index;
        self.page.load(vec![track], 0);
    }

    pub fn prefetch(&mut self) -> Result<bool> {
        self.load_page(self.current_index().unwrap_or(0))
    }

    fn select(&mut self, target: Option<usize>) -> Result<bool> {
        let Some(index) = target else {
            return Ok(false);
        };
        if let Some(local) = index.checked_sub(self.offset)
            && self.page.jump_to(local).is_some()
        {
            return Ok(true);
        }

        self.load_page(index)
    }

    fn load_page(&mut self, index: usize) -> Result<bool> {
        const PAGE_SIZE: usize = 128;
        let Some(fetch) = &mut self.fetch else {
            return Ok(false);
        };
        let offset = index.saturating_sub(PAGE_SIZE / 2);
        let tracks = fetch(PAGE_SIZE, offset)?;
        // Uma nova importação pode deslocar os resultados entre duas consultas.
        // Não tocar um vizinho incorreto se a faixa de referência mudou de posição.
        let anchor = self.current_index().and_then(|i| i.checked_sub(offset));
        let moved = anchor.is_some_and(|i| {
            i < PAGE_SIZE && tracks.get(i).map(|t| t.id) != self.current().map(|t| t.id)
        });
        if moved || index - offset >= tracks.len() {
            return Err(SpotibeeError::Queue(
                "a biblioteca mudou, selecione a faixa novamente".into(),
            ));
        }
        self.page.load(tracks, index - offset);
        self.offset = offset;
        Ok(true)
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
    fn navega_em_paginas_nos_dois_sentidos_sem_materializar_o_catalogo() {
        let fetch = |limit: usize, offset: usize| {
            assert!(limit <= 128);
            Ok((offset..(offset + limit).min(100_000))
                .map(|i| fake_track(i as i64, "A"))
                .collect())
        };
        let mut queue =
            PlaybackQueue::paged(fake_track(99_800, "A"), 99_800, 100_000, Box::new(fetch))
                .unwrap();
        for i in 99_801..100_000 {
            assert!(queue.advance_next(false).unwrap());
            assert_eq!(queue.current_index(), Some(i));
            assert_eq!(queue.current().unwrap().id, i as i64);
            assert!(queue.page.len() <= 128);
        }
        assert!(!queue.advance_next(true).unwrap());
        for i in (99_700..99_999).rev() {
            assert!(queue.advance_previous().unwrap());
            assert_eq!(queue.current().unwrap().id, i);
        }
        assert_eq!(queue.len(), 100_000);
    }

    #[test]
    fn deslocamento_por_importacao_nao_repete_a_faixa_atual() {
        let mut queue = PlaybackQueue::paged(
            fake_track(7, "A"),
            0,
            2,
            Box::new(|_, _| Ok(vec![fake_track(8, "Nova"), fake_track(7, "A")])),
        )
        .unwrap();
        assert!(queue.advance_next(true).is_err());
        assert_eq!(queue.current().unwrap().id, 7);
    }

    #[test]
    fn pagina_indisponivel_preserva_o_cursor() {
        let mut queue =
            PlaybackQueue::paged(fake_track(7, "A"), 0, 2, Box::new(|_, _| Ok(vec![]))).unwrap();
        assert!(queue.advance_next(true).is_err());
        assert_eq!(queue.current_index(), Some(0));
        assert_eq!(queue.current().unwrap().id, 7);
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

    #[test]
    fn previsao_paginada_nao_muda_cursor_ou_confunde_duplicatas() {
        let mut q = PlaybackQueue::paged(
            fake_track(1, "A"),
            127,
            129,
            Box::new(|n, offset| {
                Ok((offset..(offset + n).min(129))
                    .map(|_| fake_track(1, "A"))
                    .collect())
            }),
        )
        .unwrap();
        for _ in 0..10 {
            assert_eq!(
                q.preview(RepeatMode::Off).unwrap().unwrap().current_index(),
                Some(128)
            );
            assert_eq!(q.current_index(), Some(127));
        }
        assert!(q.advance_next(false).unwrap());
        assert!(q.preview(RepeatMode::Off).unwrap().is_none());
        assert_eq!(
            q.preview(RepeatMode::All).unwrap().unwrap().current_index(),
            Some(0)
        );
        assert_eq!(
            q.preview(RepeatMode::One).unwrap().unwrap().current_index(),
            Some(128)
        );
    }
}
