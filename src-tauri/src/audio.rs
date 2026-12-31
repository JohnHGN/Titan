use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Sample, SampleFormat, Stream, StreamConfig};
use serde::Serialize;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const TARGET_SAMPLE_RATE: u32 = tinyasr::SAMPLE_RATE; // 16_000 Hz
/// TinyASR operates in 40 ms frames (`640` samples at 16 kHz).
pub const CHUNK_SAMPLES: usize = 640;

#[inline]
pub fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct AudioLevel {
    pub rms: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

impl AudioLevel {
    pub const ZERO: Self = Self {
        rms: 0.0,
        low: 0.0,
        mid: 0.0,
        high: 0.0,
    };
}

pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for dev in devices {
        if let Ok(name) = dev.name() {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn find_input_device(preferred_name: Option<&str>) -> Result<Device, String> {
    let host = cpal::default_host();
    if let Some(target) = preferred_name.filter(|s| !s.trim().is_empty()) {
        if let Ok(devices) = host.input_devices() {
            for dev in devices {
                if let Ok(name) = dev.name() {
                    if name == target {
                        return Ok(dev);
                    }
                }
            }
        }
        crate::logger::log_warn(&format!(
            "Preferred microphone '{target}' not found; falling back to default device"
        ));
    }
    host.default_input_device()
        .ok_or_else(|| "No microphone input device detected".to_string())
}

/// 2nd-order Butterworth high-pass biquad filter (80 Hz @ 16 kHz).
struct HighPassBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl HighPassBiquad {
    fn new(cutoff_hz: f32, sample_rate: f32) -> Self {
        let w0 = TAU * cutoff_hz / sample_rate.max(1.0);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w0) * 0.5) / a0,
            b1: (-(1.0 + cos_w0)) / a0,
            b2: ((1.0 + cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process_sample(&mut self, x: f32) -> f32 {
        let x = sanitize_sample(x);
        let y = self.b0 * x + self.z1;
        let z1 = self.b1 * x - self.a1 * y + self.z2;
        let z2 = self.b2 * x - self.a2 * y;
        if y.is_finite() && z1.is_finite() && z2.is_finite() {
            self.z1 = z1;
            self.z2 = z2;
            y
        } else {
            self.z1 = 0.0;
            self.z2 = 0.0;
            0.0
        }
    }
}

/// Gentle RMS-tracking Auto-Gain Control (AGC) with noise gate and soft-clipping limiter.
struct GentleAgc {
    target_rms: f32,
    noise_floor: f32,
    max_gain: f32,
    min_gain: f32,
    gain: f32,
    env_sq: f32,
}

impl GentleAgc {
    fn new() -> Self {
        Self {
            target_rms: 0.125,
            noise_floor: 0.0045,
            max_gain: 4.5,
            min_gain: 0.55,
            gain: 1.0,
            env_sq: 0.0,
        }
    }

    fn process_inplace(&mut self, samples: &mut [f32]) {
        for s in samples.iter_mut() {
            let x = sanitize_sample(*s);
            let inst_sq = x * x;
            let env_k = if inst_sq > self.env_sq { 0.015 } else { 0.0005 };
            let next_env = self.env_sq + env_k * (inst_sq - self.env_sq);
            self.env_sq = if next_env.is_finite() { next_env.max(0.0) } else { 0.0 };
            let rms = self.env_sq.sqrt();

            let desired_gain = if rms > self.noise_floor {
                (self.target_rms / rms).clamp(self.min_gain, self.max_gain)
            } else {
                1.0
            };

            let gk = if desired_gain < self.gain { 0.008 } else { 0.0012 };
            let next_gain = self.gain + gk * (desired_gain - self.gain);
            self.gain = if next_gain.is_finite() {
                next_gain.clamp(self.min_gain, self.max_gain)
            } else {
                1.0
            };

            let boosted = x * self.gain;
            let limited = if boosted.abs() > 0.72 {
                (boosted * 0.95).tanh()
            } else {
                boosted
            };
            *s = sanitize_sample(limited);
        }
    }
}

/// Lightweight streaming resampler converting arbitrary `src_rate` mono f32 audio into 16 kHz.
struct StreamingResampler {
    step: f64,
    pos: f64,
    prev: f32,
    have_prev: bool,
    lp_alpha: f32,
    lp_state: f32,
    downsampling: bool,
}

impl StreamingResampler {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        let step = src_rate as f64 / dst_rate.max(1) as f64;
        let downsampling = src_rate > dst_rate;
        let cutoff = (dst_rate as f32) * 0.42;
        let rc = 1.0 / (TAU * cutoff.max(1.0));
        let dt = 1.0 / src_rate.max(1) as f32;
        let lp_alpha = (dt / (rc + dt)).clamp(0.05, 1.0);
        Self {
            step,
            pos: 0.0,
            prev: 0.0,
            have_prev: false,
            lp_alpha,
            lp_state: 0.0,
            downsampling,
        }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if (self.step - 1.0).abs() < 1e-6 {
            out.extend(input.iter().copied().map(sanitize_sample));
            return;
        }
        for &raw in input {
            let raw = sanitize_sample(raw);
            let s = if self.downsampling {
                let next = self.lp_state + self.lp_alpha * (raw - self.lp_state);
                self.lp_state = sanitize_sample(next);
                self.lp_state
            } else {
                raw
            };
            if !self.have_prev {
                self.prev = s;
                self.have_prev = true;
                continue;
            }
            while self.pos <= 1.0 {
                let interp = self.prev + (s - self.prev) * self.pos as f32;
                out.push(sanitize_sample(interp));
                self.pos += self.step;
            }
            self.pos -= 1.0;
            self.prev = s;
        }
    }
}

struct BandMeter {
    a_low: f32,
    a_high: f32,
    lp_low_1: f32,
    lp_low_2: f32,
    lp_high_1: f32,
    lp_high_2: f32,
    smooth_rms: f32,
    smooth_low: f32,
    smooth_mid: f32,
    smooth_high: f32,
    sum_sq: f32,
    low_sq: f32,
    mid_sq: f32,
    high_sq: f32,
    count: usize,
}

impl BandMeter {
    fn new(sr: f32) -> Self {
        let coeff = |fc: f32| (1.0 - (-TAU * fc / sr.max(1.0)).exp()).clamp(0.001, 0.999);
        Self {
            a_low: coeff(300.0),
            a_high: coeff(3000.0),
            lp_low_1: 0.0,
            lp_low_2: 0.0,
            lp_high_1: 0.0,
            lp_high_2: 0.0,
            smooth_rms: 0.0,
            smooth_low: 0.0,
            smooth_mid: 0.0,
            smooth_high: 0.0,
            sum_sq: 0.0,
            low_sq: 0.0,
            mid_sq: 0.0,
            high_sq: 0.0,
            count: 0,
        }
    }

    fn feed(&mut self, samples: &[f32]) {
        for &raw in samples {
            let x = sanitize_sample(raw);
            self.lp_low_1 += self.a_low * (x - self.lp_low_1);
            self.lp_low_2 += self.a_low * (self.lp_low_1 - self.lp_low_2);
            self.lp_high_1 += self.a_high * (x - self.lp_high_1);
            self.lp_high_2 += self.a_high * (self.lp_high_1 - self.lp_high_2);

            let low = self.lp_low_2;
            let mid = self.lp_high_2 - self.lp_low_2;
            let high = x - self.lp_high_2;

            self.sum_sq += x * x;
            self.low_sq += low * low;
            self.mid_sq += mid * mid;
            self.high_sq += high * high;
            self.count += 1;
        }
    }

    fn snapshot(&mut self) -> AudioLevel {
        if self.count == 0 {
            self.smooth_rms *= 0.94;
            self.smooth_low *= 0.94;
            self.smooth_mid *= 0.94;
            self.smooth_high *= 0.94;
            return AudioLevel {
                rms: sanitize_sample(self.smooth_rms).max(0.0),
                low: sanitize_sample(self.smooth_low).max(0.0),
                mid: sanitize_sample(self.smooth_mid).max(0.0),
                high: sanitize_sample(self.smooth_high).max(0.0),
            };
        }
        let inv = 1.0 / self.count as f32;
        let norm = |sq: f32, gain: f32| {
            let v = (sq * inv).max(0.0).sqrt() * gain;
            if v.is_finite() {
                v.clamp(0.0, 1.0).powf(0.72)
            } else {
                0.0
            }
        };
        let raw_rms = norm(self.sum_sq, 5.6);
        let raw_low = norm(self.low_sq, 6.0);
        let raw_mid = norm(self.mid_sq, 7.0);
        let raw_high = norm(self.high_sq, 11.2);

        self.sum_sq = 0.0;
        self.low_sq = 0.0;
        self.mid_sq = 0.0;
        self.high_sq = 0.0;
        self.count = 0;

        let blend = |cur: f32, next: f32| {
            let k = if next > cur { 0.22 } else { 0.075 };
            cur + (next - cur) * k
        };
        self.smooth_rms = blend(self.smooth_rms, raw_rms);
        self.smooth_low = blend(self.smooth_low, raw_low);
        self.smooth_mid = blend(self.smooth_mid, raw_mid);
        self.smooth_high = blend(self.smooth_high, raw_high);

        AudioLevel {
            rms: self.smooth_rms,
            low: self.smooth_low,
            mid: self.smooth_mid,
            high: self.smooth_high,
        }
    }
}

pub struct CaptureHandle {
    running: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn open_input_stream(
    preferred_mic: Option<&str>,
    raw_tx: SyncSender<Vec<f32>>,
    device_lost: Arc<AtomicBool>,
) -> Result<(Stream, u32, usize), String> {
    let device = find_input_device(preferred_mic)?;
    let default_cfg = device
        .default_input_config()
        .map_err(|e| format!("Failed to read mic config: {e}"))?;
    let sample_format = default_cfg.sample_format();
    let stream_cfg: StreamConfig = default_cfg.into();
    let channels = stream_cfg.channels as usize;
    let src_rate = stream_cfg.sample_rate.0;

    let err_flag = device_lost;
    let err_cb = move |err: cpal::StreamError| {
        crate::logger::log_warn(&format!(
            "Audio capture stream error (scheduling auto-reconnect): {err}"
        ));
        err_flag.store(true, Ordering::SeqCst);
    };

    let stream: Stream = match sample_format {
        SampleFormat::F32 => {
            let tx = raw_tx;
            device
                .build_input_stream(
                    &stream_cfg,
                    move |data: &[f32], _| push_interleaved(data, channels, &tx),
                    err_cb,
                    None,
                )
                .map_err(|e| format!("Failed to build f32 input stream: {e}"))?
        }
        SampleFormat::I16 => {
            let tx = raw_tx;
            device
                .build_input_stream(
                    &stream_cfg,
                    move |data: &[i16], _| push_interleaved(data, channels, &tx),
                    err_cb,
                    None,
                )
                .map_err(|e| format!("Failed to build i16 input stream: {e}"))?
        }
        SampleFormat::U16 => {
            let tx = raw_tx;
            device
                .build_input_stream(
                    &stream_cfg,
                    move |data: &[u16], _| push_interleaved(data, channels, &tx),
                    err_cb,
                    None,
                )
                .map_err(|e| format!("Failed to build u16 input stream: {e}"))?
        }
        SampleFormat::I32 => {
            let tx = raw_tx;
            device
                .build_input_stream(
                    &stream_cfg,
                    move |data: &[i32], _| push_interleaved(data, channels, &tx),
                    err_cb,
                    None,
                )
                .map_err(|e| format!("Failed to build i32 input stream: {e}"))?
        }
        other => {
            return Err(format!("Unsupported mic sample format: {other:?}"));
        }
    };

    stream
        .play()
        .map_err(|e| format!("Failed to start mic stream: {e}"))?;

    crate::logger::log_info(&format!(
        "Mic stream opened ({channels} ch, {src_rate} Hz, {sample_format:?}) -> {TARGET_SAMPLE_RATE} Hz mono f32"
    ));
    Ok((stream, src_rate, channels))
}

impl CaptureHandle {
    /// Starts supervised microphone capture with:
    /// - Automatic reconnection on disconnect/sleep (`500ms -> 1s -> 2s -> 5s max`)
    /// - `NaN`/`Inf` PCM sanitization + `[-1.0, 1.0]` clamping
    /// - `std::panic::catch_unwind` worker supervision
    /// - Zero 60 Hz `on_level` emission when `emit_levels == false` (idle standby)
    pub fn start(
        preferred_mic: Option<String>,
        audio_tx: SyncSender<Vec<f32>>,
        emit_levels: bool,
        mut on_level: impl FnMut(AudioLevel) + Send + 'static,
        mut on_error: impl FnMut(String) + Send + 'static,
    ) -> Result<Self, String> {
        let running = Arc::new(AtomicBool::new(true));
        let running_clone = running.clone();
        let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let handle = std::thread::Builder::new()
            .name("titan-audio-capture".to_string())
            .spawn(move || {
                let mut first_init_sent = false;
                let mut backoff_ms: u64 = 500;

                // Supervisor loop keeps audio alive across unexpected panics & device disconnects.
                while running_clone.load(Ordering::Relaxed) {
                    let pref = preferred_mic.clone();
                    let tx_out = audio_tx.clone();
                    let run_ref = running_clone.clone();
                    let device_lost = Arc::new(AtomicBool::new(false));
                    let (raw_tx, raw_rx) = std::sync::mpsc::sync_channel::<Vec<f32>>(128);

                    let opened = open_input_stream(pref.as_deref(), raw_tx, device_lost.clone());
                    let (stream, src_rate, _ch) = match opened {
                        Ok(t) => {
                            backoff_ms = 500;
                            if !first_init_sent {
                                first_init_sent = true;
                                let _ = init_tx.send(Ok(()));
                            }
                            t
                        }
                        Err(e) => {
                            if !first_init_sent {
                                let _ = init_tx.send(Err(e.clone()));
                                return;
                            }
                            crate::logger::log_warn(&format!(
                                "Mic reconnect failed ({e}); retrying in {backoff_ms}ms"
                            ));
                            on_error(e);
                            let steps = (backoff_ms / 50).max(1);
                            for _ in 0..steps {
                                if !run_ref.load(Ordering::Relaxed) {
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            backoff_ms = (backoff_ms * 2).min(5000);
                            continue;
                        }
                    };

                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut resampler = StreamingResampler::new(src_rate, TARGET_SAMPLE_RATE);
                        let mut hpf = HighPassBiquad::new(80.0, TARGET_SAMPLE_RATE as f32);
                        let mut agc = GentleAgc::new();
                        let mut meter = BandMeter::new(TARGET_SAMPLE_RATE as f32);
                        let mut resampled = Vec::with_capacity(CHUNK_SAMPLES * 2);
                        let mut pending = Vec::with_capacity(CHUNK_SAMPLES * 2);
                        let mut last_level_emit = Instant::now();
                        let level_interval = Duration::from_millis(16);

                        while run_ref.load(Ordering::Relaxed)
                            && !device_lost.load(Ordering::Relaxed)
                        {
                            match raw_rx.recv_timeout(Duration::from_millis(20)) {
                                Ok(mono) => {
                                    resampled.clear();
                                    resampler.process(&mono, &mut resampled);
                                    if !resampled.is_empty() {
                                        for s in resampled.iter_mut() {
                                            *s = hpf.process_sample(*s);
                                        }
                                        agc.process_inplace(&mut resampled);
                                        if emit_levels {
                                            meter.feed(&resampled);
                                        }
                                        pending.extend_from_slice(&resampled);
                                        while pending.len() >= CHUNK_SAMPLES {
                                            let chunk: Vec<f32> =
                                                pending.drain(..CHUNK_SAMPLES).collect();
                                            let _ = tx_out.try_send(chunk);
                                        }
                                    }
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    crate::logger::log_warn("Audio channel disconnected; reconnecting");
                                    device_lost.store(true, Ordering::SeqCst);
                                    break;
                                }
                            }

                            if emit_levels && last_level_emit.elapsed() >= level_interval {
                                last_level_emit = Instant::now();
                                on_level(meter.snapshot());
                            }
                        }

                        if !pending.is_empty() && !device_lost.load(Ordering::Relaxed) {
                            let _ = tx_out.try_send(pending);
                        }
                        if emit_levels {
                            on_level(AudioLevel::ZERO);
                        }
                    }));

                    drop(stream);

                    if res.is_err() {
                        crate::logger::log_error(
                            "Audio capture loop panicked; restarting after 1s",
                        );
                        std::thread::sleep(Duration::from_secs(1));
                    } else if device_lost.load(Ordering::Relaxed)
                        && running_clone.load(Ordering::Relaxed)
                    {
                        crate::logger::log_warn(&format!(
                            "Microphone lost/slept; attempting auto-reconnect in {backoff_ms}ms"
                        ));
                        let steps = (backoff_ms / 50).max(1);
                        for _ in 0..steps {
                            if !running_clone.load(Ordering::Relaxed) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        backoff_ms = (backoff_ms * 2).min(5000);
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn audio thread: {e}"))?;

        match init_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                running,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                running.store(false, Ordering::Relaxed);
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                running.store(false, Ordering::Relaxed);
                Err("Timed out opening microphone device".to_string())
            }
        }
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn push_interleaved<T: Sample>(data: &[T], channels: usize, tx: &SyncSender<Vec<f32>>)
where
    f32: cpal::FromSample<T>,
{
    if channels == 0 || data.is_empty() {
        return;
    }
    let frames = data.len() / channels;
    let mut mono = Vec::with_capacity(frames);
    let inv = 1.0 / channels as f32;
    for chunk in data.chunks_exact(channels) {
        let mut sum = 0.0f32;
        for &s in chunk {
            sum += sanitize_sample(s.to_sample::<f32>());
        }
        mono.push(sanitize_sample(sum * inv));
    }
    let _ = tx.try_send(mono);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_replaces_nan_and_inf_and_clamps() {
        assert_eq!(sanitize_sample(f32::NAN), 0.0);
        assert_eq!(sanitize_sample(f32::INFINITY), 0.0);
        assert_eq!(sanitize_sample(f32::NEG_INFINITY), 0.0);
        assert_eq!(sanitize_sample(2.5), 1.0);
        assert_eq!(sanitize_sample(-3.0), -1.0);
        assert_eq!(sanitize_sample(0.42), 0.42);
    }

    #[test]
    fn resampler_48k_to_16k_length() {
        let mut r = StreamingResampler::new(48_000, 16_000);
        let input: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert!((out.len() as i32 - 1600).abs() <= 4, "got {}", out.len());
    }

    #[test]
    fn highpass_attenuates_dc_and_low_hum() {
        let mut hpf = HighPassBiquad::new(80.0, 16_000.0);
        let mut last = 0.0f32;
        for _ in 0..8000 {
            last = hpf.process_sample(0.5);
        }
        assert!(last.abs() < 0.01, "expected DC rejected, got {last}");
    }

    #[test]
    fn agc_boosts_soft_voice_and_limits_peaks() {
        let mut agc = GentleAgc::new();
        let mut soft: Vec<f32> = (0..16000)
            .map(|i| (i as f32 * 0.2).sin() * 0.03)
            .collect();
        let rms_before = (soft.iter().map(|s| s * s).sum::<f32>() / soft.len() as f32).sqrt();
        agc.process_inplace(&mut soft);
        let tail = &soft[8000..];
        let rms_after = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
        assert!(rms_after > rms_before * 2.0, "before={rms_before} after={rms_after}");

        let mut loud = vec![2.5f32, f32::NAN, f32::INFINITY, -4.0];
        agc.process_inplace(&mut loud);
        assert!(loud.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }
}
