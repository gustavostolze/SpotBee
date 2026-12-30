mod boundary;
use boundary::{Gate, Input, rings};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use super::devices;
use crate::OutputDevice;
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};
use tracing::debug;

use crate::error::{Result, SpotibeeError};

/// Acumulado do controlador, inclusive após saltos e trocas de faixa.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutputMetrics {
    pub callbacks: u64,
    pub media_frames: u64,
    pub underruns: u64,
    pub missing_frames: u64,
    pub stream_errors: u64,
    pub clipped_samples: u64,
}

/// Estado atômico lock-free compartilhado com o callback real-time do `cpal`.
///
/// NUNCA adicione `Mutex`, `Vec`, `String` ou I/O aqui.
pub struct SharedAudioAtomics {
    volume_bits: AtomicU32,
    paused: AtomicBool,
    writing: AtomicBool,
    sequence: AtomicU64,
    previous_frames: AtomicU64,
    cancelled: AtomicBool,
    output_epoch: AtomicU64,
    flushing: AtomicBool,
    callbacks: AtomicU64,
    media_frames: AtomicU64,
    underruns: AtomicU64,
    missing_frames: AtomicU64,
    stream_errors: AtomicU64,
    clipped_samples: AtomicU64,
    draining: AtomicBool,
    started: AtomicBool,
    played_frames: AtomicU64,
}

impl SharedAudioAtomics {
    pub fn new(initial_volume: f32) -> Self {
        Self {
            volume_bits: AtomicU32::new(initial_volume.clamp(0.0, 2.0).to_bits()),
            paused: AtomicBool::new(false),
            writing: AtomicBool::new(false),
            sequence: AtomicU64::new(0),
            previous_frames: AtomicU64::new(0),
            cancelled: AtomicBool::new(false),
            output_epoch: AtomicU64::new(0),
            flushing: AtomicBool::new(false),
            callbacks: AtomicU64::new(0),
            media_frames: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            missing_frames: AtomicU64::new(0),
            stream_errors: AtomicU64::new(0),
            clipped_samples: AtomicU64::new(0),
            draining: AtomicBool::new(false),
            started: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
        }
    }

    pub(super) fn epoch(&self) -> u64 {
        self.output_epoch.load(Ordering::Acquire)
    }
    pub(super) fn invalidate_play(&self) {
        self.output_epoch.fetch_add(1, Ordering::Release);
    }

    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub(super) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn metrics(&self) -> OutputMetrics {
        OutputMetrics {
            callbacks: self.callbacks.load(Ordering::Relaxed),
            media_frames: self.media_frames.load(Ordering::Acquire),
            underruns: self.underruns.load(Ordering::Relaxed),
            missing_frames: self.missing_frames.load(Ordering::Relaxed),
            stream_errors: self.stream_errors.load(Ordering::Relaxed),
            clipped_samples: self.clipped_samples.load(Ordering::Relaxed),
        }
    }

    pub(super) fn drain(&self) {
        self.draining.store(true, Ordering::Release);
    }

    fn signal_error(&self) {
        self.stream_errors.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 2.0);
        if volume.is_finite() {
            self.volume_bits.store(clamped.to_bits(), Ordering::Relaxed);
        }
    }

    #[inline]
    pub(super) fn writing(&self) -> bool {
        self.writing.load(Ordering::SeqCst)
    }

    pub(super) fn sequence(&self) -> u64 {
        self.sequence.load(Ordering::Acquire)
    }

    pub(super) fn frames_for(&self, seq: u64) -> u64 {
        let frames = self.played_frames();
        if self.sequence() == seq {
            frames
        } else {
            self.previous_frames.load(Ordering::Acquire)
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    #[inline]
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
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
        self.started.store(false, Ordering::Relaxed);
        self.draining.store(false, Ordering::Relaxed);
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
    _stream: Option<Stream>,
    pub(super) fault: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    pub(super) device: OutputDevice,
    pub(super) sample_type: String,
    gate: Arc<Gate>,
    spare: Producer<f32>,
    pub producer: Producer<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub capacity: usize,
}

impl AudioOutput {
    #[cfg(test)]
    pub(super) fn simulated() -> (Self, Input) {
        let capacity = 48000;
        let (producer, spare, gate, rx) = rings(capacity);
        (
            Self {
                _stream: None,
                fault: Arc::default(),
                enabled: Arc::default(),
                device: OutputDevice {
                    id: "test".into(),
                    name: "Teste".into(),
                    system_default: false,
                    reconnectable: true,
                    formats: Vec::new(),
                },
                sample_type: "f32".into(),
                producer,
                spare,
                gate,
                sample_rate: 48000,
                channels: 2,
                capacity,
            },
            rx,
        )
    }

    pub(super) fn failed(&self) -> bool {
        self.fault.load(Ordering::Acquire)
    }

    pub(super) fn disable(&self) {
        self.enabled.store(false, Ordering::Release);
    }

    pub(super) fn enable(&self) {
        self.enabled.store(true, Ordering::Release);
    }

    pub(super) fn open(
        preferred_sample_rate: u32,
        atomics: Arc<SharedAudioAtomics>,
        selected: Option<&str>,
    ) -> Result<Self> {
        let (device, info) = devices::resolve(selected)?;
        let (stream_config, sample_format) = devices::config(&info.formats, preferred_sample_rate)?;
        let sample_rate = stream_config.sample_rate;
        let channels = stream_config.channels;

        // Buffer de ~0.5 segundo (~192 KiB em 48 kHz estéreo): baixo uso de RAM e alta tolerância a jitter.
        let capacity = (sample_rate as usize * usize::from(channels) / 2).max(4096);
        let (producer, spare, gate, consumer) = rings(capacity);

        let fault = Arc::new(AtomicBool::new(false));
        let enabled = Arc::new(AtomicBool::new(false));
        let stream = match sample_format {
            SampleFormat::F32 => build_stream::<f32>(
                &device,
                &stream_config,
                consumer,
                atomics,
                fault.clone(),
                enabled.clone(),
            )?,
            SampleFormat::I16 => build_stream::<i16>(
                &device,
                &stream_config,
                consumer,
                atomics,
                fault.clone(),
                enabled.clone(),
            )?,
            SampleFormat::U16 => build_stream::<u16>(
                &device,
                &stream_config,
                consumer,
                atomics,
                fault.clone(),
                enabled.clone(),
            )?,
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
            _stream: Some(stream),
            fault,
            enabled,
            device: info,
            sample_type: sample_format.to_string(),
            producer,
            spare,
            gate,
            sample_rate,
            channels,
            capacity,
        })
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut consumer: Input,
    atomics: Arc<SharedAudioAtomics>,
    fault: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels.max(1));

    let errors = Arc::clone(&atomics);
    let failed = fault.clone();
    let err_fn = move |_: cpal::StreamError| {
        failed.store(true, Ordering::Release);
        errors.signal_error();
    };

    let stream = device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                if !enabled.load(Ordering::Acquire) || fault.load(Ordering::Acquire) {
                    output.fill(T::from_sample(0f32));
                    return;
                }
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
pub(super) fn write_audio_callback<T>(
    output: &mut [T],
    consumer: &mut Input,
    atomics: &SharedAudioAtomics,
    channels: usize,
) where
    T: SizedSample + FromSample<f32>,
{
    atomics.callbacks.fetch_add(1, Ordering::Relaxed);
    let silence = T::from_sample(0.0f32);

    if atomics.is_flushing() {
        consumer.flush();
        output.fill(silence);
        atomics.clear_flush();
        return;
    }

    consumer.discard();
    atomics.writing.store(true, Ordering::SeqCst);
    if atomics.is_paused() || atomics.cancelled() {
        atomics.writing.store(false, Ordering::SeqCst);
        output.fill(silence);
        return;
    }

    let volume = atomics.volume();
    let needed = output.len();
    let mut written = 0usize;
    let mut clipped = 0u32;
    for _ in 0..2 {
        let frames = consumer.active.slots().min(needed - written) / channels;
        if frames > 0
            && let Ok(chunk) = consumer.active.read_chunk(frames * channels)
        {
            let (first, second) = chunk.as_slices();
            for samples in [first, second] {
                let end = written + samples.len();
                for (&sample, dest) in samples.iter().zip(&mut output[written..end]) {
                    let value = sample * volume;
                    let limited = value.clamp(-1., 1.);
                    clipped += u32::from(limited != value);
                    *dest = T::from_sample(limited);
                }
                written = end;
            }
            chunk.commit_all();
            atomics.started.store(true, Ordering::Relaxed);
            atomics
                .media_frames
                .fetch_add(frames as u64, Ordering::Release);
            consumer.delivered(frames, atomics);
        }
        if needed - written < channels || !consumer.reserve(atomics) {
            break;
        }
    }
    atomics.writing.store(false, Ordering::SeqCst);
    if clipped > 0 {
        atomics
            .clipped_samples
            .fetch_add(u64::from(clipped), Ordering::Relaxed);
    }
    if written < needed {
        output[written..].fill(silence);
    }
    if written < needed
        && needed - written >= channels
        && atomics.started.load(Ordering::Relaxed)
        && !atomics.draining.load(Ordering::Acquire)
    {
        atomics.underruns.fetch_add(1, Ordering::Relaxed);
        atomics
            .missing_frames
            .fetch_add(((needed - written) / channels) as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn aguarda_frame_estereo_completo() {
        let (mut tx, _, _, mut rx) = rings(5);
        let clock = SharedAudioAtomics::new(1.);
        let mut data = [0f32; 2];
        tx.push(0.5).unwrap();
        write_audio_callback(&mut data, &mut rx, &clock, 2);
        assert_eq!(data, [0., 0.]);
        tx.push(-0.5).unwrap();
        write_audio_callback(&mut data, &mut rx, &clock, 2);
        assert_eq!(data, [0.5, -0.5]);
        assert_eq!(clock.played_frames(), 1);
    }

    #[test]
    fn carga_nominal_48khz() {
        let (mut tx, _, _, mut rx) = rings(2048);
        let clock = SharedAudioAtomics::new(0.5);
        let mut data = [0f32; 960];
        let start = std::time::Instant::now();
        let n = if cfg!(debug_assertions) { 100 } else { 100_000 };
        for _ in 0..n {
            let mut chunk = tx.write_chunk(960).unwrap();
            let (a, b) = chunk.as_mut_slices();
            a.fill(0.25);
            b.fill(0.25);
            chunk.commit_all();
            write_audio_callback(&mut data, &mut rx, &clock, 2);
            std::hint::black_box(&data);
        }
        eprintln!("elapsed {:?} para {n} chamadas", start.elapsed());
        assert_eq!(clock.played_frames(), 480 * n);
        assert_eq!(clock.metrics().underruns, 0);
    }
}

#[cfg(test)]
mod simulation {
    use super::*;
    use std::time::Duration;

    struct Bench {
        clock: SharedAudioAtomics,
        tx: Producer<f32>,
        rx: Input,
        channels: usize,
        now: Duration,
        first: Option<Duration>,
    }

    impl Bench {
        fn new(channels: usize) -> Self {
            let (tx, _, _, rx) = rings(512 * channels + 1);
            Self {
                clock: SharedAudioAtomics::new(1.),
                tx,
                rx,
                channels,
                now: Duration::ZERO,
                first: None,
            }
        }

        fn feed(&mut self, frames: usize, value: f32) {
            for _ in 0..frames * self.channels {
                assert!(self.tx.push(value).is_ok());
            }
        }

        fn tick<T: SizedSample + FromSample<f32>>(&mut self, n: usize) -> Vec<T> {
            let mut data = vec![T::from_sample(1f32); n * self.channels];
            let old = self.clock.played_frames();
            write_audio_callback(&mut data, &mut self.rx, &self.clock, self.channels);
            if self.clock.played_frames() > old {
                self.first.get_or_insert(self.now);
            }
            self.now += Duration::from_secs_f64(n as f64 / 48000.);
            data
        }
    }

    fn scenario<T: SizedSample + FromSample<f32> + std::fmt::Debug + PartialEq>(channels: usize) {
        let mut b = Bench::new(channels);
        let z = T::from_sample(0f32);
        assert_eq!(b.tick::<T>(480), vec![z; 480 * channels]);
        b.now += Duration::from_millis(3);
        b.feed(384, 0.);
        assert_eq!(b.tick::<T>(480), vec![z; 480 * channels]);
        assert_eq!(b.first, Some(Duration::from_millis(13)));
        assert_eq!(b.clock.played_frames(), 384);
        assert_eq!(
            (
                b.clock.metrics().underruns,
                b.clock.metrics().missing_frames
            ),
            (1, 96)
        );

        b.clock.set_paused(true);
        b.feed(256, 0.75);
        assert_eq!(b.tick::<T>(128), vec![z; 128 * channels]);
        assert_eq!(b.clock.played_frames(), 384);
        b.clock.set_paused(false);
        b.clock.set_volume(0.);
        assert_eq!(b.tick::<T>(128), vec![z; 128 * channels]);
        assert_eq!(b.clock.played_frames(), 512);
        b.clock.request_flush();
        b.tick::<T>(128);
        assert!(!b.clock.is_flushing());
        assert_eq!(b.rx.active.slots(), 0);
        assert_eq!(b.clock.played_frames(), 512);
        b.clock.set_volume(0.5);
        b.feed(384, -0.5);
        b.clock.drain();
        let data = b.tick::<T>(480);
        assert_eq!(
            data[..384 * channels],
            vec![T::from_sample(-0.25f32); 384 * channels]
        );
        assert_eq!(data[384 * channels..], vec![z; 96 * channels]);
        assert_eq!(b.clock.played_frames(), 896);
        b.clock.signal_error();
        b.now += Duration::from_secs(5);
        assert_eq!(
            b.clock.metrics(),
            OutputMetrics {
                callbacks: 6,
                media_frames: 896,
                underruns: 1,
                missing_frames: 96,
                clipped_samples: 0,
                stream_errors: 1
            }
        );
    }

    #[test]
    fn relogio_da_midia_independe_de_pausa_falta_e_relogio_externo() {
        for channels in [1, 2] {
            scenario::<f32>(channels);
            scenario::<i16>(channels);
            scenario::<u16>(channels);
        }
    }

    #[test]
    fn extremos_e_polaridade_na_volta_do_anel() {
        let mut b = Bench::new(2);
        b.feed(512, 0.);
        assert_eq!(b.tick::<u16>(512), vec![32768; 1024]);
        for _ in 0..3 {
            assert!(b.tx.push(-1.2).is_ok() && b.tx.push(1.2).is_ok());
        }
        assert_eq!(b.tick::<i16>(1), [i16::MIN, i16::MAX]);
        assert_eq!(b.tick::<u16>(1), [0, u16::MAX]);
        assert_eq!(b.tick::<f32>(1), [-1., 1.]);
        assert_eq!(b.clock.metrics().clipped_samples, 6);
        b.clock.set_volume(1.5);
        b.feed(1, 0.723);
        assert_eq!(b.tick::<f32>(1), [1., 1.]);
        assert_eq!(b.clock.metrics().clipped_samples, 8);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod reservation_tests {
    use super::*;

    #[test]
    fn reserva_decide_ordem_apenas_ao_consumir_primeiro_trecho_dependente() {
        for cancel in [false, true] {
            let (mut out, mut input) = AudioOutput::simulated();
            let clock = SharedAudioAtomics::new(1.);
            out.producer.push(0.5).unwrap();
            out.producer.push(0.5).unwrap();
            assert!(out.stage(&[0.25; 8], 1, false));
            let mut frame = [0.; 2];
            write_audio_callback(&mut frame, &mut input, &clock, 2);
            assert_eq!(frame, [0.5; 2]);
            assert!(!out.reserved());
            if cancel {
                assert!(out.revoke());
                write_audio_callback(&mut frame, &mut input, &clock, 2);
                assert_eq!(frame, [0.; 2]);
                assert!(!out.reserved());
                assert!(out.stage(&[0.75; 8], 1, false));
            }
            write_audio_callback(&mut frame, &mut input, &clock, 2);
            assert!(out.reserved());
            assert!(!out.revoke());
            assert!(!out.commit());
            assert_eq!(clock.played_frames(), 2);
            assert_eq!(frame, [if cancel { 0.75 } else { 0.25 }; 2]);
            clock.set_paused(true);
            write_audio_callback(&mut frame, &mut input, &clock, 2);
            assert!(!out.commit());
            clock.set_paused(false);
            write_audio_callback(&mut frame, &mut input, &clock, 2);
            assert!(out.commit());
            assert_eq!(clock.played_frames(), 1);
            assert_eq!(out.producer.slots(), out.capacity - 4);
        }
    }
}
