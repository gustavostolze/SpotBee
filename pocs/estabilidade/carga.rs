use super::*;

pub fn configure(
    profile: &str,
    config: &AppConfig,
    p: &PlayerController,
) -> Result<Option<RootObserver>> {
    let all = matches!(profile, "all" | "pilot" | "hour");
    if all || profile == "gain" {
        p.set_replay_gain(GainMode::Track)?;
    }
    if all || profile == "eq" {
        p.set_equalizer(EqSettings {
            enabled: true,
            curve: EqCurve::new(-5., [2.; 10])?,
        })?;
    }
    if all || profile == "watch" {
        let mut lib = LibraryService::open(config)?;
        lib.set_monitoring(1, true)?;
        let obs = lib.observe_roots(|| {})?;
        assert!(obs.status()[0].active);
        return Ok(Some(obs));
    }
    Ok(None)
}

fn catalog(c: &LibraryService, round: u64) -> Result<()> {
    let t = Instant::now();
    let rule = SmartRule::parse(r#"{"version":1,"rule":"never_played"}"#)?;
    let view = c.evaluate_smart(&rule, 1_800_000_000)?;
    assert_eq!(view.total, 100000);
    println!("evaluation {}", t.elapsed().as_micros());
    for i in 0..10 {
        let offset = 90000 + 950 * i;
        let t = Instant::now();
        let (_, rows) = c.smart_page(&view, "", None, 50, offset)?;
        assert_eq!(rows[0].track.id, offset as i64 + 1);
        println!("smart {offset} {}", t.elapsed().as_micros());
        page(c, offset)?;
        assert_eq!(
            c.load_queue_page(50, offset as u32)?[0].track.id,
            offset as i64 + 1
        );
    }
    let t = Instant::now();
    assert_eq!(c.track_page("Faixa", 50, 99950)?[49].track.id, 100000);
    println!("fts {}", t.elapsed().as_micros());
    let t = Instant::now();
    let (n, rows) = c.collection_page(&Collection::LocalTracks, "faixa", 50, 99950)?;
    assert_eq!((n, rows[49].track.id), (100000, 100000));
    println!("filter {}", t.elapsed().as_micros());
    let t = Instant::now();
    let batch = Batch {
        source: Collection::Tracks,
        query: String::new(),
        selection: Selection::new(100000, 0..100000),
    };
    c.freeze_batch(&batch, c.view_revision()?)?;
    assert_eq!(c.first_in_batch(&batch)?.id, 1);
    let mark = Some(if round % 2 == 0 { 40 } else { 80 });
    assert_eq!(c.apply_batch(&batch, BatchAction::Rate(mark))?, 100000);
    assert_eq!(c.track_page("", 1, 99999)?[0].rating, mark);
    assert!(c.smart_page(&view, "", None, 1, 0).is_err());
    println!("batch {}", t.elapsed().as_micros());
    Ok(())
}

fn refresh(
    lib: &mut LibraryService,
    obs: &mut RootObserver,
    path: &Path,
    round: u64,
) -> Result<()> {
    let tmp = path.join("entrada.part");
    fs::hard_link(path.join("0.wav"), &tmp)?;
    fs::rename(tmp, path.join(format!("nova-{round}.wav")))?;
    fs::copy(
        if round % 2 == 0 {
            "blue.png"
        } else {
            "red.png"
        },
        path.join("cover.tmp"),
    )?;
    fs::rename(path.join("cover.tmp"), path.join("cover.png"))?;
    let mut id = None;
    wait(|| {
        id = obs.take_due();
        id.is_some()
    });
    let before = lib.view_revision()?;
    for source in [id, None] {
        let r = lib.refresh_observed(Some(obs), source, || false, |_| {})?;
        println!("refresh {source:?} {r:?}");
        assert_eq!((r.failed, r.missing, r.pruned), (0, 0, 0));
    }
    assert_ne!(lib.view_revision()?, before);
    let s = &obs.status()[0];
    println!("watch {} {} {}", s.events, s.paths, s.passes);
    assert!(s.paths <= 1024 && lib.count_tracks("")? == 10001 + round as usize);
    Ok(())
}

#[derive(Default)]
struct Starts {
    cursor: StartCursor,
    counts: std::collections::BTreeMap<i64, u64>,
    total: u64,
    last: Option<i64>,
    fifo: std::collections::VecDeque<i64>,
}

impl Starts {
    fn drain(&mut self, p: &PlayerController, t: Instant) -> Result<()> {
        while let Some(e) = p.try_recv_event()? {
            match e {
                PlayerEvent::Error(e) => panic!("{e:?}"),
                PlayerEvent::TrackChanged { track, start, .. } => {
                    assert!(self.cursor.accept(start));
                    if start.occurrence != self.last && start.occurrence.is_some_and(|id| id > 8) {
                        assert_eq!(self.fifo.pop_front(), Some(track.id));
                    }
                    self.last = start.occurrence;
                    self.total += 1;
                    assert_eq!(self.total, start.execution);
                    *self.counts.entry(track.id).or_default() += 1;
                    println!(
                        "start {:.3} {} {} {} {:?}",
                        t.elapsed().as_secs_f64(),
                        track.id,
                        track.codec,
                        start.execution,
                        start.occurrence
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn change(
    p: &PlayerController,
    library: &LibraryService,
    presets: &[EqPreset; 2],
    round: u64,
) -> Result<()> {
    let mode = [GainMode::Off, GainMode::Track, GainMode::Album][round as usize % 3];
    let key = presets[round as usize % 2].key;
    let client = AudioClient::Desktop;
    library.configure_eq(client, EqAction::Select(key))?;
    let eq = library.configure_eq(client, EqAction::Enabled(mode != GainMode::Off))?;
    p.set_equalizer(eq.settings)?;
    p.set_replay_gain(mode)?;
    let t = Instant::now();
    p.pause()?;
    wait(|| p.snapshot().status == PlaybackStatus::Paused);
    println!("pause_us {} {mode:?} {key:?}", t.elapsed().as_micros());
    thread::sleep(Duration::from_millis(150));
    if p.snapshot().current_track.is_some_and(|x| x.codec == "wav") {
        p.seek_ms(350)?;
        wait(|| p.snapshot().position_ms.abs_diff(350) < 100);
        println!("seek {}", p.snapshot().position_ms);
    }
    p.resume()?;
    wait(|| p.snapshot().status == PlaybackStatus::Playing);
    Ok(())
}

pub fn run(
    profile: &str,
    t: Instant,
    p: PlayerController,
    config: AppConfig,
    c: LibraryService,
) -> Result<()> {
    let block = if profile == "hour" { 600 } else { 15 };
    let library = LibraryService::open(&config)?;
    let presets = [
        library.create_preset("A", EqCurve::new(-4., [1.; 10])?)?,
        library.create_preset("B", EqCurve::new(-5., [-1.; 10])?)?,
    ];
    let path = Path::new("cópias").canonicalize()?;
    let scan = AppConfig::from_base_dir(Path::new("scanner"));
    let mut lib = LibraryService::open(&scan)?;
    let r = lib.scan_directory(&path, ScanOptions::default(), |_| {})?;
    println!("scan {r:?}");
    assert_eq!(r.added, 10000);
    lib.set_monitoring(r.root_id, true)?;
    let mut obs = lib.observe_roots(|| {})?;
    let mut starts = Starts::default();
    let mut next_action = 0;
    let mut previous = 0;
    let mut round = 0;
    let mut next_sample = 0;
    let mut last_frames = 0;
    let mut verifier = None;
    while t.elapsed().as_secs() < 6 * block {
        let sec = t.elapsed().as_secs();
        let phase = sec / block;
        starts.drain(&p, t)?;
        if sec >= next_sample {
            sample(t, &p)?;
            let m = p.output_metrics();
            assert!(m.media_frames > last_frames);
            assert_eq!(
                (m.missing_frames, m.stream_errors, m.clipped_samples),
                (0, 0, 0)
            );
            last_frames = m.media_frames;
            next_sample = sec + if block == 600 { 10 } else { 2 };
        }
        if phase != previous {
            previous = phase;
            next_action = sec;
            round = 0;
            if phase == 4 {
                let scan = scan.clone();
                verifier = Some(thread::spawn(move || {
                    LibraryService::open(&scan)?.verify_content(true, || false)
                }));
            }
        }
        if sec >= next_action {
            // No perfil nominal emitir controles com áudio em curso. A disputa
            // no último frame é reproduzida separadamente na bancada PCM.
            let now = p.snapshot();
            if matches!(phase, 1 | 3)
                && (now.position_ms < 150 || now.duration_ms.saturating_sub(now.position_ms) < 500)
            {
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            println!("action {sec} {phase} {round}");
            match phase {
                0 | 5 => {
                    page(&c, 0)?;
                    assert_eq!(library.count_tracks("")?, 8);
                }
                1 => {
                    if round % 2 == 0 {
                        let items = library.track_page("", 2, 0)?;
                        for item in items {
                            p.enqueue(item.track.id, true)?;
                            starts.fifo.push_back(item.track.id);
                        }
                    }
                    p.set_repeat_mode(if round % 3 == 1 {
                        RepeatMode::One
                    } else {
                        RepeatMode::All
                    })?;
                }
                2 => {
                    if p.snapshot().repeat_mode != RepeatMode::All {
                        p.set_repeat_mode(RepeatMode::All)?;
                    }
                    catalog(&c, round)?;
                }
                3 => change(&p, &library, &presets, round)?,
                4 => refresh(&mut lib, &mut obs, &path, round)?,
                _ => unreachable!(),
            }
            round += 1;
            next_action = if block == 600 {
                phase * block + round * [30, 15, 20, 10, 30, 30][phase as usize]
            } else {
                sec + 5
            };
        }
        thread::sleep(Duration::from_millis(50));
    }
    p.flush_desktop()?;
    starts.drain(&p, t)?;
    sample(t, &p)?;
    let end = p.snapshot();
    println!("saved {end:?}");
    assert!(starts.fifo.is_empty());
    assert_eq!(starts.counts.len(), 8);
    println!("last {:?} counts {:?}", starts.last, starts.counts);
    for row in library.track_page("", 8, 0)? {
        assert_eq!(starts.counts[&row.track.id], row.play_count);
    }
    assert_eq!(p.output_metrics().missing_frames, 0);
    drop(p);
    if let Some(job) = verifier {
        let verified = job.join().unwrap()?;
        println!("verified {verified}");
        assert!(verified >= 1000);
    }
    let player = restore(&config)?;
    let restored = player.snapshot();
    println!("restored {restored:?}");
    assert_eq!(restored.occurrence_id, end.occurrence_id);
    assert_eq!(restored.queue_index, end.queue_index);
    assert_eq!(restored.shuffle, end.shuffle);
    assert_eq!(restored.queue_len, end.queue_len);
    assert_eq!(restored.position_ms, end.position_ms);
    assert_eq!(restored.current_track, end.current_track);
    thread::sleep(Duration::from_secs(2));
    sample(t, &player)?;
    println!("completed {:?} {}", t.elapsed(), starts.total);
    Ok(())
}
