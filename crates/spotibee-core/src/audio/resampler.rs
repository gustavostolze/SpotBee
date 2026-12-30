use std::f64::consts::PI;

use symphonia::core::audio::Channels;

use super::AudioSpec;
use crate::{Result, SpotibeeError};

/// FIR simétrico com janela de Blackman. As fases usuais são exatas.
/// Para razões incomuns, limita a tabela sem quantizar o relógio.
struct Filter {
    radius: usize,
    phases: usize,
    taps: Vec<f32>,
}

impl Filter {
    fn new(src: u32, dst: u32) -> Self {
        let mut a = src;
        let mut b = dst;
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let phases = (dst / a).min(512) as usize;
        let scale = (f64::from(src) / f64::from(dst)).max(1.);
        let radius = ((24. * scale).ceil().min(1024.) as usize).next_multiple_of(4);
        let cutoff = 0.91 / scale;
        let mut taps = Vec::with_capacity((phases + 1) * radius * 2);
        for phase in 0..=phases {
            let start = taps.len();
            for k in 0..2 * radius {
                let x = PI * ((k + 1) as f64 - radius as f64 - phase as f64 / phases as f64);
                let w = x / radius as f64;
                let window = 0.42 + 0.5 * w.cos() + 0.08 * (2. * w).cos();
                let sinc = if x == 0. {
                    cutoff
                } else {
                    (x * cutoff).sin() / x
                };
                taps.push((window * sinc) as f32);
            }
            let sum = taps[start..].iter().sum::<f32>();
            for value in &mut taps[start..] {
                *value /= sum;
            }
        }
        Self {
            radius,
            phases,
            taps,
        }
    }

    fn kernel(&self, remainder: u64, dst: u64) -> &[f32] {
        let phase = ((remainder * self.phases as u64 + dst / 2) / dst) as usize;
        let width = self.radius * 2;
        &self.taps[phase * width..(phase + 1) * width]
    }
}

/// Conversão em blocos. A posição do próximo centro de convolução é
/// mantida como fração inteira, sem acumular arredondamentos por pacote.
#[derive(Clone)]
pub struct PcmConverter {
    src_rate: u32,
    dst_rate: u32,
    src_channels: usize,
    dst_channels: usize,
    layout: Option<Channels>,
    matrix: Vec<[f32; 2]>,
    filter: Option<std::sync::Arc<Filter>>,
    history: Vec<f32>,
    phase: u64,
    input_frames: u64,
    output_frames: u64,
    finished: bool,
    carry: i64,
}

impl PcmConverter {
    pub fn new(src_rate: u32, dst_rate: u32, src_channels: u16, dst_channels: u16) -> Result<Self> {
        Self::for_output(
            AudioSpec {
                sample_rate: src_rate,
                channels: src_channels,
                layout: None,
                duration_ms: 0,
            },
            dst_rate,
            dst_channels,
        )
    }

    fn build(src_rate: u32, dst_rate: u32, src_channels: u16, dst_channels: u16) -> Self {
        let src_rate = src_rate.max(1);
        let dst_rate = dst_rate.max(1);
        let mut converter = Self {
            src_rate,
            dst_rate,
            src_channels: usize::from(src_channels.max(1)),
            dst_channels: usize::from(dst_channels.max(1)),
            layout: None,
            matrix: Vec::new(),
            filter: (src_rate != dst_rate)
                .then(|| std::sync::Arc::new(Filter::new(src_rate, dst_rate))),
            history: Vec::new(),
            phase: 0,
            input_frames: 0,
            output_frames: 0,
            finished: false,
            carry: 0,
        };
        converter.reset();
        converter
    }

    pub fn for_output(spec: AudioSpec, rate: u32, channels: u16) -> Result<Self> {
        if !(1..=2).contains(&channels)
            || spec.channels == 0
            || !(1000..=768000).contains(&spec.sample_rate)
            || !(1000..=768000).contains(&rate)
        {
            return Err(SpotibeeError::Audio(
                "configuração de saída sem layout compatível".into(),
            ));
        }
        let mut converter = Self::build(spec.sample_rate, rate, spec.channels, channels);
        converter.layout = spec.layout;
        if spec.channels > 2 {
            converter.matrix = downmix(spec.layout, spec.channels)?;
        }
        Ok(converter)
    }

    pub(super) fn update_format(&mut self, spec: AudioSpec, output: &mut Vec<f32>) -> Result<()> {
        if self.src_rate != spec.sample_rate
            || self.src_channels != usize::from(spec.channels)
            || self.layout != spec.layout
        {
            let mut next = Self::for_output(spec, self.dst_rate, self.dst_channels as u16)?;
            self.finish(output);
            next.carry = self.duration_units().rem_euclid(Self::UNIT) as i64;
            if next.carry >= Self::UNIT as i64 / 2 {
                next.carry -= Self::UNIT as i64;
            }
            *self = next;
        }
        Ok(())
    }

    pub fn reset(&mut self) {
        self.history.clear();
        if let Some(f) = &self.filter {
            self.history.resize((f.radius - 1) * self.dst_channels, 0.);
        }
        self.phase = 0;
        self.input_frames = 0;
        self.output_frames = 0;
        self.finished = false;
        self.carry = 0;
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if self.finished || input.is_empty() {
            return;
        }
        let frames = input.len() / self.src_channels;
        self.input_frames += frames as u64;
        let buf = if self.filter.is_some() {
            &mut self.history
        } else {
            &mut *output
        };
        let input = &input[..frames * self.src_channels];
        if self.src_channels == self.dst_channels {
            buf.extend_from_slice(input);
        } else {
            for frame in input.chunks_exact(self.src_channels) {
                let [l, r] = match frame {
                    [m] => [*m, *m],
                    [l, r] => [*l, *r],
                    _ => frame
                        .iter()
                        .zip(&self.matrix)
                        .fold([0., 0.], |[l, r], (s, w)| [l + s * w[0], r + s * w[1]]),
                };
                if self.dst_channels == 1 {
                    buf.push((l + r) * 0.5);
                } else {
                    buf.extend_from_slice(&[l, r]);
                }
            }
        }
        if self.filter.is_some() {
            self.emit(output);
        } else {
            self.output_frames += frames as u64;
        }
    }

    // Divisível pelas taxas das famílias de 44,1 e 48 kHz.
    const UNIT: i128 = 28224000000000;

    fn duration_units(&self) -> i128 {
        i128::from(self.input_frames) * i128::from(self.dst_rate) * Self::UNIT
            / i128::from(self.src_rate)
            + i128::from(self.carry)
    }

    /// Fronteira acumulada, arredondando empates para cima.
    pub fn boundary(&self) -> u64 {
        ((self.duration_units() + Self::UNIT / 2) / Self::UNIT) as u64
    }

    pub(super) fn pending_frames(&self) -> usize {
        self.boundary().saturating_sub(self.output_frames) as usize
    }

    /// Só no fim natural. Seek e Stop descartam o histórico.
    pub fn finish(&mut self, output: &mut Vec<f32>) {
        if self.finished {
            return;
        }
        self.finished = true;
        if let Some(f) = &self.filter {
            self.history
                .resize(self.history.len() + self.dst_channels * (f.radius + 1), 0.);
            self.emit(output);
        }
    }

    fn emit(&mut self, output: &mut Vec<f32>) {
        let Some(f) = &self.filter else {
            return;
        };
        let limit = self.boundary();
        let dst = u64::from(self.dst_rate);
        let ch = self.dst_channels;
        while self.output_frames < limit {
            let offset = (self.phase / dst) as usize * ch;
            let Some(window) = self.history.get(offset..offset + 2 * f.radius * ch) else {
                break;
            };
            let taps = f.kernel(self.phase % dst, dst);
            if ch == 1 {
                output.push(dot(window, taps));
            } else {
                let mut acc = [0.; 8];
                for (x, h) in window
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .zip(taps.as_chunks::<4>().0)
                {
                    for i in 0..8 {
                        acc[i] += x[i] * h[i / 2];
                    }
                }
                for c in 0..2 {
                    output.push(acc[c] + acc[c + 2] + acc[c + 4] + acc[c + 6]);
                }
            }
            self.output_frames += 1;
            self.phase += u64::from(self.src_rate);
        }
        let consumed = (self.phase / dst).min((self.history.len() / ch) as u64);
        self.history.drain(..consumed as usize * ch);
        self.phase -= consumed * dst;
    }
}

// O número de coeficientes é múltiplo de oito. Somas independentes
// permitem vetorização pelo compilador sem depender de intrínsecos.
fn dot(window: &[f32], taps: &[f32]) -> f32 {
    let mut acc = [0.; 8];
    for (x, h) in window
        .as_chunks::<8>()
        .0
        .iter()
        .zip(taps.as_chunks::<8>().0)
    {
        for i in 0..8 {
            acc[i] += x[i] * h[i];
        }
    }
    acc.iter().sum()
}

fn downmix(layout: Option<Channels>, count: u16) -> Result<Vec<[f32; 2]>> {
    let unknown = || SpotibeeError::Audio("layout multicanal desconhecido".into());
    let layout = layout
        .filter(|v| v.count() == usize::from(count))
        .ok_or_else(unknown)?;
    let mut weights = Vec::new();
    let side = std::f32::consts::FRAC_1_SQRT_2;
    for channel in layout.iter() {
        weights.push(match channel {
            Channels::FRONT_LEFT => [1., 0.],
            Channels::FRONT_RIGHT => [0., 1.],
            Channels::FRONT_CENTRE => [side, side],
            Channels::REAR_LEFT | Channels::SIDE_LEFT => [side, 0.],
            Channels::REAR_RIGHT | Channels::SIDE_RIGHT => [0., side],
            Channels::REAR_CENTRE => [0.5, 0.5],
            Channels::LFE1 => [0.25, 0.25],
            _ => return Err(unknown()),
        });
    }
    let scale = (0..2)
        .map(|i| weights.iter().map(|w| w[i]).sum::<f32>())
        .fold(1., f32::max);
    for weight in &mut weights {
        weight[0] /= scale;
        weight[1] /= scale;
    }
    Ok(weights)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    #[test]
    fn reducao_em_blocos_curtos_preserva_fase_e_amostras() {
        let input: Vec<f32> = (0..260).map(|i| i as f32 / 260.0).collect();
        let mut expected = Vec::new();
        let mut reference = PcmConverter::new(192_000, 32_000, 2, 2).unwrap();
        reference.process(&input, &mut expected);
        reference.finish(&mut expected);
        assert_eq!(expected.len(), 44);

        for frames in 1..=16 {
            let mut converter = PcmConverter::new(192_000, 32_000, 2, 2).unwrap();
            let mut actual = Vec::new();
            for chunk in input.chunks(frames * 2) {
                converter.process(chunk, &mut actual);
            }
            converter.finish(&mut actual);
            assert_eq!(actual, expected, "bloco de {frames} frames");
        }
    }

    #[test]
    fn fast_path_copia_sem_alteracao() {
        let mut conv = PcmConverter::new(48_000, 48_000, 2, 2).unwrap();
        let input = vec![0.1, -0.2, 0.3, -0.4];
        let mut output = Vec::new();
        conv.process(&input, &mut output);
        assert_eq!(output, input);
    }

    #[test]
    fn converte_mono_para_estereo_e_resample_44100_para_48000() {
        let src_rate = 44_100u32;
        let dst_rate = 48_000u32;
        let mut conv = PcmConverter::new(src_rate, dst_rate, 1, 2).unwrap();

        // 0.1s de senoide a 440 Hz em mono.
        let src_frames = (src_rate / 10) as usize;
        let input: Vec<f32> = (0..src_frames)
            .map(|i| (2.0 * PI * 440.0 * (i as f32 / src_rate as f32)).sin() * 0.5)
            .collect();

        let mut output = Vec::new();
        for chunk in input.chunks(512) {
            conv.process(chunk, &mut output);
        }

        conv.finish(&mut output);
        let out_frames = output.len() / 2;
        let expected_frames = (dst_rate / 10) as usize;
        assert_eq!(expected_frames, out_frames);
        assert!(
            output
                .iter()
                .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
        );
        // Canal L e R devem ser idênticos na conversão mono -> estéreo.
        for pair in output.as_chunks::<2>().0 {
            assert!((pair[0] - pair[1]).abs() < 1e-6);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod quality {
    use super::*;
    use std::f64::consts::TAU;

    fn render(src: u32, dst: u32, input: &[f32], block: usize) -> Vec<f32> {
        let mut c = PcmConverter::new(src, dst, 1, 1).unwrap();
        let mut out = Vec::new();
        for chunk in input.chunks(block) {
            c.process(chunk, &mut out);
        }
        c.finish(&mut out);
        let n = out.len();
        c.finish(&mut out);
        assert_eq!(out.len(), n);
        out
    }

    #[test]
    fn r04_duracao_e_cauda() {
        for (src, dst, len, total) in [
            (44100, 48000, 44100, 48000),
            (48000, 44100, 48000, 44100),
            (44100, 48000, 3, 3),
            (192000, 32000, 192000, 32000),
            (44100, 44100, 44100, 44100),
            (44100, 48000, 0, 0),
        ] {
            let data = vec![0.5; len];
            let out = render(src, dst, &data, 1024);
            assert_eq!(out.len(), total, "{src} → {dst}");
            if src == dst {
                assert_eq!(out, data);
            }
        }
    }

    #[test]
    fn r05_projecao() {
        let mut amplitudes = Vec::new();
        for tone in [30000.0_f64, 1000., 18000.] {
            let data: Vec<_> = (0..96000)
                .map(|i| (0.5 * (TAU * tone * i as f64 / 96000.).sin()) as f32)
                .collect();
            let start = std::time::Instant::now();
            let out = render(96000, 48000, &data, 1024);
            let elapsed = start.elapsed();
            let (mut a, mut b) = (0., 0.);
            for (i, &v) in out.iter().enumerate() {
                let (s, c) = (TAU * tone.min(18000.) * i as f64 / 48000.).sin_cos();
                a += s * v as f64;
                b += c * v as f64;
            }
            let amp = a.hypot(b) / 24000.;
            eprintln!("tone {tone} amplitude {amp} elapsed {elapsed:?}");
            amplitudes.push(amp);
        }
        assert!(amplitudes[0] <= 0.0005);
        assert!(amplitudes[1..].iter().all(|v| (v - 0.5).abs() < 0.001));
    }

    #[test]
    fn impulsos_preservam_alinhamento_entre_blocos_e_canais() {
        for (src, dst) in [
            (44100, 48000),
            (48000, 44100),
            (96000, 48000),
            (192000, 32000),
        ] {
            let mut input = vec![0.; 4097];
            input[0] = 1.;
            input[4096] = -1.;
            let expected = render(src, dst, &input, input.len());
            assert!(expected[0] > 0.1 && expected.iter().rev().take(5).any(|v| *v < -0.005));
            for block in [1, 127, 1024, 751] {
                assert_eq!(render(src, dst, &input, block), expected);
            }
            let mut stereo = PcmConverter::new(src, dst, 2, 2).unwrap();
            let mut out = Vec::new();
            let data: Vec<_> = input.iter().flat_map(|v| [*v, 0.]).collect();
            let mut rest = data.as_slice();
            for n in [2, 254, 2048, 4, 6, 14].into_iter().cycle() {
                if rest.is_empty() {
                    break;
                }
                let (part, next) = rest.split_at(n.min(rest.len()));
                stereo.process(part, &mut out);
                rest = next;
            }
            stereo.finish(&mut out);
            assert_eq!(out.len(), expected.len() * 2);
            for (frame, sample) in out.as_chunks::<2>().0.iter().zip(expected) {
                assert!((frame[0] - sample).abs() < 1e-6);
                assert_eq!(frame[1], 0.);
            }
        }
    }

    #[test]
    fn mudanca_de_formato_drena_mas_salto_descarta() {
        let mut c = PcmConverter::new(96000, 48000, 1, 1).unwrap();
        let mut out = Vec::new();
        c.process(&[1.], &mut out);
        assert_eq!(c.boundary(), 1);
        c.reset();
        c.finish(&mut out);
        assert!(out.is_empty());
        c.reset();
        let mut time = 0;
        for i in 0..1001 {
            let rate = if i % 2 == 0 { 96000 } else { 48000 };
            let spec = AudioSpec {
                sample_rate: rate,
                channels: 1,
                layout: None,
                duration_ms: 0,
            };
            c.update_format(spec, &mut out).unwrap();
            c.process(&[1.], &mut out);
            time += 96000 / rate;
        }
        c.finish(&mut out);
        assert_eq!(out.len(), time.div_ceil(2) as usize);

        let mut c = PcmConverter::new(44100, 48000, 1, 1).unwrap();
        let mut out = Vec::new();
        let mut previous = 0;
        let mut total = 0;
        for _ in 0..4410 {
            c.process(&[0.; 10], &mut out);
            total += c.boundary() - previous;
            previous = c.boundary();
        }
        c.finish(&mut out);
        assert_eq!((total, out.len()), (48000, 48000));
    }

    #[test]
    fn matriz_usa_posicoes_reais_sem_cortar_picos() {
        let layout = Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::SIDE_RIGHT;
        let mut spec = AudioSpec {
            sample_rate: 48000,
            channels: 3,
            layout: Some(layout),
            duration_ms: 1,
        };
        let mut c = PcmConverter::for_output(spec, 48000, 2).unwrap();
        let mut out = Vec::new();
        c.process(&[0., 0., 1., 1., 1., 1., 2., 2., 2.], &mut out);
        assert_eq!(out[0], 0.);
        assert!(out[1] > 0.4 && out[3] <= 1. && out[5] > 1.);
        spec.layout = None;
        assert!(PcmConverter::for_output(spec, 48000, 2).is_err());
        spec.layout = Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::TOP_CENTRE);
        assert!(PcmConverter::for_output(spec, 48000, 2).is_err());
        let mut mono = PcmConverter::new(48000, 48000, 2, 1).unwrap();
        out.clear();
        mono.process(&[1., -0.5], &mut out);
        assert_eq!(out, [0.25]);
    }
}
