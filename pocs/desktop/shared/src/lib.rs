#![forbid(unsafe_code)]
//! Mesma carga de trabalho para os dois protótipos. Nenhum acesso ao catálogo pessoal.
pub mod art;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use spotibee_core::{PlaybackStatus, PlayerController, PlayerEvent, TrackSummary};
use tempfile::TempDir;

pub const TICK: Duration = Duration::from_millis(250);
pub const NAV: [&str; 5] = [
    "Músicas",
    "Favoritas",
    "Café da manhã",
    "Em órbita",
    "Pé na estrada",
];
const EDITIONS: usize = 5000;
const SONGS: [(&str, &str, &str, u32); 20] = [
    ("Horizonte Solar", "Clara Norte", "Luz de Agosto", 242),
    ("Linha do Mar", "Theo Lima", "Maré Baixa", 198),
    ("Depois das Seis", "Violeta Rosa", "Entrelinhas", 226),
    ("Vento Sul", "Duo Ipê", "Campo Aberto", 251),
    ("Frequência Azul", "Íris Vale", "Fases", 184),
    ("Paralelo Sul", "Caio Luz", "Mapa de Bolso", 279),
    ("Jardim Lunar", "Nina Alves", "Órbita", 218),
    ("Cidade de Vidro", "Léo Serra", "Neon", 234),
    ("Tempo de Chuva", "Tom Prado", "Pátio", 175),
    ("Onda Curta", "Vera Azul", "Satélite", 267),
    ("Perto do Sol", "Clara Norte", "Luz de Agosto", 209),
    ("Farol Aceso", "Theo Lima", "Maré Baixa", 263),
    ("Antes de Ir", "Violeta Rosa", "Entrelinhas", 188),
    ("Chão de Terra", "Duo Ipê", "Campo Aberto", 223),
    ("Outra Volta", "Íris Vale", "Fases", 272),
    ("Sul-Sudeste", "Caio Luz", "Mapa de Bolso", 228),
    ("Casa Verde", "Nina Alves", "Órbita", 241),
    ("Noite Elétrica", "Léo Serra", "Neon", 213),
    ("Lado B", "Tom Prado", "Pátio", 176),
    ("Céu de Papel", "Vera Azul", "Satélite", 235),
];

pub const TOTAL: usize = SONGS.len() * EDITIONS;

pub struct Song {
    pub title: String,
    pub artist: &'static str,
    pub album: &'static str,
    pub seconds: u32,
    pub cover: usize,
}

pub fn song(id: usize) -> Song {
    let (title, artist, album, seconds) = SONGS[id % SONGS.len()];
    let edition = id / SONGS.len();
    Song {
        title: if edition == 0 {
            title.into()
        } else {
            format!("{title} · {}", edition + 1)
        },
        artist,
        album,
        seconds,
        cover: id % 10,
    }
}

pub fn clock(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'ã' | 'â' | 'à' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' => 'u',
            'ç' => 'c',
            _ if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect()
}

/// Produto de dois índices pequenos. Só as linhas solicitadas pela UI viram Song.
#[derive(Clone)]
pub struct View {
    tracks: Vec<usize>,
    editions: Option<Vec<usize>>,
    favorites: bool,
}

impl View {
    fn new(section: usize, query: &str, favorites: &BTreeSet<usize>) -> Self {
        let text = normalize(query);
        let (numbers, words): (Vec<_>, Vec<_>) = text
            .split_whitespace()
            .partition(|word| word.chars().all(|c| c.is_ascii_digit()));
        let matches = |id: usize, terms: &[&str]| {
            let s = song(id);
            let key = normalize(&format!("{} {} {}", s.title, s.artist, s.album));
            terms.iter().all(|word| key.contains(word))
        };
        if section == 1 {
            let terms: Vec<_> = text.split_whitespace().collect();
            return Self {
                tracks: favorites
                    .iter()
                    .copied()
                    .filter(|&id| matches(id, &terms))
                    .collect(),
                editions: None,
                favorites: true,
            };
        }
        let tracks = (0..SONGS.len())
            .filter(|&id| (section == 0 || id % 3 == section - 2) && matches(id, &words))
            .collect();
        let editions = (!numbers.is_empty()).then(|| {
            (1..EDITIONS)
                .filter(|n| {
                    let name = (n + 1).to_string();
                    numbers.iter().all(|term| name.contains(term))
                })
                .collect()
        });
        Self {
            tracks,
            editions,
            favorites: false,
        }
    }

    pub fn count(&self) -> usize {
        if self.favorites {
            self.tracks.len()
        } else {
            self.tracks.len() * self.editions.as_ref().map_or(EDITIONS, Vec::len)
        }
    }

    pub fn id(&self, row: usize) -> Option<usize> {
        if row >= self.count() {
            return None;
        }
        let page = row / self.tracks.len();
        let edition = self.editions.as_ref().map_or(page, |v| v[page]);
        Some(self.tracks[row % self.tracks.len()] + edition * SONGS.len())
    }
}

#[derive(Clone, Copy)]
pub enum Action {
    Play,
    Next,
    Previous,
    Select(usize),
    Upcoming(usize),
    Favorite,
    Seek(f32),
    Volume(f32),
}

pub struct Demo {
    pub view: View,
    pub section: usize,
    pub query: String,
    pub current: usize,
    pub playing: bool,
    pub elapsed: u32,
    pub volume: f32,
    pub error: String,
    favorites: BTreeSet<usize>,
    queue: View,
    cursor: usize,
    controller: PlayerController,
    audio: TempDir,
    pub benchmark: Option<Benchmark>,
}

fn restart_on_previous(position_ms: u64) -> bool {
    position_ms > 3_000
}

impl Demo {
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let favorites = BTreeSet::from([2, 4, 7, 11, 15]);
        let view = View::new(0, "", &favorites);
        Ok(Self {
            queue: view.clone(),
            view,
            section: 0,
            query: String::new(),
            current: 0,
            cursor: 0,
            playing: false,
            elapsed: 0,
            volume: 0.65,
            error: String::new(),
            favorites,
            controller: PlayerController::new(0.65)?,
            audio: tempfile::tempdir()?,
            benchmark: std::env::args_os()
                .any(|a| a == "--benchmark")
                .then(Benchmark::default),
        })
    }

    pub fn filter(&mut self, section: usize, query: &str) {
        self.section = section;
        self.query = query.into();
        self.view = View::new(section, query, &self.favorites);
    }

    pub fn favorite(&self) -> bool {
        self.favorites.contains(&self.current)
    }

    pub fn upcoming(&self, offset: usize) -> usize {
        self.queue
            .id((self.cursor + offset) % self.queue.count())
            .unwrap_or(self.current)
    }

    fn open(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let s = song(self.current);
        let path = self.audio.path().join(format!("{}.wav", s.seconds));
        if !path.exists() {
            write_silence(File::create(&path)?, s.seconds)?;
        }
        self.controller.load_queue(
            vec![TrackSummary {
                id: self.current as i64,
                path,
                title: s.title,
                artist: Some(s.artist.into()),
                album: Some(s.album.into()),
                track_number: None,
                disc_number: 1,
                year: None,
                duration_ms: u64::from(s.seconds) * 1000,
                codec: "wav".into(),
                is_missing: false,
            }],
            0,
            u64::from(self.elapsed) * 1000,
        )?;
        Ok(())
    }

    pub fn act(&mut self, action: Action) {
        self.error.clear();
        if let Err(e) = self.apply(action) {
            self.error = e.to_string();
            self.playing = false;
        }
    }

    fn apply(&mut self, action: Action) -> Result<(), Box<dyn std::error::Error>> {
        match action {
            Action::Favorite => {
                if !self.favorites.remove(&self.current) {
                    self.favorites.insert(self.current);
                }
                if self.section == 1 {
                    self.view = View::new(1, &self.query, &self.favorites);
                }
            }
            Action::Play if self.playing => {
                self.controller.pause()?;
                self.playing = false;
            }
            Action::Play => {
                if self.controller.snapshot().status == PlaybackStatus::Paused {
                    self.controller.resume()?;
                } else {
                    self.open()?;
                }
                self.playing = true;
            }
            Action::Volume(value) => {
                self.volume = value.clamp(0., 1.);
                self.controller.set_volume(self.volume)?;
            }
            Action::Previous => {
                let snapshot = self.controller.snapshot();
                let stopped = snapshot.status == PlaybackStatus::Stopped;
                let position = if stopped {
                    u64::from(self.elapsed) * 1000
                } else {
                    snapshot.position_ms
                };
                if restart_on_previous(position) {
                    if !stopped {
                        self.controller.seek_ms(0)?;
                    }
                    self.elapsed = 0;
                } else {
                    return self.apply(Action::Upcoming(self.queue.count() - 1));
                }
            }
            Action::Seek(value) => {
                self.elapsed = (value.clamp(0., 1.) * song(self.current).seconds as f32) as u32;
                if self.controller.snapshot().status != PlaybackStatus::Stopped {
                    self.controller.seek_ms(u64::from(self.elapsed) * 1000)?;
                }
            }
            _ => {
                self.cursor = match action {
                    Action::Select(row) if row < self.view.count() => {
                        self.queue = self.view.clone();
                        row
                    }
                    Action::Next => (self.cursor + 1) % self.queue.count(),
                    Action::Upcoming(n) => (self.cursor + n) % self.queue.count(),
                    _ => return Ok(()),
                };
                self.current = self.upcoming(0);
                self.elapsed = 0;
                self.open()?;
                self.playing = true;
            }
        }
        Ok(())
    }

    /// Percurso automático opcional. Ambas as UIs avançam pelos mesmos 12.000 pixels.
    pub fn step(&mut self) -> Step {
        let Some(bench) = self.benchmark.as_mut() else {
            return Step::Idle;
        };
        let next = bench.advance(self.elapsed);
        if next == Step::Start {
            self.act(Action::Play);
        }
        next
    }

    pub fn tick(&mut self) {
        loop {
            match self.controller.try_recv_event() {
                Ok(Some(PlayerEvent::PlaybackEnded)) if self.playing => self.act(Action::Next),
                Ok(Some(PlayerEvent::Error(message))) => {
                    self.error = message;
                    self.playing = false;
                }
                Ok(Some(_)) => (),
                Ok(None) => break,
                Err(e) => {
                    self.error = e.to_string();
                    self.playing = false;
                    break;
                }
            }
        }
        if self.playing {
            self.elapsed = (self.controller.snapshot().position_ms / 1000) as u32;
        }
    }
}

#[derive(PartialEq)]
pub enum Step {
    Idle,
    Start,
    Scroll(f32),
    Finish,
}

#[derive(Default)]
pub struct Benchmark {
    start: Option<Instant>,
    started: bool,
    updates: u32,
}

impl Benchmark {
    fn advance(&mut self, audio_seconds: u32) -> Step {
        let start = self.start.get_or_insert_with(|| {
            eprintln!("benchmark: idle");
            Instant::now()
        });
        let elapsed = start.elapsed().as_secs_f32();
        if elapsed >= 17.0 {
            eprintln!("benchmark: done {} updates {audio_seconds}", self.updates);
            Step::Finish
        } else if elapsed >= 12.0 {
            if self.updates == 0 {
                eprintln!("benchmark: scroll");
            }
            self.updates += 1;
            Step::Scroll((elapsed - 12.0) * 2400.)
        } else if elapsed >= 5.0 && !self.started {
            self.started = true;
            eprintln!("benchmark: play");
            Step::Start
        } else {
            Step::Idle
        }
    }
}

// WAV PCM estéreo de 44,1 kHz. O sistema preenche a região estendida com zeros.
fn write_silence(mut file: File, seconds: u32) -> io::Result<()> {
    let size = 176400 * seconds;
    file.write_all(b"RIFF")?;
    file.write_all(&(size + 36).to_le_bytes())?;
    file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
    file.write_all(&44100u32.to_le_bytes())?;
    file.write_all(&176400u32.to_le_bytes())?;
    file.write_all(b"\x04\0\x10\0data")?;
    file.write_all(&size.to_le_bytes())?;
    file.set_len(u64::from(size) + 44)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn acessa_cem_mil_faixas_sem_materializar_a_tabela() {
        let view = View::new(0, "", &BTreeSet::new());
        assert_eq!(view.count(), 100_000);
        assert_eq!(view.tracks.len(), 20);
        assert_eq!(view.id(0), Some(0));
        assert_eq!(view.id(99_999), Some(99_999));
        assert_eq!(view.id(100_000), None);
    }

    #[test]
    fn busca_ignora_acentos_e_combina_artista_album_e_edicao() {
        let fav = BTreeSet::new();
        let view = View::new(0, "iris fases 5000", &fav);
        assert_eq!(view.count(), 2);
        assert_eq!(view.id(0), Some(99_984));
        assert_eq!(View::new(0, "xyz", &fav).id(0), None);
    }

    #[test]
    fn busca_e_favoritos_nao_alteram_a_fila_ativa() {
        let mut demo = Demo::new().unwrap();
        demo.act(Action::Favorite);
        demo.filter(1, "solar");
        assert_eq!(demo.view.id(0), Some(0));
        assert_eq!(demo.upcoming(1), 1);
        demo.act(Action::Favorite);
        assert_eq!(demo.view.count(), 0);
        assert_eq!(demo.upcoming(TOTAL), 0);
    }

    #[test]
    fn anterior_reinicia_somente_depois_de_tres_segundos() {
        assert!(!restart_on_previous(3_000));
        assert!(restart_on_previous(3_001));

        let mut demo = Demo::new().unwrap();
        demo.act(Action::Seek(0.5));
        demo.act(Action::Previous);
        assert_eq!(demo.current, 0);
        assert_eq!(demo.elapsed, 0);
        assert!(!demo.playing);
        assert!(demo.error.is_empty());
    }

    #[test]
    fn limites_de_volume_e_posicao() {
        let mut demo = Demo::new().unwrap();
        demo.act(Action::Volume(1.1));
        demo.act(Action::Seek(0.5));
        assert_eq!(demo.volume, 1.);
        assert_eq!(demo.elapsed, 121);
        demo.act(Action::Seek(-0.1));
        assert_eq!(demo.elapsed, 0);
    }
}
