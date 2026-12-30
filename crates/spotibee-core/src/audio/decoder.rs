use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{
    CODEC_TYPE_AAC, CODEC_TYPE_MP3, CODEC_TYPE_NULL, Decoder, DecoderOptions,
};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};
use tracing::warn;

use crate::error::{Result, SpotibeeError};

/// Especificação PCM de um fluxo aberto pelo decodificador.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSpec {
    pub sample_rate: u32,
    pub channels: u16,
    pub layout: Option<symphonia::core::audio::Channels>,
    pub duration_ms: u64,
}

/// Resultado de uma iteração de decodificação de pacote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeOutcome {
    Samples,
    Pending,
    Eof,
}

/// Decodificador streaming baseado em `symphonia` com buffer reutilizável em `f32` interleaved.
pub struct AudioDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    spec: AudioSpec,
    is_mp3: bool,
    expected_frames: Option<u64>,
    cursor: u64,
    skipped: u8,
    discard_until: Option<u64>,
    sample_buf: Option<SampleBuffer<f32>>,
}

impl AudioDecoder {
    /// Abre um arquivo de áudio local e inicializa demuxer + decoder 100% Rust.
    pub fn open(path: &Path, fallback_duration_ms: u64) -> Result<Self> {
        let file = File::open(path)?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
                &MetadataOptions::default(),
            )
            .map_err(|err| {
                SpotibeeError::Audio(format!("falha ao abrir '{}': {err}", path.display()))
            })?;

        let format = probed.format;
        let track = format
            .default_track()
            .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .or_else(|| {
                format
                    .tracks()
                    .iter()
                    .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            })
            .ok_or_else(|| SpotibeeError::UnsupportedFormat(path.to_path_buf()))?;

        let track_id = track.id;
        let codec_params = track.codec_params.clone();
        let time_base = codec_params.time_base;
        if codec_params.codec == CODEC_TYPE_AAC
            || (codec_params.codec == CODEC_TYPE_MP3 && codec_params.delay.is_none())
        {
            tracing::debug!(path=%path.display(),"recorte de atraso e preenchimento indisponível, preservando o PCM decodificado");
        }
        // Symphonia 0.5.5 já aplica trim_start e trim_end ao MP3 e Vorbis.
        // O descarte de seek abaixo só alinha o destino dentro do fluxo.

        let sample_rate = codec_params.sample_rate.unwrap_or(44_100);
        let channels = codec_params
            .channels
            .map(|c| u16::try_from(c.count()).unwrap_or(2))
            .unwrap_or(2);
        let duration_ms = compute_duration_ms(&codec_params, fallback_duration_ms);

        let decoder = symphonia::default::get_codecs()
            .make(&codec_params, &DecoderOptions::default())
            .map_err(|err| {
                SpotibeeError::Audio(format!(
                    "codec não suportado para '{}': {err}",
                    path.display()
                ))
            })?;

        Ok(Self {
            format,
            decoder,
            track_id,
            time_base,
            spec: AudioSpec {
                sample_rate,
                channels,
                layout: codec_params.channels,
                duration_ms,
            },
            is_mp3: codec_params.codec == CODEC_TYPE_MP3,
            expected_frames: if path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("wav") || v.eq_ignore_ascii_case("flac"))
            {
                codec_params.n_frames
            } else {
                None
            },
            cursor: 0,
            skipped: 0,
            discard_until: None,
            sample_buf: None,
        })
    }

    /// Confirma o codec e o primeiro pacote antes de aceitar propriedades alternativas.
    pub(crate) fn probe_aac(path: &Path) -> Result<AudioSpec> {
        let mut stream = Self::open(path, 0)?;
        if stream.decoder.codec_params().codec != CODEC_TYPE_AAC {
            return Err(SpotibeeError::UnsupportedFormat(path.to_path_buf()));
        }
        let packet = stream
            .format
            .next_packet()
            .map_err(|err| SpotibeeError::Audio(err.to_string()))?;
        let decoded = stream
            .decoder
            .decode(&packet)
            .map_err(|err| SpotibeeError::Audio(err.to_string()))?;
        if decoded.frames() == 0 {
            return Err(SpotibeeError::UnsupportedFormat(path.to_path_buf()));
        }
        Ok(stream.spec)
    }

    pub fn spec(&self) -> AudioSpec {
        self.spec
    }

    /// Decodifica o próximo pacote válido e acrescenta amostras `f32` interleaved em `out`.
    pub fn decode_next(&mut self, out: &mut Vec<f32>) -> Result<DecodeOutcome> {
        self.decode_bounded(out, usize::MAX, usize::MAX)
    }

    pub(super) fn decode_bounded(
        &mut self,
        out: &mut Vec<f32>,
        max_frames: usize,
        max_samples: usize,
    ) -> Result<DecodeOutcome> {
        // Cada rodada tem trabalho finito, inclusive durante a preparação MP3.
        for _ in 0..64 {
            let packet = match self.format.next_packet() {
                Ok(pkt) => pkt,
                Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => {
                    if self.skipped > 0 || self.expected_frames.is_some_and(|end| self.cursor < end)
                    {
                        return Err(SpotibeeError::Audio("fluxo de áudio truncado".into()));
                    }
                    return Ok(DecodeOutcome::Eof);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(err) => {
                    return Err(SpotibeeError::Audio(format!(
                        "erro ao ler pacote de áudio: {err}"
                    )));
                }
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let frames = decoded.frames();
                    self.cursor = packet.ts().saturating_add(frames as u64);
                    self.skipped = 0;
                    if frames == 0 {
                        continue;
                    }

                    let skip = self.discard_until.map_or(0, |target| {
                        target.saturating_sub(packet.ts()).min(frames as u64) as usize
                    });
                    if skip == frames {
                        continue;
                    }
                    self.discard_until = None;

                    let signal_spec = *decoded.spec();
                    self.spec.sample_rate = signal_spec.rate;
                    self.spec.layout = Some(signal_spec.channels);
                    self.spec.channels =
                        u16::try_from(signal_spec.channels.count()).unwrap_or(self.spec.channels);

                    let channels = signal_spec.channels.count();
                    if channels == 0
                        || decoded.capacity().saturating_mul(channels) > max_samples
                        || out.len().saturating_add(frames.saturating_mul(channels))
                            > max_samples.min(max_frames.saturating_mul(channels))
                    {
                        return Err(SpotibeeError::Audio("pacote excede reserva PCM".into()));
                    }
                    let needs_new_buf = self
                        .sample_buf
                        .as_ref()
                        .map(|buf| {
                            buf.capacity() < decoded.capacity() * signal_spec.channels.count()
                        })
                        .unwrap_or(true);

                    if needs_new_buf {
                        self.sample_buf = Some(SampleBuffer::<f32>::new(
                            decoded.capacity() as u64,
                            signal_spec,
                        ));
                    }

                    if let Some(sample_buf) = self.sample_buf.as_mut() {
                        sample_buf.copy_interleaved_ref(decoded);
                        out.extend_from_slice(
                            &sample_buf.samples()[skip * signal_spec.channels.count()..],
                        );
                    }

                    return Ok(DecodeOutcome::Samples);
                }
                Err(SymphoniaError::DecodeError(msg)) => {
                    self.skipped += 1;
                    if self.skipped >= 8 {
                        return Err(SpotibeeError::Audio(
                            "pacotes corrompidos consecutivos".into(),
                        ));
                    }
                    warn!(reason = msg, "pacote de áudio corrompido ignorado");
                    return Ok(DecodeOutcome::Pending);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => {
                    if self.skipped > 0 || self.expected_frames.is_some_and(|end| self.cursor < end)
                    {
                        return Err(SpotibeeError::Audio("fluxo de áudio truncado".into()));
                    }
                    return Ok(DecodeOutcome::Eof);
                }
                Err(err) => {
                    return Err(SpotibeeError::Audio(format!(
                        "falha na decodificação PCM: {err}"
                    )));
                }
            }
        }
        self.skipped += 1;
        if self.skipped >= 8 {
            return Err(SpotibeeError::Audio("decodificação sem progresso".into()));
        }
        Ok(DecodeOutcome::Pending)
    }

    pub(super) fn seek_exact_ms(&mut self, ms: u64) -> Result<()> {
        let actual = self.seek_ms(ms)?;
        if actual < ms {
            let rate = u64::from(self.spec.sample_rate);
            if self
                .time_base
                .is_some_and(|tb| u64::from(tb.denom) == u64::from(tb.numer) * rate)
            {
                self.discard_until = Some(ms.saturating_mul(rate) / 1000);
            } else {
                return Err(SpotibeeError::Audio(
                    "base de tempo incompatível com a troca precisa de saída".into(),
                ));
            }
        }
        Ok(())
    }

    /// Reposiciona o fluxo para `target_ms` e retorna a posição real alcançada em milissegundos.
    pub fn seek_ms(&mut self, target_ms: u64) -> Result<u64> {
        let clamped_ms = if self.spec.duration_ms > 0 {
            target_ms.min(self.spec.duration_ms)
        } else {
            target_ms
        };
        // O MP3 pode referenciar dados de quadros anteriores. Reconstrói o
        // reservatório e os filtros sem enviar o trecho de preparação à saída.
        let start_ms = if self.is_mp3 {
            clamped_ms.saturating_sub(250)
        } else {
            clamped_ms
        };
        let secs = start_ms / 1_000;
        let frac = (start_ms % 1_000) as f64 / 1_000.0;

        let seeked = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: Time::new(secs, frac),
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|err| SpotibeeError::Audio(format!("falha ao executar seek: {err}")))?;

        self.decoder.reset();
        self.cursor = seeked.actual_ts;
        self.skipped = 0;

        if self.is_mp3 {
            // No demuxer MP3, cada timestamp corresponde a um frame PCM.
            self.discard_until =
                Some(clamped_ms.saturating_mul(u64::from(self.spec.sample_rate)) / 1_000);
            return Ok(clamped_ms);
        }

        let actual_ms = if let Some(tb) = self.time_base {
            let t = tb.calc_time(seeked.actual_ts);
            let ms = (t.seconds as f64 + t.frac) * 1_000.0;
            ms.max(0.0) as u64
        } else {
            clamped_ms
        };

        Ok(actual_ms)
    }
}

fn compute_duration_ms(params: &symphonia::core::codecs::CodecParameters, fallback_ms: u64) -> u64 {
    if let (Some(n_frames), Some(tb)) = (params.n_frames, params.time_base) {
        let t = tb.calc_time(n_frames);
        let ms = (t.seconds as f64 + t.frac) * 1_000.0;
        if ms.is_finite() && ms > 0.0 {
            return ms as u64;
        }
    }
    if let (Some(n_frames), Some(sr)) = (params.n_frames, params.sample_rate)
        && sr > 0
    {
        return n_frames.saturating_mul(1_000) / u64::from(sr);
    }
    fallback_ms
}

/// Verifica a abertura antes de substituir uma sessão por uma regra dinâmica.
/// Decodifica no máximo o primeiro pacote útil, fora da saída de áudio.
pub(crate) fn check_start(track: &crate::TrackSummary) -> Result<()> {
    check_packet(&track.path, track.duration_ms)
}

pub(crate) fn check_packet(path: &Path, duration_ms: u64) -> Result<()> {
    let mut decoder = AudioDecoder::open(path, duration_ms)?;
    let mut block = Vec::new();
    for _ in 0..64 {
        match decoder.decode_next(&mut block)? {
            DecodeOutcome::Samples if !block.is_empty() => return Ok(()),
            DecodeOutcome::Eof => break,
            _ => {}
        }
    }
    Err(crate::SpotibeeError::Audio(
        "primeira faixa sem áudio decodificável".into(),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use std::f32::consts::PI;
    use std::fs;

    use tempfile::NamedTempFile;

    use super::*;

    pub(crate) fn write_wav(path: &Path, sample_rate: u32, duration_secs: f32) {
        let channels: u16 = 2;
        let bits: u16 = 16;
        let frames = (sample_rate as f32 * duration_secs) as u32;
        let data_size = frames * u32::from(channels) * 2;
        let mut bytes = Vec::with_capacity((44 + data_size) as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        for i in 0..frames {
            let s = (2.0 * PI * 440.0 * (i as f32 / sample_rate as f32)).sin();
            let v = (s * i16::MAX as f32 * 0.5) as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn seek_mp3_descarta_quadros_de_preparacao_e_recorta_o_primeiro_pacote() {
        let tmp = NamedTempFile::with_suffix(".mp3").unwrap();
        // MPEG-1 Layer III, 128 kbps, 44,1 kHz, estéreo, sem padding.
        let mut frame = [0_u8; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        fs::write(tmp.path(), frame.repeat(64)).unwrap();
        let mut decoder = AudioDecoder::open(tmp.path(), 0).unwrap();
        for ms in [750, 50, 0, 1_000] {
            assert_eq!(decoder.seek_ms(ms).unwrap(), ms);
            let mut samples = Vec::new();
            assert_eq!(
                decoder.decode_next(&mut samples).unwrap(),
                DecodeOutcome::Samples
            );
            let offset = (ms * 44_100 / 1_000) as usize % 1_152;
            assert_eq!(samples.len(), (1_152 - offset) * 2);
            samples.clear();
            assert_eq!(
                decoder.decode_next(&mut samples).unwrap(),
                DecodeOutcome::Samples
            );
            assert_eq!(samples.len(), 1_152 * 2);
        }
    }

    #[test]
    fn decodifica_wav_e_executa_seek_com_symphonia() {
        let tmp = NamedTempFile::with_suffix(".wav").unwrap();
        write_wav(tmp.path(), 44_100, 0.5);

        let mut decoder = AudioDecoder::open(tmp.path(), 0).unwrap();
        assert_eq!(decoder.spec().sample_rate, 44_100);
        assert_eq!(decoder.spec().channels, 2);
        assert!((490..=510).contains(&decoder.spec().duration_ms));

        let mut samples = Vec::new();
        while decoder.decode_next(&mut samples).unwrap() == DecodeOutcome::Samples {}
        assert!(!samples.is_empty());

        let actual_ms = decoder.seek_ms(250).unwrap();
        assert!((200..=300).contains(&actual_ms));

        let mut after_seek = Vec::new();
        let outcome = decoder.decode_next(&mut after_seek).unwrap();
        assert_eq!(outcome, DecodeOutcome::Samples);
        assert!(!after_seek.is_empty());
    }

    #[test]
    fn truncamento_wav_apos_abertura_nao_e_fim_natural() {
        let tmp = NamedTempFile::with_suffix(".wav").unwrap();
        write_wav(tmp.path(), 48000, 2.);
        tmp.as_file().set_len(96000).unwrap();
        let mut d = AudioDecoder::open(tmp.path(), 0).unwrap();
        let mut buf = Vec::new();
        assert_eq!(d.decode_next(&mut buf).unwrap(), DecodeOutcome::Samples);
        loop {
            buf.clear();
            match d.decode_next(&mut buf) {
                Ok(DecodeOutcome::Samples | DecodeOutcome::Pending) => continue,
                Ok(DecodeOutcome::Eof) => panic!("WAV incompleto tratado como EOF"),
                Err(_) => break,
            }
        }
    }
}
