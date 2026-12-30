//! Filtros de pico do Audio EQ Cookbook (W3C). Coeficientes e memória
//! permanecem em f64 inclusive na banda de 31 Hz a 192 kHz.
use std::f64::consts::{SQRT_2, TAU};

use crate::{Result, SpotibeeError};
mod live;
pub use live::EqState;
pub(crate) use live::{LiveEq, Timeline};

#[cfg(test)]
mod tests;

pub const EQ_HZ: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct EqCurve {
    preamp: f32,
    bands: [f32; 10],
}

impl EqCurve {
    pub fn new(preamp: f32, bands: [f32; 10]) -> Result<Self> {
        if !bands
            .iter()
            .chain([&preamp])
            .all(|x| (-12.0..=12.0).contains(x))
        {
            return Err(SpotibeeError::InvalidInput(
                "ganho do EQ fora de −12 a +12 dB".into(),
            ));
        }
        Ok(Self { preamp, bands })
    }

    pub fn preamp(self) -> f32 {
        self.preamp
    }

    pub fn bands(self) -> [f32; 10] {
        self.bands
    }

    pub fn band(mut self, hz: u32, db: f32) -> Result<Self> {
        let i = EQ_HZ
            .binary_search(&hz)
            .map_err(|_| SpotibeeError::InvalidInput(format!("banda desconhecida de {hz} Hz")))?;
        self.bands[i] = db;
        Self::new(self.preamp, self.bands)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct EqSettings {
    pub enabled: bool,
    pub curve: EqCurve,
}

#[derive(Clone, Copy, Debug)]
pub struct EqMargin {
    pub unavailable: [bool; 10],
    pub boost_db: f64,
    /// Redução positiva sugerida, limitada ao alcance do pré-ganho.
    pub attenuation_db: u8,
    pub remaining_db: f64,
}

#[derive(Clone, Copy)]
struct Peak {
    b0: f64,
    b1: f64,
    b2: f64,
    a2: f64,
}

impl Peak {
    fn new(rate: u32, hz: u32, db: f32) -> Option<Self> {
        if hz * 2 >= rate {
            return None;
        }
        let (sin, cos) = (TAU * f64::from(hz) / f64::from(rate)).sin_cos();
        let a = 10f64.powf(f64::from(db) / 40.);
        let alpha = sin / (2. * SQRT_2);
        let norm = 1. / (1. + alpha / a);
        let b1 = -2. * cos * norm;
        let a2 = (1. - alpha / a) * norm;
        // Critério de Jury para z² + b1 z + a2. Neste filtro a1 = b1.
        (a2.abs() < 1. && b1.abs() < 1. + a2).then_some(Self {
            b0: (1. + alpha * a) * norm,
            b1,
            b2: (1. - alpha * a) * norm,
            a2,
        })
    }

    fn apply(self, x: f64, z: &mut [f64; 2]) -> f64 {
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * (x - y) + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }

    fn power(self, sin: f64, cos: f64) -> f64 {
        // Rotação por exp(jω) em ambos os polinômios.
        let norm = |a: f64, b: f64| ((a + b) * cos + self.b1).powi(2) + ((a - b) * sin).powi(2);
        norm(self.b0, self.b2) / norm(1., self.a2)
    }
}

#[derive(Clone)]
pub struct Equalizer {
    rate: u32,
    unavailable: [bool; 10],
    factor: f64,
    peaks: Vec<Peak>,
    state: Vec<[[f64; 2]; 10]>,
}

impl Equalizer {
    pub fn new(rate: u32, channels: u16, settings: EqSettings) -> Result<Self> {
        if rate == 0 || channels == 0 {
            return Err(SpotibeeError::Audio(
                "formato de saída inválido para o EQ".into(),
            ));
        }
        let mut peaks = Vec::new();
        let mut unavailable = [false; 10];
        for (i, hz) in EQ_HZ.into_iter().enumerate() {
            let db = settings.curve.bands[i];
            match Peak::new(rate, hz, db) {
                None => unavailable[i] = true,
                Some(p) if settings.enabled && db != 0. => peaks.push(p),
                _ => {}
            }
        }
        let factor = if settings.enabled {
            10f64.powf(f64::from(settings.curve.preamp) / 20.)
        } else {
            1.
        };
        Ok(Self {
            rate,
            unavailable,
            factor,
            peaks,
            state: vec![[[0.; 2]; 10]; usize::from(channels)],
        })
    }

    fn response(&self, hz: f64) -> f64 {
        let (sin, cos) = (TAU * hz / f64::from(self.rate)).sin_cos();
        10. * self
            .peaks
            .iter()
            .map(|p| p.power(sin, cos))
            .product::<f64>()
            .log10()
    }

    /// Estimativa para consulta fora do processamento, sem incluir pré-ganho.
    pub fn margin(&self) -> EqMargin {
        let mut boost_db = 0f64;
        if !self.peaks.is_empty() {
            let nyquist = f64::from(self.rate) / 2.;
            let mut best = 1.;
            let step = nyquist.powf(1. / 2048.);
            for hz in EQ_HZ
                .map(f64::from)
                .into_iter()
                .chain((0..=2048).map(|i| step.powi(i)))
            {
                if hz < nyquist {
                    let db = self.response(hz);
                    if db > boost_db {
                        boost_db = db;
                        best = hz;
                    }
                }
            }
            let mut lo = best / step;
            let mut hi = (best * step).min(nyquist);
            for _ in 0..24 {
                let third = (hi - lo) / 3.;
                let left = self.response(lo + third);
                let right = self.response(hi - third);
                boost_db = boost_db.max(left).max(right);
                if left > right {
                    hi -= third;
                } else {
                    lo += third;
                }
            }
        }
        // Não promover resíduos de arredondamento em centros inteiros.
        let attenuation_db = (boost_db - 1e-7).ceil().clamp(0., 12.) as u8;
        EqMargin {
            unavailable: self.unavailable,
            boost_db,
            attenuation_db,
            remaining_db: (boost_db - 12.).max(0.),
        }
    }

    fn bypass(&self) -> bool {
        self.peaks.is_empty() && self.factor == 1.
    }

    fn sample(&mut self, ch: usize, x: f32) -> f32 {
        let mut y = f64::from(x) * self.factor;
        for (band, z) in self.peaks.iter().zip(&mut self.state[ch]) {
            y = band.apply(y, z);
        }
        y as f32
    }

    /// PCM intercalado após ReplayGain. Uma falha aritmética desarma os
    /// filtros antes que o estado inválido alcance outra amostra.
    pub fn process(&mut self, pcm: &mut [f32]) -> Result<()> {
        let channels = self.state.len();
        if !pcm.len().is_multiple_of(channels) {
            return Err(SpotibeeError::InvalidInput("frame incompleto no EQ".into()));
        }
        if self.bypass() {
            return Ok(());
        }
        for frame in pcm.chunks_exact_mut(channels) {
            for (ch, x) in frame.iter_mut().enumerate() {
                let y = self.sample(ch, *x);
                if !y.is_finite() {
                    self.factor = 1.;
                    self.peaks.clear();
                    return Err(SpotibeeError::Audio("falha numérica, EQ desligado".into()));
                }
                *x = y;
            }
        }
        Ok(())
    }
}

impl EqSettings {
    /// Estimativa para entrada de pico unitário, sem assumir nível ou fase
    /// do sinal de origem. A contagem real pertence à saída.
    pub fn describe(self, rate: u32, volume: f32) -> Result<String> {
        let margin = Equalizer::new(rate, 1, self)?.margin();
        let preamp = if self.enabled { self.curve.preamp } else { 0. };
        let risk =
            f64::from(volume) * 10f64.powf((margin.boost_db + f64::from(preamp)) / 20.) > 1.0000001;
        let mut label = format!(
            "EQ {} · {rate} Hz · pré {preamp:+.1} dB · reforço {:.2} dB · atenuação sugerida {} dB",
            if self.enabled { "ligado" } else { "desligado" },
            margin.boost_db,
            margin.attenuation_db
        );
        if margin.remaining_db > 1e-7 {
            label.push_str(&format!(
                " · reduza reforços em pelo menos {:.2} dB",
                margin.remaining_db
            ));
        }
        for (hz, unavailable) in EQ_HZ.into_iter().zip(margin.unavailable) {
            if unavailable {
                label.push_str(&format!(" · {hz} Hz indisponível"));
            }
        }
        if risk {
            label.push_str(" · risco de saturação após volume para entrada de pico 1");
        }
        Ok(label)
    }
}

impl EqState {
    pub fn describe(self, volume: f32) -> String {
        let Some(rate) = self.rate else {
            return format!(
                "EQ {} · sem saída",
                if self.requested.enabled {
                    "ligado"
                } else {
                    "desligado"
                }
            );
        };
        let mut text = self
            .active
            .describe(rate, volume)
            .unwrap_or_else(|e| e.to_string());
        if self.target.is_some() {
            text.push_str(" · em transição");
        }
        if self.requested != self.active || self.target.is_some() {
            text.push_str(&format!(
                " · solicitado {} · pré {:+.1} dB · {} frames na fila",
                if self.requested.enabled {
                    "ligado"
                } else {
                    "desligado"
                },
                self.requested.curve.preamp,
                self.queued_frames
            ));
        }
        text
    }
}
