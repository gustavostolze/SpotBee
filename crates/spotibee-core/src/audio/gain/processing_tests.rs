use super::*;

fn choose(db: f64, peak: Option<f64>) -> GainChoice {
    ReplayGain {
        track_gain_db: Some(db),
        track_peak: peak,
        ..Default::default()
    }
    .choose(GainMode::Track)
}

#[test]
fn ganho_respeita_teto_e_ausencia_de_pico() {
    for (db, peak, expected) in [
        (-6., Some(0.9), 0.5011872),
        (6., Some(0.8), 1.25),
        (3., Some(0.5), 1.4125376),
        (0., Some(1.2), 0.8333333),
        (6., None, 1.),
        (-6., Some(-2.), 0.5011872),
    ] {
        let level = choose(db, peak).level();
        assert!((level.factor - expected).abs() < 1e-6);
    }
    let tags = ReplayGain {
        album_gain_db: Some(6.),
        album_peak: Some(0.8),
        track_peak: Some(0.95),
        ..Default::default()
    };
    let level = tags.choose(GainMode::Album).level();
    assert!(level.inconsistent && level.limited);
    assert!((level.factor - 1. / 0.95).abs() < 1e-6);
    assert_eq!(
        ReplayGain {
            album_peak: None,
            ..tags
        }
        .choose(GainMode::Album)
        .level()
        .factor,
        1.
    );
}

#[test]
fn ganho_rampa_interrompida_e_teto_imediato() {
    for (rate, n) in [(44100, 441), (48000, 480)] {
        let mut g = GainStage::default();
        g.change(choose(6., Some(0.5)), rate);
        let mut frames = vec![1.; n - 1];
        g.process(&mut frames, 1);
        assert!(g.factor() < 1.9952624 && g.factor() > 1.99);
        let mid = g.factor();
        g.change(choose(-6., Some(0.8)), rate);
        let mut stereo = [1., -1.];
        g.process(&mut stereo, 2);
        assert!(stereo[0] <= 1.25 && stereo[0] < mid);
        assert_eq!(stereo[0], -stereo[1]);
        for part in frames.chunks_mut(71) {
            g.process(part, 1);
        }
        assert_eq!(g.factor(), g.choice.level().factor);
        assert!(!g.moving());
    }
}

#[test]
fn ganho_pcm_desligado_e_album_continuo() {
    let mut pcm: Vec<_> = (0..960)
        .map(|i| if i % 3 == 0 { 0. } else { 0.8 })
        .collect();
    let original = pcm.clone();
    GainStage::default().process(&mut pcm, 2);
    assert_eq!(pcm, original);
    let album = ReplayGain {
        album_gain_db: Some(-4.),
        album_peak: Some(0.95),
        ..Default::default()
    }
    .choose(GainMode::Album);
    let mut reference = pcm.clone();
    GainStage::new(album).process(&mut reference, 2);
    GainStage::new(album).process(&mut pcm[..240], 2);
    GainStage::new(album).process(&mut pcm[240..], 2);
    assert_eq!(pcm, reference);
    assert!(pcm.iter().all(|x| x.is_finite()));
}

#[test]
fn ganho_custo_de_blocos_e_risco_posterior() {
    for choice in [GainChoice::default(), choose(6., Some(0.8))] {
        let mut stage = GainStage::new(choice);
        let n = if cfg!(debug_assertions) { 100 } else { 100000 };
        let mut samples = [0f32; 960];
        let start = std::time::Instant::now();
        for _ in 0..n {
            samples.fill(0.8);
            stage.process(&mut samples, 2);
            std::hint::black_box(&samples);
        }
        let elapsed = start.elapsed();
        assert!(samples.iter().all(|&x| x <= 1. && x.is_finite()));
        if choice.mode == GainMode::Track {
            assert_eq!(samples[0] * 1.5, 1.5);
        }
        eprintln!(
            "elapsed {:?} {elapsed:?} por {n} blocos estéreo de 480 frames",
            choice.mode
        );
    }
}
