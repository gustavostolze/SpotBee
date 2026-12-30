use super::*;

const RATES: [u32; 5] = [32000, 44100, 48000, 96000, 192000];

#[test]
fn curva_inteira_valida_antes_de_aplicar() -> Result<()> {
    for x in [-12.01, 12.01, f32::NAN, f32::INFINITY] {
        assert!(EqCurve::new(x, [0.; 10]).is_err());
        assert!(EqCurve::default().band(31, x).is_err());
    }
    assert!(EqCurve::default().band(30, 1.).is_err());
    assert_eq!(EqCurve::default().band(62, -1.2)?.bands()[1], -1.2);
    Ok(())
}

fn build(rate: u32, curve: EqCurve) -> Result<Equalizer> {
    Equalizer::new(
        rate,
        2,
        EqSettings {
            curve,
            enabled: true,
        },
    )
}

#[test]
fn identidade_pre_ganho_e_nyquist() -> Result<()> {
    for rate in RATES {
        let signal = [-0., -1.8, 0., 1.5, 0.12345679, -0.5];
        for enabled in [true, false] {
            let curve = if enabled {
                EqCurve::default()
            } else {
                EqCurve::new(12., [12.; 10])?
            };
            let mut filter = Equalizer::new(rate, 2, EqSettings { enabled, curve })?;
            let mut block = signal;
            filter.process(&mut block)?;
            assert_eq!(block.map(f32::to_bits), signal.map(f32::to_bits));
        }
        let mut block = signal;
        let mut filter = build(rate, EqCurve::new(6., [0.; 10])?)?;
        filter.process(&mut block)?;
        assert!((block[3] - 2.9928935).abs() < 1e-6);
        let top = build(rate, EqCurve::default().band(16000, 12.)?)?;
        assert_eq!(top.margin().unavailable[9], rate == 32000);
        assert_eq!(
            top.margin().attenuation_db,
            if rate == 32000 { 0 } else { 12 }
        );
    }
    Ok(())
}

#[test]
fn resposta_nos_centros_e_canais_opostos() -> Result<()> {
    let mut worst = 0f64;
    for rate in RATES {
        for hz in EQ_HZ {
            if hz * 2 >= rate {
                continue;
            }
            for db in [-12., 12.] {
                let mut filter = build(rate, EqCurve::default().band(hz, db)?)?;
                let mut power = 0.;
                let mut input = 0.;
                let n = rate / hz.min(48) * 10;
                for i in 0..2 * n {
                    let x = (std::f64::consts::TAU * f64::from(i) * f64::from(hz) / f64::from(rate))
                        .sin() as f32;
                    let mut pair = [x, -x];
                    filter.process(&mut pair)?;
                    assert_eq!(pair[0], -pair[1]);
                    if i >= n {
                        power += f64::from(pair[0]).powi(2);
                        input += f64::from(x).powi(2);
                    }
                }
                let error = (10. * (power / input).log10() - f64::from(db)).abs();
                assert!(error < 0.1, "{hz} Hz {rate} {db} dB {error}");
                worst = worst.max(error);
            }
        }
    }
    eprintln!("erro máximo {worst} dB");
    Ok(())
}

#[test]
fn sobreposicao_e_margem_manual() -> Result<()> {
    let filter = build(48000, EqCurve::default().band(1000, 6.)?.band(2000, 6.)?)?;
    let db = filter.response(1000.);
    assert!((db - 7.12).abs() < 0.01);
    let m = filter.margin();
    assert!(m.boost_db > db && m.boost_db < 8.);
    assert_eq!(m.attenuation_db, 8);
    eprintln!("ganho em 1 kHz {db} dB, máximo {} dB", m.boost_db);
    for rate in RATES {
        for db in [12., -12.] {
            let mut filter = build(rate, EqCurve::new(db, [db; 10])?)?;
            assert_eq!(filter.margin().remaining_db > 0., db > 0.);
            let mut samples = vec![0.; 2 * rate as usize];
            samples[0] = 1.;
            filter.process(&mut samples)?;
            assert!(
                samples
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|s| s[0].is_finite() && s[1] == 0.)
            );
            assert!(
                samples[samples.len() - 100..]
                    .iter()
                    .all(|x| x.abs() < 1e-6)
            );
        }
    }
    Ok(())
}

#[test]
fn estouro_desarma_filtro_sem_publicar_infinito() -> Result<()> {
    let mut eq = build(48000, EqCurve::new(12., [12.; 10])?)?;
    let mut block = [f32::MAX, 0.2];
    assert!(eq.process(&mut block).is_err());
    assert_eq!(block, [f32::MAX, 0.2]);
    eq.process(&mut block)?;
    assert_eq!(block, [f32::MAX, 0.2]);
    Ok(())
}

#[test]
fn custo_eq_estavel() -> Result<()> {
    let n = if cfg!(debug_assertions) { 100 } else { 10000 };
    for db in [0., 3.] {
        let mut eq = build(48000, EqCurve::new(-db, [db; 10])?)?;
        let start = std::time::Instant::now();
        let mut buffer = [0.; 960];
        for _ in 0..n {
            buffer.fill(0.25);
            eq.process(&mut buffer)?;
            std::hint::black_box(&buffer);
        }
        eprintln!("elapsed {db} dB, {n} blocos {:?} ", start.elapsed());
    }
    Ok(())
}

#[test]
fn margem_exemplo_apos_volume() -> Result<()> {
    let curve = EqCurve::new(-8., [0.; 10])?
        .band(1000, 6.)?
        .band(2000, 6.)?;
    let settings = EqSettings {
        enabled: true,
        curve,
    };
    assert!(!settings.describe(48000, 1.)?.contains("risco"));
    assert!(settings.describe(48000, 1.5)?.contains("risco"));
    assert!(
        settings
            .describe(32000, 1.)?
            .contains("16000 Hz indisponível")
    );
    let mut filter = build(48000, curve)?;
    let mut peak = 0f32;
    for i in 0..4800 {
        let mut pcm = [0.8 * (std::f32::consts::TAU * (i % 48) as f32 / 48.).sin(); 2];
        filter.process(&mut pcm)?;
        if i > 2400 {
            peak = peak.max(pcm[0].abs());
        }
    }
    assert!((peak - 0.723).abs() < 0.002);
    assert!(peak * 1.5 > 1.);
    Ok(())
}
