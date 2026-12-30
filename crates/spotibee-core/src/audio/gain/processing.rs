use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainLevel {
    pub factor: f32,
    pub effective_db: f64,
    pub limited: bool,
    pub inconsistent: bool,
    pub incomplete: bool,
    pub(super) ceiling: f32,
}

impl GainChoice {
    pub fn level(self) -> GainLevel {
        let requested = self.requested_db.map_or(1., |db| 10f64.powf(db / 20.));
        let individual = self.track_peak.unwrap_or_default();
        let inconsistent =
            self.source == GainSource::Album && self.peak.is_some_and(|album| individual > album);
        let peak = if self.source == GainSource::Album {
            self.peak.unwrap_or(1.).max(individual)
        } else {
            self.peak.unwrap_or(1.)
        };
        let ceiling = if self.requested_db.is_none() {
            f64::INFINITY
        } else {
            peak.recip()
        };
        let target = requested.min(ceiling);
        GainLevel {
            factor: target as f32,
            effective_db: 20. * target.log10(),
            limited: requested > ceiling,
            inconsistent,
            incomplete: self.requested_db.is_some() && self.peak.is_none(),
            ceiling: ceiling as f32,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GainStage {
    pub choice: GainChoice,
    pub level: GainLevel,
    initial: f32,
    frames: u32,
    elapsed: u32,
}

impl Default for GainStage {
    fn default() -> Self {
        Self::new(GainChoice::default())
    }
}

impl GainStage {
    pub fn new(choice: GainChoice) -> Self {
        let level = choice.level();
        Self {
            choice,
            level,
            initial: level.factor,
            frames: 0,
            elapsed: 0,
        }
    }

    pub fn moving(&self) -> bool {
        self.elapsed < self.frames
    }

    pub fn after(mut self, frames: u64) -> Self {
        self.elapsed = self
            .elapsed
            .saturating_add(frames.min(u32::MAX as u64) as u32)
            .min(self.frames);
        self
    }

    pub fn factor(&self) -> f32 {
        if !self.moving() {
            return self.level.factor;
        }
        let t = f64::from(self.elapsed) / f64::from(self.frames);
        (f64::from(self.initial) * (1. - t) + f64::from(self.level.factor) * t) as f32
    }

    pub fn change(&mut self, choice: GainChoice, rate: u32) {
        if self.choice == choice {
            return;
        }
        let previous = self.factor();
        *self = Self::new(choice);
        self.initial = previous.min(self.level.ceiling);
        if self.initial != self.level.factor {
            self.frames = rate.div_ceil(100);
        }
    }

    pub fn process(&mut self, pcm: &mut [f32], channels: usize) {
        if !self.moving() && self.level.factor == 1. {
            return;
        }
        let ramp = (self.frames - self.elapsed) as usize;
        let (first, rest) = pcm.split_at_mut((ramp * channels).min(pcm.len()));
        for frame in first.chunks_exact_mut(channels) {
            self.elapsed += 1;
            scale(frame, self.factor());
        }
        scale(rest, self.level.factor);
    }
}

fn scale(pcm: &mut [f32], factor: f32) {
    for x in pcm {
        *x = (*x * factor).clamp(f32::MIN, f32::MAX);
    }
}
