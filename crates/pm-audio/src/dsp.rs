//! Real-time audio DSP pipeline: 10-band peaking EQ, soft compressor, silence skip, and spectrum analyzer.

use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use pm_core::AudioConfig;
use pm_core::config::EQ_BAND_FREQUENCIES_HZ;
use rodio::source::{SeekError, Source};
use rodio::{ChannelCount, Sample, SampleRate};

/// Center frequencies (Hz) for the 16-band real-time visualizer spectrum.
const SPECTRUM_BANDS_HZ: [f32; 16] = [
    40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0, 1000.0, 1600.0, 2500.0, 4000.0, 6300.0,
    8000.0, 10000.0, 12500.0, 16000.0,
];

/// Lock-free shared DSP controls and live spectrum output updated across threads.
#[derive(Debug)]
pub struct SharedDspParams {
    eq_enabled: AtomicBool,
    eq_gains_bits: [AtomicU32; 10],
    compressor_enabled: AtomicBool,
    skip_silences: AtomicBool,
    crossfade_ms: AtomicU32,
    spectrum_bits: [AtomicU32; 16],
}

impl Default for SharedDspParams {
    fn default() -> Self {
        Self::new(&AudioConfig::default())
    }
}

impl SharedDspParams {
    pub fn new(config: &AudioConfig) -> Self {
        Self {
            eq_enabled: AtomicBool::new(config.eq_enabled),
            eq_gains_bits: std::array::from_fn(|i| AtomicU32::new(config.eq_gains_db[i].to_bits())),
            compressor_enabled: AtomicBool::new(config.compressor_enabled),
            skip_silences: AtomicBool::new(config.skip_silences),
            crossfade_ms: AtomicU32::new(config.crossfade_ms),
            spectrum_bits: std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits())),
        }
    }

    /// Applies updated audio DSP configuration atomically without interrupting playback.
    pub fn update_from_config(&self, config: &AudioConfig) {
        self.eq_enabled.store(config.eq_enabled, Ordering::Relaxed);
        for (i, gain) in config.eq_gains_db.iter().enumerate() {
            let clamped = gain.clamp(-12.0, 12.0);
            self.eq_gains_bits[i].store(clamped.to_bits(), Ordering::Relaxed);
        }
        self.compressor_enabled
            .store(config.compressor_enabled, Ordering::Relaxed);
        self.skip_silences
            .store(config.skip_silences, Ordering::Relaxed);
        self.crossfade_ms
            .store(config.crossfade_ms, Ordering::Relaxed);
    }

    pub fn eq_enabled(&self) -> bool {
        self.eq_enabled.load(Ordering::Relaxed)
    }

    pub fn eq_gains_db(&self) -> [f32; 10] {
        std::array::from_fn(|i| f32::from_bits(self.eq_gains_bits[i].load(Ordering::Relaxed)))
    }

    pub fn compressor_enabled(&self) -> bool {
        self.compressor_enabled.load(Ordering::Relaxed)
    }

    pub fn skip_silences(&self) -> bool {
        self.skip_silences.load(Ordering::Relaxed)
    }

    pub fn crossfade_ms(&self) -> u32 {
        self.crossfade_ms.load(Ordering::Relaxed)
    }

    pub fn spectrum(&self) -> [f32; 16] {
        std::array::from_fn(|i| f32::from_bits(self.spectrum_bits[i].load(Ordering::Relaxed)))
    }

    fn store_spectrum(&self, levels: &[f32; 16]) {
        for (i, level) in levels.iter().enumerate() {
            self.spectrum_bits[i].store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn clear_spectrum(&self) {
        self.store_spectrum(&[0.0; 16]);
    }
}

/// Peaking EQ biquad filter coefficients (Direct Form II Transposed).
#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn unity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// Computes Robert Bristow-Johnson peaking EQ coefficients for `center_hz` and `gain_db`.
    fn peaking(sample_rate: f32, center_hz: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 || center_hz >= sample_rate * 0.48 {
            return Self::unity();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let omega = 2.0 * PI * center_hz / sample_rate;
        let sin_w = omega.sin();
        let cos_w = omega.cos();
        let alpha = sin_w / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, input: f32, c: &BiquadCoeffs) -> f32 {
        let out = c.b0 * input + self.z1;
        self.z1 = c.b1 * input - c.a1 * out + self.z2;
        self.z2 = c.b2 * input - c.a2 * out;
        out
    }
}

/// Lightweight Goertzel resonator bank computing 16 spectrum magnitudes per 512-sample window.
struct SpectrumAnalyzer {
    coeffs: [f32; 16],
    s1: [f32; 16],
    s2: [f32; 16],
    smoothed: [f32; 16],
    window_samples: usize,
    window_size: usize,
    sample_rate: u32,
}

impl SpectrumAnalyzer {
    fn new(sample_rate: u32) -> Self {
        let mut analyzer = Self {
            coeffs: [0.0; 16],
            s1: [0.0; 16],
            s2: [0.0; 16],
            smoothed: [0.0; 16],
            window_samples: 0,
            window_size: 512,
            sample_rate: 0,
        };
        analyzer.reconfigure(sample_rate);
        analyzer
    }

    fn reconfigure(&mut self, sample_rate: u32) {
        if self.sample_rate == sample_rate {
            return;
        }
        self.sample_rate = sample_rate;
        let sr = sample_rate.max(8000) as f32;
        for (i, &freq) in SPECTRUM_BANDS_HZ.iter().enumerate() {
            let clamped_freq = freq.min(sr * 0.45);
            let omega = 2.0 * PI * clamped_freq / sr;
            self.coeffs[i] = 2.0 * omega.cos();
        }
    }

    fn push_mono(&mut self, sample: f32, params: &SharedDspParams) {
        for i in 0..16 {
            let s0 = sample + self.coeffs[i] * self.s1[i] - self.s2[i];
            self.s2[i] = self.s1[i];
            self.s1[i] = s0;
        }
        self.window_samples += 1;
        if self.window_samples >= self.window_size {
            let scale = 2.0 / self.window_size as f32;
            for i in 0..16 {
                let power = (self.s1[i] * self.s1[i]
                    + self.s2[i] * self.s2[i]
                    - self.coeffs[i] * self.s1[i] * self.s2[i])
                    .max(0.0);
                let mag = (power.sqrt() * scale * 2.5).min(1.0);
                // Fast attack, smooth visual decay.
                self.smoothed[i] = if mag > self.smoothed[i] {
                    self.smoothed[i] * 0.35 + mag * 0.65
                } else {
                    self.smoothed[i] * 0.80 + mag * 0.20
                };
                self.s1[i] = 0.0;
                self.s2[i] = 0.0;
            }
            self.window_samples = 0;
            params.store_spectrum(&self.smoothed);
        }
    }
}

/// Real-time `rodio::Source` adapter applying 10-band EQ, soft compressor, silence skip, and spectrum taps.
pub struct PearDspSource<S> {
    inner: S,
    params: Arc<SharedDspParams>,
    last_sample_rate: u32,
    last_eq_gains: [f32; 10],
    eq_coeffs: [BiquadCoeffs; 10],
    eq_states: Vec<[BiquadState; 10]>,
    comp_envelope: f32,
    silent_frames: usize,
    channel_cursor: usize,
    frame_peak: f32,
    frame_sum: f32,
    analyzer: SpectrumAnalyzer,
}

impl<S: Source> PearDspSource<S> {
    pub fn new(inner: S, params: Arc<SharedDspParams>) -> Self {
        let sample_rate = inner.sample_rate().get();
        let channels = inner.channels().get() as usize;
        let gains = params.eq_gains_db();
        let eq_coeffs = Self::compute_coeffs(sample_rate, &gains);

        Self {
            inner,
            params,
            last_sample_rate: sample_rate,
            last_eq_gains: gains,
            eq_coeffs,
            eq_states: vec![[BiquadState::default(); 10]; channels.max(1)],
            comp_envelope: 0.0,
            silent_frames: 0,
            channel_cursor: 0,
            frame_peak: 0.0,
            frame_sum: 0.0,
            analyzer: SpectrumAnalyzer::new(sample_rate),
        }
    }

    fn compute_coeffs(sample_rate: u32, gains_db: &[f32; 10]) -> [BiquadCoeffs; 10] {
        let sr = sample_rate.max(8000) as f32;
        std::array::from_fn(|i| {
            BiquadCoeffs::peaking(sr, EQ_BAND_FREQUENCIES_HZ[i], 1.414, gains_db[i])
        })
    }

    fn sync_filter_state(&mut self) {
        let sr = self.inner.sample_rate().get();
        let ch = self.inner.channels().get() as usize;
        if self.eq_states.len() != ch.max(1) {
            self.eq_states = vec![[BiquadState::default(); 10]; ch.max(1)];
            self.channel_cursor = 0;
        }
        let current_gains = self.params.eq_gains_db();
        if sr != self.last_sample_rate || current_gains != self.last_eq_gains {
            self.last_sample_rate = sr;
            self.last_eq_gains = current_gains;
            self.eq_coeffs = Self::compute_coeffs(sr, &current_gains);
            self.analyzer.reconfigure(sr);
        }
    }

    fn process_sample(&mut self, mut sample: Sample, channel: usize) -> Sample {
        if self.params.eq_enabled() {
            if let Some(states) = self.eq_states.get_mut(channel) {
                for band in 0..10 {
                    sample = states[band].process(sample, &self.eq_coeffs[band]);
                }
            }
        }

        if self.params.compressor_enabled() {
            let level = sample.abs();
            let coeff = if level > self.comp_envelope {
                0.015 // fast attack
            } else {
                0.0008 // smooth release
            };
            self.comp_envelope += coeff * (level - self.comp_envelope);

            // Soft 3:1 compression above -14 dB (~0.20 amplitude) with mild makeup gain.
            let threshold = 0.20_f32;
            let gain = if self.comp_envelope > threshold {
                let over = self.comp_envelope / threshold;
                let compressed = over.powf(1.0 / 3.0);
                (threshold * compressed) / self.comp_envelope
            } else {
                1.0
            };
            sample = (sample * gain * 1.15).clamp(-0.98, 0.98);
        } else {
            sample = sample.clamp(-1.0, 1.0);
        }

        sample
    }

    /// Skips sustained silent passages when Skip Silences is enabled.
    fn skip_silence_if_needed(&mut self, channels: usize, sample_rate: u32) {
        if !self.params.skip_silences() {
            self.silent_frames = 0;
            return;
        }
        let silence_threshold = 0.004_f32; // roughly -48 dBFS
        if self.frame_peak < silence_threshold {
            self.silent_frames += 1;
            let trigger_frames = (sample_rate as usize / 3).max(1); // ~333 ms
            if self.silent_frames >= trigger_frames {
                // Skip up to 100 ms per trigger without consuming the entire remaining stream blindly.
                let skip_frames = (sample_rate as usize / 10).max(1);
                for _ in 0..skip_frames {
                    let mut peak = 0.0_f32;
                    for _ in 0..channels {
                        match self.inner.next() {
                            Some(s) => peak = peak.max(s.abs()),
                            None => return,
                        }
                    }
                    if peak >= silence_threshold {
                        self.silent_frames = 0;
                        return;
                    }
                }
            }
        } else {
            self.silent_frames = 0;
        }
    }
}

impl<S: Source> Iterator for PearDspSource<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        self.sync_filter_state();
        let channels = self.inner.channels().get() as usize;
        let sample_rate = self.inner.sample_rate().get();

        let raw = self.inner.next()?;
        let ch = self.channel_cursor % channels.max(1);
        let processed = self.process_sample(raw, ch);

        self.frame_peak = self.frame_peak.max(processed.abs());
        self.frame_sum += processed;
        self.channel_cursor += 1;

        if self.channel_cursor >= channels.max(1) {
            let mono = self.frame_sum / channels.max(1) as f32;
            self.analyzer.push_mono(mono, &self.params);
            self.skip_silence_if_needed(channels, sample_rate);
            self.channel_cursor = 0;
            self.frame_peak = 0.0;
            self.frame_sum = 0.0;
        }

        Some(processed)
    }
}

impl<S: Source> Source for PearDspSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let res = self.inner.try_seek(pos);
        if res.is_ok() {
            for ch_states in &mut self.eq_states {
                *ch_states = [BiquadState::default(); 10];
            }
            self.silent_frames = 0;
            self.channel_cursor = 0;
            self.frame_peak = 0.0;
            self.frame_sum = 0.0;
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZero;

    use super::*;

    struct VecSource {
        samples: Vec<f32>,
        idx: usize,
        channels: ChannelCount,
        sample_rate: SampleRate,
    }

    impl VecSource {
        fn sine(freq_hz: f32, amp: f32, sample_rate: u32, frames: usize) -> Self {
            let samples = (0..frames)
                .map(|n| amp * (2.0 * PI * freq_hz * n as f32 / sample_rate as f32).sin())
                .collect();
            Self {
                samples,
                idx: 0,
                channels: NonZero::new(1).unwrap(),
                sample_rate: NonZero::new(sample_rate).unwrap(),
            }
        }
    }

    impl Iterator for VecSource {
        type Item = f32;
        fn next(&mut self) -> Option<Self::Item> {
            let v = *self.samples.get(self.idx)?;
            self.idx += 1;
            Some(v)
        }
    }

    impl Source for VecSource {
        fn current_span_len(&self) -> Option<usize> {
            Some(self.samples.len().saturating_sub(self.idx))
        }
        fn channels(&self) -> ChannelCount {
            self.channels
        }
        fn sample_rate(&self) -> SampleRate {
            self.sample_rate
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len().max(1) as f32).sqrt()
    }

    #[test]
    fn flat_eq_preserves_signal_transparently() {
        let cfg = AudioConfig::default();
        let params = Arc::new(SharedDspParams::new(&cfg));
        let src = VecSource::sine(1000.0, 0.5, 44_100, 2048);
        let original = src.samples.clone();
        let out: Vec<f32> = PearDspSource::new(src, params).collect();
        for (a, b) in original.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn eq_boost_at_1khz_amplifies_1khz_more_than_60hz() {
        let mut cfg = AudioConfig::default();
        cfg.eq_enabled = true;
        cfg.eq_gains_db[5] = 9.0; // 1000 Hz band
        let params = Arc::new(SharedDspParams::new(&cfg));

        let out_1k: Vec<f32> =
            PearDspSource::new(VecSource::sine(1000.0, 0.25, 44_100, 4096), params.clone())
                .collect();
        let out_60: Vec<f32> =
            PearDspSource::new(VecSource::sine(60.0, 0.25, 44_100, 4096), params).collect();

        assert!(rms(&out_1k[1024..]) > rms(&out_60[1024..]) * 1.8);
    }

    #[test]
    fn compressor_keeps_hot_signal_below_clipping() {
        let mut cfg = AudioConfig::default();
        cfg.compressor_enabled = true;
        let params = Arc::new(SharedDspParams::new(&cfg));

        let hot = VecSource::sine(440.0, 1.5, 44_100, 4096);
        let out: Vec<f32> = PearDspSource::new(hot, params).collect();
        let peak = out[1024..].iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak <= 0.98);
    }

    #[test]
    fn silence_skipper_shortens_long_quiet_runs() {
        let mut cfg = AudioConfig::default();
        cfg.skip_silences = true;
        let params = Arc::new(SharedDspParams::new(&cfg));

        let src = VecSource {
            samples: vec![0.0; 44_100 * 2], // 2 seconds of silence
            idx: 0,
            channels: NonZero::new(1).unwrap(),
            sample_rate: NonZero::new(44_100).unwrap(),
        };
        let out: Vec<f32> = PearDspSource::new(src, params).collect();
        assert!(out.len() < 44_100);
    }
}
