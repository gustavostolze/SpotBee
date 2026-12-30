// Executado apenas no diretório descartável criado por ensaio.py.
use spotibee_core::*;
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

#[cfg(not(base))]
mod carga;

fn wait(mut ready: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ready() {
        assert!(t.elapsed() < Duration::from_secs(3), "sem resposta");
        thread::sleep(Duration::from_micros(100));
    }
}

fn restore(config: &AppConfig) -> Result<PlayerController> {
    let p = PlayerController::new(0.4)?;
    p.restore_desktop(config.clone())?;
    wait(|| p.snapshot().status == PlaybackStatus::Paused);
    Ok(p)
}

fn sample(t: Instant, p: &PlayerController) -> Result<()> {
    let status = fs::read_to_string("/proc/self/status")?;
    let stat = fs::read_to_string("/proc/self/stat")?;
    let io = fs::read_to_string("/proc/self/io")?;
    let read = |s: &str, k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let ticks: u64 = stat
        .split_whitespace()
        .skip(13)
        .take(2)
        .map(|n| n.parse::<u64>().unwrap())
        .sum();
    let mut temp = 0;
    let mut descriptors = 0;
    for item in fs::read_dir("/proc/self/fd")? {
        let path = item?.path();
        descriptors += 1;
        if fs::read_link(&path).is_ok_and(|f| f.to_string_lossy().contains("(deleted)")) {
            temp += fs::metadata(path).map_or(0, |m| m.len());
        }
    }
    println!(
        "sample {:.3} {} {} {} {} {} {} {} {} {} {}",
        t.elapsed().as_secs_f64(),
        ticks,
        read(&status, "VmRSS:"),
        read(&status, "VmHWM:"),
        read(&status, "Threads:"),
        descriptors,
        temp,
        read(&io, "rchar:"),
        read(&io, "read_bytes:"),
        read(&io, "write_bytes:"),
        p.snapshot().position_ms
    );
    #[cfg(not(base))]
    println!("metrics {:?}", p.output_metrics());
    Ok(())
}

fn command(p: &PlayerController, n: u64) -> Result<()> {
    let mode = if n % 2 == 0 {
        RepeatMode::One
    } else {
        RepeatMode::All
    };
    let t = Instant::now();
    p.set_repeat_mode(mode)?;
    wait(|| p.snapshot().repeat_mode == mode);
    println!("command {} {}", mode, t.elapsed().as_micros());
    Ok(())
}

fn page(c: &LibraryService, offset: usize) -> Result<()> {
    let t = Instant::now();
    let rows = c.track_page("", 50, offset)?;
    let us = t.elapsed().as_micros();
    assert_eq!(rows.len(), 50);
    assert_eq!(rows[0].track.id, offset as i64 + 1);
    println!("page {offset} {us}");
    Ok(())
}

fn main() -> Result<()> {
    let root = std::env::current_dir()?;
    assert!(root.starts_with("/tmp") && root.join("driver.py").is_file());
    assert_eq!(
        std::env::var_os("ALSA_CONFIG_PATH").unwrap(),
        root.join("saida.conf")
    );
    let profile = std::env::args().nth(1).unwrap();
    let config = AppConfig::from_base_dir(root);
    let c = LibraryService::open(&AppConfig::from_base_dir(
        Path::new("catalogo").canonicalize()?,
    ))?;
    page(&c, 0)?;
    let p = restore(&config)?;
    #[cfg(not(base))]
    let _watch = carga::configure(&profile, &config, &p)?;
    #[cfg(base)]
    assert_eq!(profile, "base");
    let t = Instant::now();
    p.resume()?;
    #[cfg(not(base))]
    {
        wait(|| p.output_metrics().media_frames > 0);
        println!("media_us {}", t.elapsed().as_micros());
    }
    wait(|| p.snapshot().position_ms > 0);
    println!("position_us {}", t.elapsed().as_micros());
    sample(t, &p)?;
    #[cfg(not(base))]
    if matches!(profile.as_str(), "pilot" | "hour") {
        return carga::run(&profile, t, p, config, c);
    }
    for i in 0..50 {
        command(&p, i)?;
        page(&c, (i * 1900) as usize)?;
    }
    thread::sleep(Duration::from_secs(3).saturating_sub(t.elapsed()));
    sample(t, &p)?;
    assert!((2700..3400).contains(&p.snapshot().position_ms));
    #[cfg(not(base))]
    {
        assert_eq!(p.output_metrics().missing_frames, 0);
        println!("dsp {:?} {:?}", p.equalizer(), p.replay_gain());
    }
    p.flush_desktop()?;
    Ok(())
}
