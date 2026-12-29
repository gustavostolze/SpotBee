use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};
use tracing::{debug, error};

use crate::error::{Result, SpotibeeError};

/// Estado atômico lock-free compartilhado com o callback real-time do `cpal`.
///
/// NUNCA adicione `Mutex`, `Vec`, `String` ou I/O aqui.
pub struct SharedAudioAtomics {
    volume_bits: AtomicU32,
    paused: AtomicBool,
    flushing: AtomicBool,
    played_frames: AtomicU64,
}

impl SharedAudioAtomics {
    pub fn new(initial_volume: f32) -> Self {
        Self {
            volume_bits: AtomicU32::new(initial_volume.clamp(0.0, 2.0).to_bits()),
            paused: AtomicBool::new(false),
            flushing: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 2.0);
        self.volume_bits.store(clamped.to_bits(), Ordering::Relaxed);
    }

    #[inline]
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    #[inline]
    pub fn request_flush(&self) {
        self.flushing.store(true, Ordering::Release);
    }

    #[inline]
    pub fn is_flushing(&self) -> bool {
        self.flushing.load(Ordering::Acquire)
    }

    #[inline]
    pub fn clear_flush(&self) {
        self.flushing.store(false, Ordering::Release);
    }

    #[inline]
    pub fn played_frames(&self) -> u64 {
        self.played_frames.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn set_played_frames(&self, frames: u64) {
        self.played_frames.store(frames, Ordering::Relaxed);
    }

    #[inline]
    pub fn add_played_frames(&self, delta: u64) {
        self.played_frames.fetch_add(delta, Ordering::Relaxed);
    }
}

/// Saída de áudio ativa baseada em `cpal` alimentada por um ring buffer lock-free `rtrb`.
pub struct AudioOutput {
    _stream: Stream,
    pub producer: Producer<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub capacity: usize,
}

impl AudioOutput {
    /// Abre o dispositivo padrão do SO e inicia o stream de saída.
    pub fn open(preferred_sample_rate: u32, atomics: Arc<SharedAudioAtomics>) -> Result<Self> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or_else(|| {
            SpotibeeError::Audio("nenhum dispositivo de saída de áudio encontrado".to_string())
        })?;

        let (stream_config, sample_format) = select_output_config(&device, preferred_sample_rate)?;
        let sample_rate = stream_config.sample_rate.0;
        let channels = stream_config.channels;

        // Buffer de ~0.5 segundo (~192 KiB em 48 kHz estéreo): baixo uso de RAM e alta tolerância a jitter.
        let capacity = (sample_rate as usize * usize::from(channels) / 2).max(4096);
        let (producer, consumer) = RingBuffer::<f32>::new(capacity);

        let stream = match sample_format {
            SampleFormat::F32 => build_stream::<f32>(&device, &stream_config, consumer, atomics)?,
            SampleFormat::I16 => build_stream::<i16>(&device, &stream_config, consumer, atomics)?,
            SampleFormat::U16 => build_stream::<u16>(&device, &stream_config, consumer, atomics)?,
            other => {
                return Err(SpotibeeError::Audio(format!(
                    "formato de amostra de saída não suportado: {other:?}"
                )));
            }
        };

        stream.play().map_err(|err| {
            SpotibeeError::Audio(format!("falha ao iniciar reprodução no dispositivo: {err}"))
        })?;

        debug!(
            sample_rate,
            channels,
            ?sample_format,
            capacity_samples = capacity,
            "stream de saída cpal inicializado"
        );

        Ok(Self {
            _stream: stream,
            producer,
            sample_rate,
            channels,
            capacity,
        })
    }
}

fn select_output_config(
    device: &cpal::Device,
    preferred_sample_rate: u32,
) -> Result<(StreamConfig, SampleFormat)> {
    let default_cfg = device.default_output_config().map_err(|err| {
        SpotibeeError::Audio(format!(
            "falha ao obter configuração padrão de saída: {err}"
        ))
    })?;

    if let Ok(ranges) = device.supported_output_configs() {
        let mut best: Option<(StreamConfig, SampleFormat)> = None;
        for range in ranges {
            let fmt = range.sample_format();
            if !matches!(
                fmt,
                SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
            ) {
                continue;
            }
            if range.channels() == 2
                && range.min_sample_rate().0 <= preferred_sample_rate
                && range.max_sample_rate().0 >= preferred_sample_rate
            {
                let cfg = range
                    .with_sample_rate(cpal::SampleRate(preferred_sample_rate))
                    .config();
                if fmt == SampleFormat::F32 {
                    return Ok((cfg, fmt));
                }
                if best.is_none() {
                    best = Some((cfg, fmt));
                }
            }
        }
        if let Some(found) = best {
            return Ok(found);
        }
    }

    let fmt = default_cfg.sample_format();
    Ok((default_cfg.config(), fmt))
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut consumer: Consumer<f32>,
    atomics: Arc<SharedAudioAtomics>,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels.max(1));

    let err_fn = |err: cpal::StreamError| {
        error!(error = %err, "erro no stream de áudio cpal");
    };

    let stream = device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                write_audio_callback(output, &mut consumer, &atomics, channels);
            },
            err_fn,
            None,
        )
        .map_err(|err| SpotibeeError::Audio(format!("falha ao criar stream de áudio: {err}")))?;

    Ok(stream)
}

/// Callback real-time de áudio: ZERO alocações, ZERO locks, ZERO I/O.
#[inline]
fn write_audio_callback<T>(
    output: &mut [T],
    consumer: &mut Consumer<f32>,
    atomics: &SharedAudioAtomics,
    channels: usize,
) where
    T: SizedSample + FromSample<f32>,
{
    let silence = T::from_sample(0.0f32);

    if atomics.is_flushing() {
        let available = consumer.slots();
        if available > 0
            && let Ok(chunk) = consumer.read_chunk(available)
        {
            chunk.commit_all();
        }
        output.fill(silence);
        atomics.clear_flush();
        return;
    }

    if atomics.is_paused() {
        output.fill(silence);
        return;
    }

    let volume = atomics.volume();
    let needed = output.len();
    let available = consumer.slots().min(needed);

    let mut written = 0usize;
    if available > 0
        && let Ok(chunk) = consumer.read_chunk(available)
    {
        let (first, second) = chunk.as_slices();
        for &sample in first {
            let scaled = (sample * volume).clamp(-1.0, 1.0);
            output[written] = T::from_sample(scaled);
            written += 1;
        }
        for &sample in second {
            let scaled = (sample * volume).clamp(-1.0, 1.0);
            output[written] = T::from_sample(scaled);
            written += 1;
        }
        chunk.commit_all();
    }

    if written < needed {
        output[written..].fill(silence);
    }

    if written > 0 {
        let frames = (written / channels) as u64;
        atomics.add_played_frames(frames);
    }
}
