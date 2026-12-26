//! Output bus effects: 6-band parametric EQ, brickwall limiter, and
//! synchronization delay line (e.g. to align speakers, TV or wireless headsets).
//!
//! Settings live in [`OutputFx`] (atomics, shared with the control thread);
//! [`OutputFxChain`] runs inside the output callback without allocating or
//! locking.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::fx::{Biquad, Compressor, Limiter};

/// Number of parametric EQ bands per output bus.
pub const EQ_BANDS: usize = 6;
/// Maximum synchronization delay per output bus, in milliseconds.
pub const MAX_DELAY_MS: f32 = 500.0;
/// Maximum value for the Voicemeeter-style one-knob output compressor.
pub const MAX_COMP_AMOUNT: f32 = 10.0;

/// Default center frequencies for the 6-band output EQ.
pub const DEFAULT_BAND_HZ: [f32; EQ_BANDS] = [80.0, 250.0, 800.0, 2_500.0, 6_000.0, 12_000.0];

/// One parametric EQ band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqBand {
    /// Center / corner frequency in Hz (20…20_000).
    pub freq_hz: f32,
    /// Gain in dB (-18…+18).
    pub gain_db: f32,
    /// Quality factor (0.2…10.0) for peaking bands.
    pub q: f32,
}

impl EqBand {
    pub const fn new(freq_hz: f32, gain_db: f32, q: f32) -> Self {
        Self {
            freq_hz,
            gain_db,
            q,
        }
    }

    pub fn sanitized(self, default_hz: f32) -> Self {
        let clamp = |v: f32, def: f32, lo: f32, hi: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        };
        Self {
            freq_hz: clamp(self.freq_hz, default_hz, 20.0, 20_000.0),
            gain_db: clamp(self.gain_db, 0.0, -18.0, 18.0),
            q: clamp(self.q, 1.0, 0.2, 10.0),
        }
    }
}

/// Output bus processing settings. The default is completely transparent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputFxSettings {
    /// Enables the 6-band parametric EQ.
    pub eq_enabled: bool,
    /// Band 0 is a low shelf, band 5 is a high shelf, bands 1–4 are peaking.
    pub eq: [EqBand; EQ_BANDS],
    /// Voicemeeter-style one-knob compressor (0 = off, 10 = maximum).
    /// Automatically lowers threshold, raises ratio, and adds makeup gain so
    /// quiet speech/dialog is boosted without clipping.
    pub comp_amount: f32,
    /// Enables the brickwall output limiter.
    pub limiter: bool,
    /// Limiter ceiling in dBFS (-12…0).
    pub limiter_ceiling_db: f32,
    /// Synchronization delay in ms (0…500).
    pub delay_ms: f32,
}

impl Default for OutputFxSettings {
    fn default() -> Self {
        Self {
            eq_enabled: false,
            eq: DEFAULT_BAND_HZ.map(|hz| EqBand::new(hz, 0.0, 1.0)),
            comp_amount: 0.0,
            limiter: false,
            limiter_ceiling_db: -0.5,
            delay_ms: 0.0,
        }
    }
}

impl OutputFxSettings {
    /// Clamps every parameter to a safe range; non-finite values reset to default.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let clamp = |v: f32, def: f32, lo: f32, hi: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        };
        let mut eq = self.eq;
        for (i, band) in eq.iter_mut().enumerate() {
            *band = band.sanitized(DEFAULT_BAND_HZ[i]);
        }
        Self {
            eq_enabled: self.eq_enabled,
            eq,
            comp_amount: clamp(self.comp_amount, d.comp_amount, 0.0, MAX_COMP_AMOUNT),
            limiter: self.limiter,
            limiter_ceiling_db: clamp(self.limiter_ceiling_db, d.limiter_ceiling_db, -12.0, 0.0),
            delay_ms: clamp(self.delay_ms, d.delay_ms, 0.0, MAX_DELAY_MS),
        }
    }
}

#[derive(Debug)]
struct AtomicEqBand {
    freq_hz: AtomicU32,
    gain_db: AtomicU32,
    q: AtomicU32,
}

impl AtomicEqBand {
    const fn zero() -> Self {
        Self {
            freq_hz: AtomicU32::new(0),
            gain_db: AtomicU32::new(0),
            q: AtomicU32::new(0),
        }
    }
}

/// Settings shared between the control thread and an output callback.
#[derive(Debug)]
pub struct OutputFx {
    eq_enabled: AtomicBool,
    eq: [AtomicEqBand; EQ_BANDS],
    comp_amount: AtomicU32,
    limiter: AtomicBool,
    limiter_ceiling_db: AtomicU32,
    delay_ms: AtomicU32,
    version: AtomicU32,
}

impl Default for OutputFx {
    fn default() -> Self {
        let fx = Self {
            eq_enabled: AtomicBool::new(false),
            eq: [
                AtomicEqBand::zero(),
                AtomicEqBand::zero(),
                AtomicEqBand::zero(),
                AtomicEqBand::zero(),
                AtomicEqBand::zero(),
                AtomicEqBand::zero(),
            ],
            comp_amount: AtomicU32::new(0),
            limiter: AtomicBool::new(false),
            limiter_ceiling_db: AtomicU32::new(0),
            delay_ms: AtomicU32::new(0),
            version: AtomicU32::new(0),
        };
        fx.set(OutputFxSettings::default());
        fx
    }
}

impl OutputFx {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, s: OutputFxSettings) {
        let s = s.sanitized();
        let r = Ordering::Relaxed;
        self.eq_enabled.store(s.eq_enabled, r);
        for (dst, src) in self.eq.iter().zip(s.eq.iter()) {
            dst.freq_hz.store(src.freq_hz.to_bits(), r);
            dst.gain_db.store(src.gain_db.to_bits(), r);
            dst.q.store(src.q.to_bits(), r);
        }
        self.comp_amount.store(s.comp_amount.to_bits(), r);
        self.limiter.store(s.limiter, r);
        self.limiter_ceiling_db
            .store(s.limiter_ceiling_db.to_bits(), r);
        self.delay_ms.store(s.delay_ms.to_bits(), r);
        self.version.fetch_add(1, Ordering::Release);
    }

    /// Returns true when all output bus effects are off/neutral (eligible for
    /// bit-perfect Direct passthrough).
    pub fn is_neutral(&self) -> bool {
        let s = self.get();
        let eq_flat = !s.eq_enabled || s.eq.iter().all(|b| b.gain_db.abs() < 1e-3);
        eq_flat && s.comp_amount <= 0.0 && !s.limiter && s.delay_ms <= 0.0
    }

    pub fn get(&self) -> OutputFxSettings {
        let r = Ordering::Relaxed;
        let f = |a: &AtomicU32| f32::from_bits(a.load(r));
        let eq = std::array::from_fn(|i| EqBand {
            freq_hz: f(&self.eq[i].freq_hz),
            gain_db: f(&self.eq[i].gain_db),
            q: f(&self.eq[i].q),
        });
        OutputFxSettings {
            eq_enabled: self.eq_enabled.load(r),
            eq,
            comp_amount: f(&self.comp_amount),
            limiter: self.limiter.load(r),
            limiter_ceiling_db: f(&self.limiter_ceiling_db),
            delay_ms: f(&self.delay_ms),
        }
    }

    fn version(&self) -> u32 {
        self.version.load(Ordering::Acquire)
    }
}

/// Pre-allocated stereo delay line for output synchronization.
struct SyncDelay {
    /// Interleaved stereo ring buffer, `capacity` frames.
    buf: Vec<f32>,
    capacity: usize,
    write: usize,
    delay_frames: usize,
    active: bool,
}

impl SyncDelay {
    fn new(rate: f32) -> Self {
        let capacity = (rate * MAX_DELAY_MS / 1000.0) as usize + 2;
        Self {
            buf: vec![0.0; capacity * 2],
            capacity,
            write: 0,
            delay_frames: 0,
            active: false,
        }
    }

    fn set_ms(&mut self, rate: f32, ms: f32) {
        self.delay_frames = ((rate * ms / 1000.0) as usize).min(self.capacity - 1);
    }

    fn run(&mut self, frames: &mut [f32]) {
        if self.delay_frames == 0 {
            self.active = false;
            return;
        }
        if !self.active {
            self.buf.fill(0.0);
            self.active = true;
        }
        for frame in frames.chunks_exact_mut(2) {
            let read = (self.write + self.capacity - self.delay_frames) % self.capacity;
            let dl = self.buf[read * 2];
            let dr = self.buf[read * 2 + 1];
            self.buf[self.write * 2] = frame[0];
            self.buf[self.write * 2 + 1] = frame[1];
            frame[0] = dl;
            frame[1] = dr;
            self.write += 1;
            if self.write >= self.capacity {
                self.write = 0;
            }
        }
    }
}

/// Real-time-safe output bus processor (6-band EQ, 1-knob compressor, limiter, sync delay).
pub struct OutputFxChain {
    rate: f32,
    seen: Option<u32>,
    settings: OutputFxSettings,
    bands: [Biquad; EQ_BANDS],
    comp: Compressor,
    limiter: Limiter,
    delay: Option<SyncDelay>,
}

impl OutputFxChain {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1) as f32;
        Self {
            rate,
            seen: None,
            settings: OutputFxSettings::default(),
            bands: [Biquad::IDENTITY; EQ_BANDS],
            comp: Compressor::new(rate),
            limiter: Limiter::new(rate),
            delay: None,
        }
    }

    fn reload(&mut self, s: OutputFxSettings) {
        let rate = self.rate;
        self.settings = s;
        for (i, band) in s.eq.iter().enumerate() {
            self.bands[i] = match i {
                0 => self.bands[i].shelf(rate, band.freq_hz, band.gain_db, false),
                last if last == EQ_BANDS - 1 => {
                    self.bands[i].shelf(rate, band.freq_hz, band.gain_db, true)
                }
                _ => self.bands[i].peak_q(rate, band.freq_hz, band.gain_db, band.q),
            };
        }
        // Voicemeeter-style one-knob curve tuned for dialogue / quiet speech boost.
        let amt = s.comp_amount.clamp(0.0, MAX_COMP_AMOUNT);
        let threshold_db = -3.6 * amt;
        let ratio = 1.0 + 0.5 * amt;
        let makeup_db = 1.4 * amt;
        self.comp
            .set(rate, threshold_db, ratio, 8.0, 160.0, makeup_db);
        self.limiter.set(s.limiter_ceiling_db);
        if s.delay_ms > 0.0 {
            self.delay
                .get_or_insert_with(|| SyncDelay::new(rate))
                .set_ms(rate, s.delay_ms);
        } else {
            self.delay = None;
        }
    }

    /// Processes interleaved stereo output bus frames in place.
    pub fn process(&mut self, fx: &OutputFx, frames: &mut [f32]) {
        let version = fx.version();
        if self.seen != Some(version) {
            self.seen = Some(version);
            self.reload(fx.get());
        }
        let s = self.settings;
        if s.eq_enabled {
            for (i, band) in s.eq.iter().enumerate() {
                if band.gain_db != 0.0 {
                    let filter = &mut self.bands[i];
                    for frame in frames.chunks_exact_mut(2) {
                        frame[0] = filter.run(0, frame[0]);
                        frame[1] = filter.run(1, frame[1]);
                    }
                }
            }
        }
        if s.comp_amount > 0.0 {
            self.comp.run(frames);
        } else {
            self.comp.reset();
        }
        if s.limiter {
            self.limiter.run(frames);
        } else {
            self.limiter.reset();
        }
        if let Some(delay) = self.delay.as_mut() {
            delay.run(frames);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const RATE: u32 = 48_000;

    fn sine(hz: f32, amp: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|n| {
                let v = amp * (2.0 * PI * hz * n as f32 / RATE as f32).sin();
                [v, v]
            })
            .collect()
    }

    fn peak(buf: &[f32]) -> f32 {
        buf[buf.len() / 2..].iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    fn default_is_transparent() {
        let fx = OutputFx::new();
        let mut chain = OutputFxChain::new(RATE);
        let input = sine(440.0, 0.5, 1000);
        let mut out = input.clone();
        chain.process(&fx, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn six_band_eq_boosts_and_cuts() {
        let mut s = OutputFxSettings {
            eq_enabled: true,
            ..Default::default()
        };
        s.eq[2] = EqBand::new(1000.0, 6.0, 1.4);
        let fx = OutputFx::new();
        fx.set(s);
        let mut chain = OutputFxChain::new(RATE);
        let mut out = sine(1000.0, 0.2, 9600);
        chain.process(&fx, &mut out);
        let gain = peak(&out) / 0.2;
        assert!((gain - 2.0).abs() < 0.12, "expected ~2.0, got {gain}");
    }

    #[test]
    fn sync_delay_shifts_audio_by_requested_ms() {
        let fx = OutputFx::new();
        fx.set(OutputFxSettings {
            delay_ms: 50.0,
            ..Default::default()
        });
        let mut chain = OutputFxChain::new(RATE);
        let delay_frames = 50 * 48; // 2400 frames
        let mut buf = vec![0.0f32; (delay_frames + 100) * 2];
        buf[0] = 0.75;
        buf[1] = -0.75;
        chain.process(&fx, &mut buf);
        assert_eq!(buf[0], 0.0);
        assert!((buf[delay_frames * 2] - 0.75).abs() < 1e-6);
        assert!((buf[delay_frames * 2 + 1] + 0.75).abs() < 1e-6);
    }

    #[test]
    fn sanitizes_out_of_range_values() {
        let s = OutputFxSettings {
            eq: [EqBand::new(5.0, 99.0, f32::NAN); EQ_BANDS],
            comp_amount: 42.0,
            limiter_ceiling_db: 10.0,
            delay_ms: 5000.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.eq[0].freq_hz, 20.0);
        assert_eq!(s.eq[0].gain_db, 18.0);
        assert_eq!(s.eq[0].q, 1.0);
        assert_eq!(s.comp_amount, MAX_COMP_AMOUNT);
        assert_eq!(s.limiter_ceiling_db, 0.0);
        assert_eq!(s.delay_ms, MAX_DELAY_MS);
    }

    #[test]
    fn one_knob_comp_boosts_quiet_speech_and_tames_peaks() {
        let fx = OutputFx::new();
        fx.set(OutputFxSettings {
            comp_amount: 6.0,
            limiter: true,
            limiter_ceiling_db: -0.5,
            ..Default::default()
        });
        let mut chain = OutputFxChain::new(RATE);
        let quiet = sine(1000.0, 0.05, 9600);
        let mut quiet_out = quiet;
        chain.process(&fx, &mut quiet_out);
        let quiet_peak = peak(&quiet_out);
        assert!(
            quiet_peak > 0.08,
            "expected quiet speech to be boosted above 0.05, got {quiet_peak}"
        );

        let loud = sine(1000.0, 0.9, 9600);
        let mut loud_out = loud;
        chain.process(&fx, &mut loud_out);
        let loud_peak = peak(&loud_out);
        assert!(
            loud_peak <= 0.96,
            "expected loud peaks to stay limited, got {loud_peak}"
        );
    }
}
