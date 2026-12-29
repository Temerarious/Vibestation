//! Runs one core outside the base title: scripted pad input, frame timing and
//! screenshots.
//!
//! `bench <vs5-host.exe or "inproc"> <core> <game> <seconds> <out dir> [press at seconds:button[:hold ms]]...`
//! (`KEY=VALUE` arguments after the output folder are core options.)

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

use vs5_retro::{Paths, Session, Shared, Status};

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() { 0.0 } else { sorted[((sorted.len() - 1) as f64 * p) as usize] }
}

fn stats(name: &str, times: &[f64], from: f64) {
    let t: Vec<f64> = times.iter().copied().filter(|t| *t >= from).collect();
    if t.len() < 3 {
        println!("{name}: {} frames after {from:.0} s", t.len());
        return;
    }
    let mut gaps: Vec<f64> = t.windows(2).map(|w| (w[1] - w[0]) * 1000.0).collect();
    let fps = (t.len() - 1) as f64 / (t[t.len() - 1] - t[0]);
    gaps.sort_by(f64::total_cmp);
    let late = gaps.iter().filter(|g| **g > 25.0).count();
    println!(
        "{name}: {fps:.1} fps, gap ms p50 {:.1} p95 {:.1} p99 {:.1} max {:.1}, {late} of {} over 25 ms",
        percentile(&gaps, 0.5), percentile(&gaps, 0.95), percentile(&gaps, 0.99), gaps[gaps.len() - 1], gaps.len()
    );
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (host, core, game, secs, out) = (&a[0], PathBuf::from(&a[1]), PathBuf::from(&a[2]), a[3].parse::<f64>().unwrap(), PathBuf::from(&a[4]));
    std::fs::create_dir_all(&out).unwrap();
    let mut presses = Vec::new();
    let mut options = Vec::new();
    for x in &a[5..] {
        if let Some((k, v)) = x.split_once('=') {
            options.push((k.to_string(), v.to_string()));
            continue;
        }
        let mut p = x.split(':');
        let at: f64 = p.next().unwrap().parse().unwrap();
        let bit: u32 = p.next().unwrap().parse().unwrap();
        let hold: f64 = p.next().map_or(150.0, |h| h.parse().unwrap()) / 1000.0;
        presses.push((at, at + hold, bit));
    }
    let shared = Arc::new(Shared::default());
    let external = core.extension().is_some_and(|e| e == "exe") || core.as_os_str() == "pc";
    let pads = std::env::var("BENCH_PAD").ok().and_then(|n| vs5_pad::PadShare::create(&n));
    // BENCH_SYSTEM: the folder with the BIOS files.
    let system = std::env::var_os("BENCH_SYSTEM").map_or_else(|| out.join("system"), PathBuf::from);
    let mut session = if external {
        Session::start_external_isolated(core, game, "bench".into(), shared.clone(), host.as_ref()).unwrap()
    } else {
        let paths = Paths {
            core, game, system, saves: out.join("saves"),
            options: None, default_options: options, port0_device: None,
        };
        if host == "inproc" { Session::start(paths, shared.clone()).unwrap() } else { Session::start_isolated(paths, shared.clone(), host.as_ref()).unwrap() }
    };
    let t0 = Instant::now();
    let (mut seq, mut last_hash) = (0, 0u64);
    let (mut frames, mut changes) = (Vec::new(), Vec::new());
    let mut shot = 0;
    let mut size = (0, 0);
    let mut state = String::new();
    while t0.elapsed().as_secs_f64() < secs {
        let now = t0.elapsed().as_secs_f64();
        let bits = presses.iter().filter(|p| now >= p.0 && now < p.1).fold(0, |b, p| b | 1u32 << p.2);
        shared.buttons[0].store(bits, Ordering::Relaxed);
        if let Some(p) = &pads {
            p.set(0, Some(vs5_retro::external::xinput_from_retro(bits, [0; 4], 0, 0)));
        }
        shared.audio.lock().unwrap().clear();
        let status = shared.status.lock().unwrap().clone();
        let text = format!("{status:?}");
        if text != state {
            println!("[{now:6.2}] {text}");
            state = text;
        }
        if matches!(status, Status::Failed(_) | Status::Stopped) {
            break;
        }
        let mut picture = None;
        {
            let f = shared.frame.lock().unwrap();
            if f.seq != seq && f.width > 0 {
                seq = f.seq;
                frames.push(now);
                size = (f.width, f.height);
                let mut h = DefaultHasher::new();
                for px in f.rgba.as_chunks::<4>().0.iter().step_by(37) {
                    px.hash(&mut h);
                }
                let h = h.finish();
                if h != last_hash {
                    last_hash = h;
                    changes.push(now);
                }
                if now >= shot as f64 * 5.0 {
                    picture = Some((f.rgba.clone(), f.width, f.height));
                }
            }
        }
        if let Some((rgba, w, h)) = picture {
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            ppm.extend(rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(out.join(format!("{:03}s.ppm", now as u32)), ppm).unwrap();
            shot = (now / 5.0) as u32 + 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let ran = t0.elapsed().as_secs_f64();
    session.stop();
    println!("ran {ran:.1} s, frame {}x{}", size.0, size.1);
    let from = std::env::var("BENCH_FROM").ok().and_then(|s| s.parse().ok()).unwrap_or(ran / 3.0);
    stats("delivered", &frames, from);
    stats("changed", &changes, from);
}
