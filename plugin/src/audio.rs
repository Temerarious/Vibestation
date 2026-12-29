//! The core's sound to the default output device (WASAPI through cpal), on
//! a thread of its own that keeps the stream: the core's rate brought to the
//! device's by linear interpolation. When the ring runs dry the output holds
//! silence rather than repeating.

#![cfg_attr(not(windows), allow(dead_code))]

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// Stereo i16 at `src_rate` to `channels`-channel f32 at `dst_rate`.
pub struct Resampler {
    pos: f64,
    prev: [f32; 2],
    next: [f32; 2],
    primed: bool,
}

impl Default for Resampler {
    fn default() -> Self {
        Self { pos: 0.0, prev: [0.0; 2], next: [0.0; 2], primed: false }
    }
}

impl Resampler {
    pub fn fill(&mut self, ring: &mut VecDeque<i16>, src_rate: f64, dst_rate: f64, channels: usize, out: &mut [f32]) {
        let step = if src_rate > 0.0 && dst_rate > 0.0 { src_rate / dst_rate } else { 1.0 };
        let pop = |ring: &mut VecDeque<i16>| {
            let l = ring.pop_front().unwrap_or(0) as f32 / 32768.0;
            let r = ring.pop_front().unwrap_or(0) as f32 / 32768.0;
            [l, r]
        };
        'frames: for frame in out.chunks_mut(channels.max(1)) {
            if !self.primed {
                if ring.len() < 4 {
                    frame.fill(0.0);
                    continue;
                }
                self.prev = pop(ring);
                self.next = pop(ring);
                self.pos = 0.0;
                self.primed = true;
            }
            while self.pos >= 1.0 {
                if ring.len() < 2 {
                    frame.fill(0.0);
                    self.primed = false;
                    continue 'frames;
                }
                self.prev = self.next;
                self.next = pop(ring);
                self.pos -= 1.0;
            }
            let t = self.pos as f32;
            let l = self.prev[0] + (self.next[0] - self.prev[0]) * t;
            let r = self.prev[1] + (self.next[1] - self.prev[1]) * t;
            if frame.len() == 1 {
                frame[0] = (l + r) * 0.5;
            } else {
                frame.fill(0.0);
                frame[0] = l;
                frame[1] = r;
            }
            self.pos += step;
        }
    }
}

/// 2nd-order biquad filter (Direct Form II Transposed) for lightweight
/// real-time living-room TV speaker acoustic shaping.
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn highpass(sample_rate: f64, cutoff_hz: f64) -> Self {
        let sr = sample_rate.max(8000.0);
        let w0 = 2.0 * std::f64::consts::PI * (cutoff_hz.clamp(20.0, sr * 0.45) / sr);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f64::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: (((1.0 + cos_w0) * 0.5) / a0) as f32,
            b1: (-(1.0 + cos_w0) / a0) as f32,
            b2: (((1.0 + cos_w0) * 0.5) / a0) as f32,
            a1: ((-2.0 * cos_w0) / a0) as f32,
            a2: ((1.0 - alpha) / a0) as f32,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(sample_rate: f64, cutoff_hz: f64) -> Self {
        let sr = sample_rate.max(8000.0);
        let w0 = 2.0 * std::f64::consts::PI * (cutoff_hz.clamp(200.0, sr * 0.45) / sr);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f64::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: (((1.0 - cos_w0) * 0.5) / a0) as f32,
            b1: ((1.0 - cos_w0) / a0) as f32,
            b2: (((1.0 - cos_w0) * 0.5) / a0) as f32,
            a1: ((-2.0 * cos_w0) / a0) as f32,
            a2: ((1.0 - alpha) / a0) as f32,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Shapes raw emulator PCM to sound like it is playing from the living-room
/// television speakers: 120 Hz high-pass, 9.5 kHz warm low-pass, subtle stereo
/// crossfeed (narrowing headphone panning to TV-width), and a light living-room
/// early reflection.
pub struct TvSpeakerDsp {
    hp_l: Biquad,
    hp_r: Biquad,
    lp_l: Biquad,
    lp_r: Biquad,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    pos_l: usize,
    pos_r: usize,
}

impl TvSpeakerDsp {
    pub fn new(sample_rate: f64) -> Self {
        let sr = sample_rate.max(8000.0);
        let tap_l = ((sr * 0.011) as usize).max(16);
        let tap_r = ((sr * 0.017) as usize).max(16);
        Self {
            hp_l: Biquad::highpass(sr, 120.0),
            hp_r: Biquad::highpass(sr, 120.0),
            lp_l: Biquad::lowpass(sr, 9500.0),
            lp_r: Biquad::lowpass(sr, 9500.0),
            delay_l: vec![0.0; tap_l],
            delay_r: vec![0.0; tap_r],
            pos_l: 0,
            pos_r: 0,
        }
    }

    pub fn process_buffer(&mut self, channels: usize, buf: &mut [f32]) {
        if channels == 0 {
            return;
        }
        for frame in buf.chunks_mut(channels) {
            let raw_l = frame[0];
            let raw_r = if channels > 1 { frame[1] } else { raw_l };

            // Band-limit to living-room TV speaker response
            let fl = self.lp_l.process(self.hp_l.process(raw_l));
            let fr = self.lp_r.process(self.hp_r.process(raw_r));

            // Subtle TV-width stereo crossfeed
            let xl = fl * 0.84 + fr * 0.16;
            let xr = fr * 0.84 + fl * 0.16;

            // Gentle living-room early reflection (-19 dB)
            let refl_l = self.delay_l[self.pos_l];
            let refl_r = self.delay_r[self.pos_r];
            self.delay_l[self.pos_l] = xl;
            self.delay_r[self.pos_r] = xr;
            self.pos_l = (self.pos_l + 1) % self.delay_l.len();
            self.pos_r = (self.pos_r + 1) % self.delay_r.len();

            let out_l = ((xl + refl_r * 0.11) * 0.90).clamp(-1.0, 1.0);
            let out_r = ((xr + refl_l * 0.11) * 0.90).clamp(-1.0, 1.0);
            if channels == 1 {
                frame[0] = (out_l + out_r) * 0.5;
            } else {
                frame[0] = out_l;
                frame[1] = out_r;
            }
        }
    }
}

/// Plays the shared ring until dropped.
pub struct Output {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Output {
    pub fn start(
        shared: Arc<vs5_retro::Shared>,
        tv_audio: Arc<AtomicBool>,
        log: impl Fn(String) + Send + 'static,
    ) -> Output {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("vibestation5-audio".into())
                .spawn(move || {
                    if let Err(e) = play(shared, tv_audio, &stop) {
                        log(format!("VIbeStation5: no sound ({e})"));
                    }
                })
                .ok()
        };
        Output { stop, thread }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(windows)]
fn play(shared: Arc<vs5_retro::Shared>, tv_audio: Arc<AtomicBool>, stop: &AtomicBool) -> Result<(), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::Mutex;
    let device = cpal::default_host().default_output_device().ok_or("no output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    let dst_rate = config.sample_rate.0 as f64;
    let resampler = Arc::new(Mutex::new(Resampler::default()));
    let tv_dsp = Arc::new(Mutex::new(TvSpeakerDsp::new(dst_rate)));
    let mut scratch: Vec<f32> = Vec::new();
    let fill = {
        let (shared, resampler, tv_dsp, tv_audio) = (shared.clone(), resampler.clone(), tv_dsp.clone(), tv_audio.clone());
        move |out: &mut [f32]| {
            let src_rate = *shared.sample_rate.lock().unwrap();
            let mut ring = shared.audio.lock().unwrap();
            resampler.lock().unwrap().fill(&mut ring, src_rate, dst_rate, channels, out);
            drop(ring);
            if tv_audio.load(Ordering::Relaxed) {
                tv_dsp.lock().unwrap().process_buffer(channels, out);
            }
        }
    };
    let err = |e: cpal::StreamError| eprintln!("VIbeStation5 audio: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => device.build_output_stream(&config, move |d: &mut [f32], _| fill(d), err, None),
        cpal::SampleFormat::I16 => device.build_output_stream(
            &config,
            move |d: &mut [i16], _| {
                scratch.resize(d.len(), 0.0);
                fill(&mut scratch);
                for (o, s) in d.iter_mut().zip(&scratch) {
                    *o = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                }
            },
            err,
            None,
        ),
        other => return Err(format!("sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(not(windows))]
fn play(_shared: Arc<vs5_retro::Shared>, _tv_audio: Arc<AtomicBool>, _stop: &AtomicBool) -> Result<(), String> {
    Err("sound is for Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_rate_passes_through_and_dry_is_silent() {
        let mut ring: VecDeque<i16> = [16384, -16384, 0, 0, 16384, 16384].into_iter().collect();
        let mut r = Resampler::default();
        let mut out = [9.0f32; 8];
        r.fill(&mut ring, 48000.0, 48000.0, 2, &mut out);
        // The last sample waits for the next one to arrive.
        assert_eq!(out, [0.5, -0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn half_rate_interpolates() {
        let mut ring: VecDeque<i16> = [0, 0, 16384, 16384, 0, 0].into_iter().collect();
        let mut r = Resampler::default();
        let mut out = [0.0f32; 4];
        r.fill(&mut ring, 24000.0, 48000.0, 1, &mut out);
        assert_eq!(out, [0.0, 0.25, 0.5, 0.25]);
    }
}
