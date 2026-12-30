use super::*;
use std::collections::VecDeque;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct EqState {
    pub requested: EqSettings,
    pub active: EqSettings,
    pub target: Option<EqSettings>,
    pub rate: Option<u32>,
    pub queued_frames: u64,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Timeline {
    pub requested: EqSettings,
    rate: Option<u32>,
    active: EqSettings,
    changes: VecDeque<(u64, u64, EqSettings)>,
}

impl Timeline {
    pub fn new(settings: EqSettings, rate: Option<u32>) -> Self {
        Self {
            requested: settings,
            rate,
            active: if rate.is_some() {
                settings
            } else {
                Default::default()
            },
            changes: VecDeque::new(),
        }
    }

    pub fn at(&self, now: u64) -> EqState {
        let mut state = EqState {
            requested: self.requested,
            rate: self.rate,
            active: self.active,
            ..Default::default()
        };
        for &(start, end, target) in &self.changes {
            if now <= start {
                state.queued_frames = start - now;
                break;
            }
            if now < end {
                state.target = Some(target);
                break;
            }
            state.active = target;
        }
        state
    }
}

#[derive(Clone)]
struct Fade {
    bank: Equalizer,
    settings: EqSettings,
    elapsed: u32,
}

#[derive(Clone)]
pub(crate) struct LiveEq {
    bank: Equalizer,
    active: EqSettings,
    requested: EqSettings,
    fade: Option<Fade>,
    history: VecDeque<f32>,
    limit: usize,
    frames: u32,
    produced: u64,
    changes: VecDeque<(u64, u64, EqSettings)>,
}

impl LiveEq {
    pub fn new(rate: u32, channels: u16, settings: EqSettings, now: u64) -> Result<Self> {
        let frames = rate.div_ceil(50);
        let limit = (frames as usize * usize::from(channels)).min(65536) / usize::from(channels)
            * usize::from(channels);
        Ok(Self {
            bank: Equalizer::new(rate, channels, settings)?,
            active: settings,
            requested: settings,
            fade: None,
            history: VecDeque::with_capacity(limit),
            limit,
            frames,
            produced: now,
            changes: VecDeque::new(),
        })
    }

    pub fn select(&mut self, settings: EqSettings) {
        self.requested = settings;
    }

    pub fn changed(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn publish(&mut self, timeline: &mut Timeline, now: u64) {
        timeline.changes.append(&mut self.changes);
        while timeline
            .changes
            .front()
            .is_some_and(|&(_, end, _)| end <= now)
        {
            if let Some((_, _, active)) = timeline.changes.pop_front() {
                timeline.active = active;
            }
        }
    }

    fn remember(&mut self, pcm: &[f32]) {
        let samples = &pcm[pcm.len().saturating_sub(self.limit)..];
        let discard = (self.history.len() + samples.len()).saturating_sub(self.limit);
        self.history.drain(..discard);
        self.history.extend(samples);
    }

    fn start(&mut self) -> Result<()> {
        let channels = self.bank.state.len();
        let mut bank = Equalizer::new(self.bank.rate, channels as u16, self.requested)?;
        if !bank.bypass() {
            for (i, &sample) in self.history.iter().enumerate() {
                if !bank.sample(i % channels, sample).is_finite() {
                    return Err(SpotibeeError::Audio("falha ao preparar EQ".into()));
                }
            }
        }
        self.changes.push_back((
            self.produced,
            self.produced + u64::from(self.frames),
            self.requested,
        ));
        self.fade = Some(Fade {
            bank,
            settings: self.requested,
            elapsed: 0,
        });
        Ok(())
    }

    pub fn process(&mut self, pcm: &mut [f32]) -> Result<()> {
        let channels = self.bank.state.len();
        let n = pcm.len() / channels;
        let end = self.produced + n as u64;
        let result = self.render(pcm, channels);
        self.produced = end;
        if result.is_err() {
            self.fade = None;
            self.bank.peaks.clear();
            self.bank.factor = 1.;
            self.active = EqSettings::default();
            self.requested = self.active;
            self.changes.push_back((end, end, self.active));
        }
        result
    }

    fn render(&mut self, mut pcm: &mut [f32], channels: usize) -> Result<()> {
        while !pcm.is_empty() {
            if self.fade.is_none() && self.active != self.requested {
                self.start()?;
            }
            let Some(fade) = &self.fade else {
                self.remember(pcm);
                return self.bank.process(pcm);
            };
            let len = pcm
                .len()
                .min((self.frames - fade.elapsed) as usize * channels);
            let (part, rest) = pcm.split_at_mut(len);
            self.remember(part);
            if let Some(fade) = &mut self.fade {
                for frame in part.chunks_exact_mut(channels) {
                    fade.elapsed += 1;
                    let weight = f64::from(fade.elapsed) / f64::from(self.frames);
                    for (ch, x) in frame.iter_mut().enumerate() {
                        let a = self.bank.sample(ch, *x);
                        let b = fade.bank.sample(ch, *x);
                        let y = (f64::from(a) * (1. - weight) + f64::from(b) * weight) as f32;
                        if !y.is_finite() {
                            return Err(SpotibeeError::Audio(
                                "falha numérica na transição do EQ".into(),
                            ));
                        }
                        *x = y;
                    }
                }
                if fade.elapsed == self.frames
                    && let Some(done) = self.fade.take()
                {
                    self.bank = done.bank;
                    self.active = done.settings;
                }
            }
            self.produced += (len / channels) as u64;
            pcm = rest;
        }
        Ok(())
    }
}
