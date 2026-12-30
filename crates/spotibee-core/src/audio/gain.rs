mod processing;
mod report;
pub use processing::GainLevel;
pub(crate) use processing::GainStage;
pub use report::GainReport;

use crate::ReplayGain;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GainMode {
    #[default]
    Off,
    Track,
    Album,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GainSource {
    #[default]
    Disabled,
    Missing,
    Unavailable,
    Track,
    Album,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct GainChoice {
    pub mode: GainMode,
    pub source: GainSource,
    pub requested_db: Option<f64>,
    pub peak: Option<f64>,
    pub track_peak: Option<f64>,
    pub invalid: bool,
}

pub(crate) fn valid_db(db: f64) -> bool {
    let factor = 10f64.powf(db / 20.) as f32;
    db.is_finite() && factor.is_finite() && factor > 0.
}

pub(crate) fn valid_peak(peak: f64) -> bool {
    peak.is_finite() && peak > 0. && (1. / peak) as f32 > 0.
}

impl ReplayGain {
    pub(crate) fn validated(&self) -> Self {
        Self {
            track_gain_db: self.track_gain_db.filter(|&db| valid_db(db)),
            album_gain_db: self.album_gain_db.filter(|&db| valid_db(db)),
            track_peak: self.track_peak.filter(|&p| valid_peak(p)),
            album_peak: self.album_peak.filter(|&p| valid_peak(p)),
        }
    }

    pub fn choose(&self, mode: GainMode) -> GainChoice {
        if mode == GainMode::Off {
            return GainChoice::default();
        }
        let Self {
            track_gain_db: track,
            album_gain_db: album,
            track_peak,
            album_peak,
        } = self.validated();
        let (source, requested_db, peak) = if mode == GainMode::Album && album.is_some() {
            (GainSource::Album, album, album_peak)
        } else if track.is_some() {
            (GainSource::Track, track, track_peak)
        } else {
            (GainSource::Missing, None, None)
        };
        GainChoice {
            mode,
            source,
            requested_db,
            peak,
            track_peak,
            invalid: (mode == GainMode::Album
                && (album != self.album_gain_db || album_peak != self.album_peak))
                || track != self.track_gain_db
                || track_peak != self.track_peak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaygain_resolve_combinacoes_inclusive_album_zero() {
        for track_gain_db in [None, Some(1.25), Some(f64::NAN)] {
            for album_gain_db in [None, Some(0.), Some(f64::INFINITY)] {
                let tags = ReplayGain {
                    track_gain_db,
                    album_gain_db,
                    track_peak: Some(0.8),
                    album_peak: Some(1.2),
                };
                assert_eq!(tags.choose(GainMode::Off), GainChoice::default());
                let t = tags.choose(GainMode::Track);
                if track_gain_db == Some(1.25) {
                    assert_eq!((t.source, t.peak), (GainSource::Track, Some(0.8)));
                } else {
                    assert_eq!((t.source, t.peak), (GainSource::Missing, None));
                }
                let a = tags.choose(GainMode::Album);
                if album_gain_db == Some(0.) {
                    assert_eq!(
                        (a.source, a.requested_db, a.peak),
                        (GainSource::Album, Some(0.), Some(1.2))
                    );
                } else {
                    assert_eq!(
                        (a.source, a.requested_db, a.peak),
                        (t.source, t.requested_db, t.peak)
                    );
                }
            }
        }
        for peak in [0., -1., f64::NAN, f64::INFINITY, f64::MAX] {
            let choice = ReplayGain {
                album_gain_db: Some(-6.42),
                album_peak: Some(peak),
                track_peak: Some(0.8),
                ..Default::default()
            }
            .choose(GainMode::Album);
            assert!(choice.invalid);
            assert_eq!(choice.source, GainSource::Album);
            assert_eq!(choice.peak, None);
        }
    }
}

#[cfg(test)]
mod processing_tests;
