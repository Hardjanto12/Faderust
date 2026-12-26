//! Input effects: noise suppression, low cut, three-band EQ and noise gate,
//! mainly for the microphone.
//!
//! Settings live in [`InputFx`] (atomics, shared with the control thread);
//! [`FxChain`] runs inside the input callback and picks up changes without
//! allocating or locking.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use nnnoiseless::DenoiseState;

/// Effect settings of one input. The default does nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxSettings {
    /// RNNoise noise suppression (keyboard, fans). Only at 48 kHz.
    pub denoise: bool,
    /// How much of the noise suppression is applied, 0…1 (1 = fully).
    pub denoise_amount: f32,
    /// High-pass corner in Hz, 0 = off.
    pub low_cut_hz: f32,
    /// Shelf at 120 Hz, dB.
    pub low_db: f32,
    /// Bell at 2.5 kHz (speech presence), dB.
    pub mid_db: f32,
    /// Shelf at 8 kHz, dB.
    pub high_db: f32,
    pub gate: bool,
    /// Level below which the gate closes, dBFS.
    pub gate_db: f32,
    /// Echo effect (delay with repeats).
    pub echo: bool,
    /// Delay between the repeats, ms.
    pub echo_ms: f32,
    /// Share of each repeat that is fed back, 0…0.8.
    pub echo_feedback: f32,
    /// Loudness of the echo against the dry voice, 0…1.
    pub echo_mix: f32,
    /// Compressor enabled.
    pub comp: bool,
    /// Threshold above which compression starts, dBFS (-60…0).
    pub comp_threshold_db: f32,
    /// Compression ratio (1…20).
    pub comp_ratio: f32,
    /// Compressor attack time, ms (0.5…100).
    pub comp_attack_ms: f32,
    /// Compressor release time, ms (10…1000).
    pub comp_release_ms: f32,
    /// Post-compression makeup gain, dB (0…24).
    pub comp_makeup_db: f32,
    /// Brickwall peak limiter enabled.
    pub limiter: bool,
    /// Maximum peak level allowed by the limiter, dBFS (-12…0).
    pub limiter_ceiling_db: f32,
    /// Algorithmic stereo reverb enabled.
    pub reverb: bool,
    /// Reverb room size (0…1).
    pub reverb_room: f32,
    /// High-frequency damping of the reverb tail (0…1).
    pub reverb_damp: f32,
    /// Wet mix of the reverb against the dry signal (0…1).
    pub reverb_mix: f32,
    /// Stereo pan position (-1 = hard left, 0 = center, 1 = hard right).
    pub pan: f32,
}

impl Default for FxSettings {
    fn default() -> Self {
        Self {
            denoise: false,
            denoise_amount: 1.0,
            low_cut_hz: 0.0,
            low_db: 0.0,
            mid_db: 0.0,
            high_db: 0.0,
            gate: false,
            gate_db: -45.0,
            echo: false,
            echo_ms: 300.0,
            echo_feedback: 0.35,
            echo_mix: 0.3,
            comp: false,
            comp_threshold_db: -20.0,
            comp_ratio: 4.0,
            comp_attack_ms: 10.0,
            comp_release_ms: 120.0,
            comp_makeup_db: 0.0,
            limiter: false,
            limiter_ceiling_db: -1.0,
            reverb: false,
            reverb_room: 0.5,
            reverb_damp: 0.5,
            reverb_mix: 0.25,
            pan: 0.0,
        }
    }
}

impl FxSettings {
    /// Clamps to sane ranges; non-finite values fall back to the default.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let clamp = |v: f32, def: f32, lo: f32, hi: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        };
        Self {
            denoise: self.denoise,
            denoise_amount: clamp(self.denoise_amount, d.denoise_amount, 0.0, 1.0),
            low_cut_hz: clamp(self.low_cut_hz, d.low_cut_hz, 0.0, 400.0),
            low_db: clamp(self.low_db, 0.0, -12.0, 12.0),
            mid_db: clamp(self.mid_db, 0.0, -12.0, 12.0),
            high_db: clamp(self.high_db, 0.0, -12.0, 12.0),
            gate: self.gate,
            gate_db: clamp(self.gate_db, d.gate_db, -90.0, -10.0),
            echo: self.echo,
            echo_ms: clamp(self.echo_ms, d.echo_ms, ECHO_MIN_MS, ECHO_MAX_MS),
            echo_feedback: clamp(self.echo_feedback, d.echo_feedback, 0.0, 0.8),
            echo_mix: clamp(self.echo_mix, d.echo_mix, 0.0, 1.0),
            comp: self.comp,
            comp_threshold_db: clamp(self.comp_threshold_db, d.comp_threshold_db, -60.0, 0.0),
            comp_ratio: clamp(self.comp_ratio, d.comp_ratio, 1.0, 20.0),
            comp_attack_ms: clamp(self.comp_attack_ms, d.comp_attack_ms, 0.5, 100.0),
            comp_release_ms: clamp(self.comp_release_ms, d.comp_release_ms, 10.0, 1000.0),
            comp_makeup_db: clamp(self.comp_makeup_db, d.comp_makeup_db, 0.0, 24.0),
            limiter: self.limiter,
            limiter_ceiling_db: clamp(self.limiter_ceiling_db, d.limiter_ceiling_db, -12.0, 0.0),
            reverb: self.reverb,
            reverb_room: clamp(self.reverb_room, d.reverb_room, 0.0, 1.0),
            reverb_damp: clamp(self.reverb_damp, d.reverb_damp, 0.0, 1.0),
            reverb_mix: clamp(self.reverb_mix, d.reverb_mix, 0.0, 1.0),
            pan: clamp(self.pan, d.pan, -1.0, 1.0),
        }
    }
}

/// Settings shared between the control thread and an input callback.
#[derive(Debug)]
pub struct InputFx {
    denoise: AtomicBool,
    denoise_amount: AtomicU32,
    low_cut_hz: AtomicU32,
    low_db: AtomicU32,
    mid_db: AtomicU32,
    high_db: AtomicU32,
    gate: AtomicBool,
    gate_db: AtomicU32,
    echo: AtomicBool,
    echo_ms: AtomicU32,
    echo_feedback: AtomicU32,
    echo_mix: AtomicU32,
    comp: AtomicBool,
    comp_threshold_db: AtomicU32,
    comp_ratio: AtomicU32,
    comp_attack_ms: AtomicU32,
    comp_release_ms: AtomicU32,
    comp_makeup_db: AtomicU32,
    limiter: AtomicBool,
    limiter_ceiling_db: AtomicU32,
    reverb: AtomicBool,
    reverb_room: AtomicU32,
    reverb_damp: AtomicU32,
    reverb_mix: AtomicU32,
    pan: AtomicU32,
    /// Bumped after every change so the callback knows to reload.
    version: AtomicU32,
}

impl Default for InputFx {
    fn default() -> Self {
        let fx = Self {
            denoise: AtomicBool::new(false),
            denoise_amount: AtomicU32::new(0),
            low_cut_hz: AtomicU32::new(0),
            low_db: AtomicU32::new(0),
            mid_db: AtomicU32::new(0),
            high_db: AtomicU32::new(0),
            gate: AtomicBool::new(false),
            gate_db: AtomicU32::new(0),
            echo: AtomicBool::new(false),
            echo_ms: AtomicU32::new(0),
            echo_feedback: AtomicU32::new(0),
            echo_mix: AtomicU32::new(0),
            comp: AtomicBool::new(false),
            comp_threshold_db: AtomicU32::new(0),
            comp_ratio: AtomicU32::new(0),
            comp_attack_ms: AtomicU32::new(0),
            comp_release_ms: AtomicU32::new(0),
            comp_makeup_db: AtomicU32::new(0),
            limiter: AtomicBool::new(false),
            limiter_ceiling_db: AtomicU32::new(0),
            reverb: AtomicBool::new(false),
            reverb_room: AtomicU32::new(0),
            reverb_damp: AtomicU32::new(0),
            reverb_mix: AtomicU32::new(0),
            pan: AtomicU32::new(0),
            version: AtomicU32::new(0),
        };
        fx.set(FxSettings::default());
        fx
    }
}

impl InputFx {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, s: FxSettings) {
        let s = s.sanitized();
        let r = Ordering::Relaxed;
        self.denoise.store(s.denoise, r);
        self.denoise_amount.store(s.denoise_amount.to_bits(), r);
        self.low_cut_hz.store(s.low_cut_hz.to_bits(), r);
        self.low_db.store(s.low_db.to_bits(), r);
        self.mid_db.store(s.mid_db.to_bits(), r);
        self.high_db.store(s.high_db.to_bits(), r);
        self.gate.store(s.gate, r);
        self.gate_db.store(s.gate_db.to_bits(), r);
        self.echo.store(s.echo, r);
        self.echo_ms.store(s.echo_ms.to_bits(), r);
        self.echo_feedback.store(s.echo_feedback.to_bits(), r);
        self.echo_mix.store(s.echo_mix.to_bits(), r);
        self.comp.store(s.comp, r);
        self.comp_threshold_db
            .store(s.comp_threshold_db.to_bits(), r);
        self.comp_ratio.store(s.comp_ratio.to_bits(), r);
        self.comp_attack_ms.store(s.comp_attack_ms.to_bits(), r);
        self.comp_release_ms.store(s.comp_release_ms.to_bits(), r);
        self.comp_makeup_db.store(s.comp_makeup_db.to_bits(), r);
        self.limiter.store(s.limiter, r);
        self.limiter_ceiling_db
            .store(s.limiter_ceiling_db.to_bits(), r);
        self.reverb.store(s.reverb, r);
        self.reverb_room.store(s.reverb_room.to_bits(), r);
        self.reverb_damp.store(s.reverb_damp.to_bits(), r);
        self.reverb_mix.store(s.reverb_mix.to_bits(), r);
        self.pan.store(s.pan.to_bits(), r);
        self.version.fetch_add(1, Ordering::Release);
    }

    /// Returns true when all input effects are off/neutral (eligible for
    /// bit-perfect Direct passthrough).
    pub fn is_neutral(&self) -> bool {
        let s = self.get();
        !s.denoise
            && s.low_cut_hz <= 0.0
            && s.low_db.abs() < 1e-3
            && s.mid_db.abs() < 1e-3
            && s.high_db.abs() < 1e-3
            && !s.gate
            && !s.echo
            && !s.comp
            && !s.limiter
            && !s.reverb
            && s.pan.abs() < 1e-3
    }

    pub fn get(&self) -> FxSettings {
        let r = Ordering::Relaxed;
        let f = |a: &AtomicU32| f32::from_bits(a.load(r));
        FxSettings {
            denoise: self.denoise.load(r),
            denoise_amount: f(&self.denoise_amount),
            low_cut_hz: f(&self.low_cut_hz),
            low_db: f(&self.low_db),
            mid_db: f(&self.mid_db),
            high_db: f(&self.high_db),
            gate: self.gate.load(r),
            gate_db: f(&self.gate_db),
            echo: self.echo.load(r),
            echo_ms: f(&self.echo_ms),
            echo_feedback: f(&self.echo_feedback),
            echo_mix: f(&self.echo_mix),
            comp: self.comp.load(r),
            comp_threshold_db: f(&self.comp_threshold_db),
            comp_ratio: f(&self.comp_ratio),
            comp_attack_ms: f(&self.comp_attack_ms),
            comp_release_ms: f(&self.comp_release_ms),
            comp_makeup_db: f(&self.comp_makeup_db),
            limiter: self.limiter.load(r),
            limiter_ceiling_db: f(&self.limiter_ceiling_db),
            reverb: self.reverb.load(r),
            reverb_room: f(&self.reverb_room),
            reverb_damp: f(&self.reverb_damp),
            reverb_mix: f(&self.reverb_mix),
            pan: f(&self.pan),
        }
    }

    fn version(&self) -> u32 {
        self.version.load(Ordering::Acquire)
    }
}

/// Second-order IIR filter (RBJ cookbook), transposed direct form II with
/// `f64` coefficients and state for high precision at low frequencies / high Q.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    /// Filter state per channel.
    z: [[f64; 2]; 2],
}

impl Biquad {
    pub(crate) const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
        z: [[0.0; 2]; 2],
    };

    /// Builds from unnormalised coefficients, keeping the channel state so a
    /// settings change does not click.
    fn with(self, b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
            z: self.z,
        }
    }

    pub(crate) fn highpass(self, rate: f32, hz: f32) -> Self {
        let (cos, alpha) = Self::omega(rate as f64, hz as f64, std::f64::consts::FRAC_1_SQRT_2);
        self.with(
            [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
            [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
        )
    }

    pub(crate) fn peak(self, rate: f32, hz: f32, db: f32) -> Self {
        self.peak_q(rate, hz, db, 1.0)
    }

    pub(crate) fn peak_q(self, rate: f32, hz: f32, db: f32, q: f32) -> Self {
        let a = 10f64.powf(db as f64 / 40.0);
        let (cos, alpha) = Self::omega(rate as f64, hz as f64, (q as f64).max(0.1));
        self.with(
            [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
        )
    }

    pub(crate) fn shelf(self, rate: f32, hz: f32, db: f32, high: bool) -> Self {
        let a = 10f64.powf(db as f64 / 40.0);
        let (cos, alpha) = Self::omega(rate as f64, hz as f64, std::f64::consts::FRAC_1_SQRT_2);
        let s = 2.0 * a.sqrt() * alpha;
        let (ap, am) = (a + 1.0, a - 1.0);
        if high {
            self.with(
                [
                    a * (ap + am * cos + s),
                    -2.0 * a * (am + ap * cos),
                    a * (ap + am * cos - s),
                ],
                [ap - am * cos + s, 2.0 * (am - ap * cos), ap - am * cos - s],
            )
        } else {
            self.with(
                [
                    a * (ap - am * cos + s),
                    2.0 * a * (am - ap * cos),
                    a * (ap - am * cos - s),
                ],
                [ap + am * cos + s, -2.0 * (am + ap * cos), ap + am * cos - s],
            )
        }
    }

    /// cos(w0) and alpha for corner `hz` and quality `q`. Corners above
    /// Nyquist are pulled just below it.
    fn omega(rate: f64, hz: f64, q: f64) -> (f64, f64) {
        let w0 = 2.0 * std::f64::consts::PI * hz.min(rate * 0.45) / rate;
        (w0.cos(), w0.sin() / (2.0 * q))
    }

    #[inline]
    pub(crate) fn run(&mut self, ch: usize, x: f32) -> f32 {
        let x = x as f64;
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        let mut z0 = self.b1 * x - self.a1 * y + z[1];
        let mut z1 = self.b2 * x - self.a2 * y;
        // Flush denormals to zero to avoid CPU spikes during silence.
        if z0.abs() < 1e-30 {
            z0 = 0.0;
        }
        if z1.abs() < 1e-30 {
            z1 = 0.0;
        }
        z[0] = z0;
        z[1] = z1;
        y as f32
    }
}

/// Noise gate with hysteresis, hold time and smooth gain ramps.
#[derive(Debug, Clone, Copy)]
struct Gate {
    envelope: f32,
    gain: f32,
    open: bool,
    hold_left: u32,
    // Per-sample coefficients, set from the sample rate.
    env_release: f32,
    attack_step: f32,
    release_step: f32,
    hold: u32,
}

/// The gate closes this far below its threshold, so it does not chatter.
const GATE_HYSTERESIS_DB: f32 = 6.0;

impl Gate {
    fn new(rate: f32) -> Self {
        Self {
            envelope: 0.0,
            gain: 0.0,
            open: false,
            hold_left: 0,
            // Slow enough envelope, hold and fade that word endings and
            // soft consonants are not cut off.
            env_release: (-1.0 / (0.05 * rate)).exp(),
            attack_step: 1.0 / (0.002 * rate),
            release_step: 1.0 / (0.200 * rate),
            hold: (0.25 * rate) as u32,
        }
    }

    #[inline]
    fn gain(&mut self, peak: f32, open_at: f32, close_at: f32) -> f32 {
        // Instant attack, 50 ms release.
        self.envelope = peak.max(self.envelope * self.env_release);
        if self.envelope >= open_at {
            self.open = true;
            self.hold_left = self.hold;
        } else if self.envelope < close_at {
            if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.open = false;
            }
        }
        self.gain = if self.open {
            (self.gain + self.attack_step).min(1.0)
        } else {
            (self.gain - self.release_step).max(0.0)
        };
        self.gain
    }
}

/// RNNoise works on 480 samples (10 ms) at 48 kHz.
const RNN_FRAME: usize = DenoiseState::FRAME_SIZE;
const RNN_RATE: u32 = 48_000;
/// RNNoise expects 16-bit sized values instead of -1…1.
const RNN_SCALE: f32 = 32768.0;

/// RNNoise fades its gain out fast once speech ends and takes quiet word
/// endings with it. The attenuation it applied (output energy over input
/// energy of a frame) is therefore only allowed to deepen slowly: what lies
/// between the held and the actual gain is mixed back in from the input.
const TAIL_DECAY: f32 = 0.92; // per 10 ms frame: about 120 ms
/// Frames quieter than this (mean square, 16-bit scale; about -80 dBFS) are
/// left as RNNoise made them.
const TAIL_FLOOR: f32 = 10.0;

#[derive(Debug, Clone, Copy, Default)]
struct TailHold {
    held: f32,
    /// The weight of the previous frame, where the ramp starts.
    last: f32,
}

impl TailHold {
    /// How much of the unprocessed input to mix in (0…1) for a frame that
    /// RNNoise attenuated to `gain` (0…1).
    fn weight(&mut self, gain: f32) -> f32 {
        self.held = gain.max(self.held * TAIL_DECAY);
        if gain >= 0.98 {
            return 0.0;
        }
        ((self.held - gain) / (1.0 - gain)).clamp(0.0, 1.0)
    }
}

/// One channel of RNNoise. Collects a frame, then plays the frame it
/// processed before: 10 ms of delay, no allocation while running.
struct Denoiser {
    state: Box<DenoiseState<'static>>,
    input: [f32; RNN_FRAME],
    output: [f32; RNN_FRAME],
    pos: usize,
    tail: TailHold,
    /// Share of the processed signal in the output, 0…1.
    amount: f32,
}

impl Denoiser {
    fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            input: [0.0; RNN_FRAME],
            output: [0.0; RNN_FRAME],
            pos: 0,
            tail: TailHold::default(),
            amount: 1.0,
        }
    }

    /// Starts over, so nothing stale plays when the effect is switched on.
    fn clear(&mut self) {
        self.input.fill(0.0);
        self.output.fill(0.0);
        self.pos = 0;
        self.tail = TailHold::default();
    }

    /// Mixes input back into the frame just processed, see [`TailHold`]. The
    /// weight ramps over the frame, so there are no steps.
    fn hold_tail(&mut self) {
        let energy = |frame: &[f32; RNN_FRAME]| frame.iter().map(|v| v * v).sum::<f32>();
        let (before, after) = (energy(&self.input), energy(&self.output));
        let gain = if before < RNN_FRAME as f32 * TAIL_FLOOR {
            1.0
        } else {
            (after / before).sqrt().min(1.0)
        };
        let from = self.tail.last;
        let to = self.tail.weight(gain);
        self.tail.last = to;
        for (n, (out, input)) in self.output.iter_mut().zip(&self.input).enumerate() {
            let w = from + (to - from) * (n + 1) as f32 / RNN_FRAME as f32;
            *out += (*input - *out) * w;
        }
    }

    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.output[self.pos];
        self.input[self.pos] = x * RNN_SCALE;
        self.pos += 1;
        if self.pos == RNN_FRAME {
            self.pos = 0;
            self.state.process_frame(&mut self.output, &self.input);
            self.hold_tail();
            if self.amount < 1.0 {
                for (out, input) in self.output.iter_mut().zip(&self.input) {
                    *out += (*input - *out) * (1.0 - self.amount);
                }
            }
            for v in &mut self.output {
                *v = (*v / RNN_SCALE).clamp(-1.0, 1.0);
            }
        }
        y
    }
}

pub const ECHO_MIN_MS: f32 = 50.0;
pub const ECHO_MAX_MS: f32 = 1000.0;

/// Stereo delay line with feedback. The buffer is allocated once, up front.
struct Echo {
    /// Interleaved stereo, `capacity` frames.
    buf: Vec<f32>,
    capacity: usize,
    write: usize,
    delay: usize,
    feedback: f32,
    mix: f32,
    running: bool,
}

impl Echo {
    fn new(rate: f32) -> Self {
        let capacity = (rate * ECHO_MAX_MS / 1000.0) as usize + 2;
        Self {
            buf: vec![0.0; capacity * 2],
            capacity,
            write: 0,
            delay: capacity - 1,
            feedback: 0.0,
            mix: 0.0,
            running: false,
        }
    }

    fn set(&mut self, rate: f32, s: &FxSettings) {
        self.delay = ((rate * s.echo_ms / 1000.0) as usize).clamp(1, self.capacity - 1);
        self.feedback = s.echo_feedback;
        self.mix = s.echo_mix;
    }

    fn run(&mut self, frames: &mut [f32]) {
        if !self.running {
            self.buf.fill(0.0);
            self.running = true;
        }
        for frame in frames.chunks_exact_mut(2) {
            let read = (self.write + self.capacity - self.delay) % self.capacity;
            for (ch, v) in frame.iter_mut().enumerate() {
                let delayed = self.buf[read * 2 + ch];
                self.buf[self.write * 2 + ch] = (*v + delayed * self.feedback).clamp(-1.0, 1.0);
                *v = (*v + delayed * self.mix).clamp(-1.0, 1.0);
            }
            self.write = (self.write + 1) % self.capacity;
        }
    }
}

/// Feed-forward stereo-linked compressor with attack, release and makeup gain.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Compressor {
    envelope: f32,
    threshold_db: f32,
    ratio: f32,
    attack: f32,
    release: f32,
    makeup: f32,
}

impl Compressor {
    pub(crate) fn new(rate: f32) -> Self {
        Self {
            envelope: 0.0,
            threshold_db: -20.0,
            ratio: 4.0,
            attack: coeff_ms(rate, 10.0),
            release: coeff_ms(rate, 120.0),
            makeup: 1.0,
        }
    }

    pub(crate) fn set(
        &mut self,
        rate: f32,
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
    ) {
        self.threshold_db = threshold_db;
        self.ratio = ratio.max(1.0);
        self.attack = coeff_ms(rate, attack_ms);
        self.release = coeff_ms(rate, release_ms);
        self.makeup = linear(makeup_db);
    }

    pub(crate) fn reset(&mut self) {
        self.envelope = 0.0;
    }

    #[inline]
    pub(crate) fn run(&mut self, frames: &mut [f32]) {
        let slope = 1.0 - 1.0 / self.ratio;
        for frame in frames.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            let c = if peak > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope = c * self.envelope + (1.0 - c) * peak;
            let gain = if self.envelope > 1e-6 {
                let db = 20.0 * self.envelope.log10();
                if db > self.threshold_db {
                    linear(-(db - self.threshold_db) * slope)
                } else {
                    1.0
                }
            } else {
                1.0
            };
            let g = gain * self.makeup;
            frame[0] *= g;
            frame[1] *= g;
        }
    }
}

/// Fast-attack brickwall peak limiter with smooth release.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limiter {
    ceiling: f32,
    gain: f32,
    release: f32,
}

impl Limiter {
    pub(crate) fn new(rate: f32) -> Self {
        Self {
            ceiling: linear(-1.0),
            gain: 1.0,
            release: coeff_ms(rate, 50.0),
        }
    }

    pub(crate) fn set(&mut self, ceiling_db: f32) {
        self.ceiling = linear(ceiling_db).max(1e-4);
    }

    pub(crate) fn reset(&mut self) {
        self.gain = 1.0;
    }

    #[inline]
    pub(crate) fn run(&mut self, frames: &mut [f32]) {
        for frame in frames.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            let target = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            if target < self.gain {
                // Instant attack to guarantee the ceiling is not breached.
                self.gain = target;
            } else {
                self.gain = self.release * self.gain + (1.0 - self.release) * target;
            }
            frame[0] *= self.gain;
            frame[1] *= self.gain;
        }
    }
}

fn coeff_ms(rate: f32, ms: f32) -> f32 {
    (-1.0 / ((ms.max(0.1) * 0.001) * rate.max(1.0))).exp()
}

/// Freeverb-style damped comb filter.
struct Comb {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.filter_store = 0.0;
    }

    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let out = self.buf[self.idx];
        self.filter_store = out * damp2 + self.filter_store * damp1;
        self.buf[self.idx] = x + self.filter_store * feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

/// Allpass filter for reverb diffusion.
struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let bufout = self.buf[self.idx];
        let out = -x + bufout;
        self.buf[self.idx] = x + bufout * 0.5;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

/// Compact Freeverb-style stereo reverb (4 combs + 2 allpasses per channel).
/// Buffers are pre-allocated once on construction.
struct Reverb {
    combs_l: [Comb; 4],
    combs_r: [Comb; 4],
    allpass_l: [Allpass; 2],
    allpass_r: [Allpass; 2],
    feedback: f32,
    damp1: f32,
    damp2: f32,
    mix: f32,
    running: bool,
}

impl Reverb {
    fn new(rate: f32) -> Self {
        let scale = rate / 44_100.0;
        let len = |n: usize| ((n as f32 * scale) as usize).max(1);
        const COMBS: [usize; 4] = [1116, 1277, 1422, 1617];
        const ALLPASS: [usize; 2] = [556, 341];
        const STEREO_SPREAD: usize = 23;
        Self {
            combs_l: COMBS.map(|n| Comb::new(len(n))),
            combs_r: COMBS.map(|n| Comb::new(len(n + STEREO_SPREAD))),
            allpass_l: ALLPASS.map(|n| Allpass::new(len(n))),
            allpass_r: ALLPASS.map(|n| Allpass::new(len(n + STEREO_SPREAD))),
            feedback: 0.7,
            damp1: 0.2,
            damp2: 0.8,
            mix: 0.25,
            running: false,
        }
    }

    fn set(&mut self, room: f32, damp: f32, mix: f32) {
        self.feedback = 0.7 + room.clamp(0.0, 1.0) * 0.28;
        self.damp1 = damp.clamp(0.0, 1.0) * 0.4;
        self.damp2 = 1.0 - self.damp1;
        self.mix = mix.clamp(0.0, 1.0);
    }

    fn clear(&mut self) {
        for c in self.combs_l.iter_mut().chain(&mut self.combs_r) {
            c.clear();
        }
        for a in self.allpass_l.iter_mut().chain(&mut self.allpass_r) {
            a.clear();
        }
    }

    fn run(&mut self, frames: &mut [f32]) {
        if !self.running {
            self.clear();
            self.running = true;
        }
        let dry = 1.0 - self.mix;
        let wet = self.mix;
        for frame in frames.chunks_exact_mut(2) {
            let input = (frame[0] + frame[1]) * 0.015;
            let mut out_l = 0.0f32;
            let mut out_r = 0.0f32;
            for c in &mut self.combs_l {
                out_l += c.process(input, self.feedback, self.damp1, self.damp2);
            }
            for c in &mut self.combs_r {
                out_r += c.process(input, self.feedback, self.damp1, self.damp2);
            }
            for a in &mut self.allpass_l {
                out_l = a.process(out_l);
            }
            for a in &mut self.allpass_r {
                out_r = a.process(out_r);
            }
            frame[0] = (frame[0] * dry + out_l * wet).clamp(-1.0, 1.0);
            frame[1] = (frame[1] * dry + out_r * wet).clamp(-1.0, 1.0);
        }
    }
}

/// Equal-power stereo panning (-1 = left, 0 = center, 1 = right).
#[inline]
fn apply_pan(frames: &mut [f32], pan: f32) {
    if pan == 0.0 {
        return;
    }
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * (std::f32::consts::FRAC_PI_4);
    let gl = angle.cos() * std::f32::consts::SQRT_2;
    let gr = angle.sin() * std::f32::consts::SQRT_2;
    for frame in frames.chunks_exact_mut(2) {
        frame[0] *= gl;
        frame[1] *= gr;
    }
}

/// The effects of one input, run in its callback. Real-time safe.
///
/// Heavy buffers (`denoise`, `echo`, `reverb`) are allocated lazily the first
/// time each effect is enabled and released again when turned off.
pub struct FxChain {
    /// Left and right; only at [`RNN_RATE`] and while `denoise` is enabled.
    denoise: Option<[Denoiser; 2]>,
    denoising: bool,
    sample_rate: u32,
    rate: f32,
    seen: Option<u32>,
    settings: FxSettings,
    low_cut: Biquad,
    low: Biquad,
    mid: Biquad,
    high: Biquad,
    gate: Gate,
    comp: Compressor,
    limiter: Limiter,
    echo: Option<Echo>,
    reverb: Option<Reverb>,
    open_at: f32,
    close_at: f32,
}

pub(crate) fn linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

impl FxChain {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1) as f32;
        Self {
            denoise: None,
            denoising: false,
            sample_rate,
            rate,
            seen: None,
            settings: FxSettings::default(),
            low_cut: Biquad::IDENTITY,
            low: Biquad::IDENTITY,
            mid: Biquad::IDENTITY,
            high: Biquad::IDENTITY,
            gate: Gate::new(rate),
            comp: Compressor::new(rate),
            limiter: Limiter::new(rate),
            echo: None,
            reverb: None,
            open_at: 0.0,
            close_at: 0.0,
        }
    }

    fn reload(&mut self, s: FxSettings) {
        let rate = self.rate;
        self.settings = s;
        if s.denoise && self.sample_rate == RNN_RATE {
            if self.denoise.is_none() {
                self.denoise = Some([Denoiser::new(), Denoiser::new()]);
            }
        } else {
            self.denoise = None;
            self.denoising = false;
        }
        if s.low_cut_hz > 0.0 {
            self.low_cut = self.low_cut.highpass(rate, s.low_cut_hz);
        }
        self.low = self.low.shelf(rate, 120.0, s.low_db, false);
        self.mid = self.mid.peak(rate, 2500.0, s.mid_db);
        self.high = self.high.shelf(rate, 8000.0, s.high_db, true);
        self.open_at = linear(s.gate_db);
        self.close_at = linear(s.gate_db - GATE_HYSTERESIS_DB);
        self.comp.set(
            rate,
            s.comp_threshold_db,
            s.comp_ratio,
            s.comp_attack_ms,
            s.comp_release_ms,
            s.comp_makeup_db,
        );
        self.limiter.set(s.limiter_ceiling_db);
        if s.echo {
            self.echo.get_or_insert_with(|| Echo::new(rate)).set(rate, &s);
        } else {
            self.echo = None;
        }
        if s.reverb {
            self.reverb
                .get_or_insert_with(|| Reverb::new(rate))
                .set(s.reverb_room, s.reverb_damp, s.reverb_mix);
        } else {
            self.reverb = None;
        }
    }

    /// Processes interleaved stereo frames in place.
    pub fn process(&mut self, fx: &InputFx, frames: &mut [f32]) {
        let version = fx.version();
        if self.seen != Some(version) {
            self.seen = Some(version);
            self.reload(fx.get());
        }
        let s = self.settings;
        let denoise = s.denoise.then_some(self.denoise.as_mut()).flatten();
        if let Some([left, right]) = denoise {
            if !self.denoising {
                left.clear();
                right.clear();
            }
            left.amount = s.denoise_amount;
            right.amount = s.denoise_amount;
            for frame in frames.chunks_exact_mut(2) {
                frame[0] = left.run(frame[0]);
                frame[1] = right.run(frame[1]);
            }
            self.denoising = true;
        } else {
            self.denoising = false;
        }
        let filters = [
            (s.low_cut_hz > 0.0, &mut self.low_cut),
            (s.low_db != 0.0, &mut self.low),
            (s.mid_db != 0.0, &mut self.mid),
            (s.high_db != 0.0, &mut self.high),
        ];
        for (on, filter) in filters {
            if on {
                for frame in frames.chunks_exact_mut(2) {
                    frame[0] = filter.run(0, frame[0]);
                    frame[1] = filter.run(1, frame[1]);
                }
            }
        }
        if s.gate {
            for frame in frames.chunks_exact_mut(2) {
                let peak = frame[0].abs().max(frame[1].abs());
                let g = self.gate.gain(peak, self.open_at, self.close_at);
                frame[0] *= g;
                frame[1] *= g;
            }
        }
        if s.comp {
            self.comp.run(frames);
        } else {
            self.comp.reset();
        }
        if let Some(echo) = self.echo.as_mut() {
            echo.run(frames);
        }
        if let Some(reverb) = self.reverb.as_mut() {
            reverb.run(frames);
        }
        if s.limiter {
            self.limiter.run(frames);
        } else {
            self.limiter.reset();
        }
        apply_pan(frames, s.pan);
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

    /// Peak of the second half, after the filters settled.
    fn peak(buf: &[f32]) -> f32 {
        buf[buf.len() / 2..].iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    fn run(settings: FxSettings, mut buf: Vec<f32>) -> Vec<f32> {
        let fx = InputFx::new();
        fx.set(settings);
        let mut chain = FxChain::new(RATE);
        for block in buf.chunks_mut(128) {
            chain.process(&fx, block);
        }
        buf
    }

    #[test]
    fn echo_repeats_the_voice_after_the_delay() {
        let ms = 100.0;
        let delay = (RATE as f32 * ms / 1000.0) as usize;
        let mut input = vec![0.0; 2 * RATE as usize / 2];
        input[0] = 0.5;
        input[1] = 0.5;
        let out = run(
            FxSettings {
                echo: true,
                echo_ms: ms,
                echo_feedback: 0.5,
                echo_mix: 1.0,
                ..FxSettings::default()
            },
            input,
        );
        assert_eq!(out[0], 0.5);
        assert!((out[delay * 2] - 0.5).abs() < 1e-6);
        assert!((out[delay * 4] - 0.25).abs() < 1e-6);
        assert_eq!(out[delay * 2 - 2], 0.0);
    }

    #[test]
    fn echo_off_is_transparent_and_forgets_the_tail() {
        let fx = InputFx::new();
        let mut chain = FxChain::new(RATE);
        fx.set(FxSettings {
            echo: true,
            ..FxSettings::default()
        });
        let mut loud = sine(440.0, 0.5, 4800);
        chain.process(&fx, &mut loud);
        fx.set(FxSettings::default());
        let mut quiet = vec![0.0; 2 * 48_000];
        chain.process(&fx, &mut quiet);
        assert!(quiet.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn default_is_transparent() {
        let input = sine(440.0, 0.5, 4800);
        assert_eq!(run(FxSettings::default(), input.clone()), input);
    }

    /// Steady noise from a fixed sequence, on both sides.
    fn noise(amp: f32, frames: usize) -> Vec<f32> {
        let mut x: u32 = 12345;
        (0..frames)
            .flat_map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                let v = amp * ((x >> 8) as f32 / (1u32 << 23) as f32 - 1.0);
                [v, v]
            })
            .collect()
    }

    fn rms(buf: &[f32]) -> f32 {
        (buf.iter().map(|v| v * v).sum::<f32>() / buf.len() as f32).sqrt()
    }

    /// What RNNoise does to real noise needs a listen (it is trained on
    /// speech and everyday noise, not synthetic signals); here it must not
    /// damage a clean signal or overshoot.
    #[test]
    fn denoise_passes_a_clean_tone_without_overshoot() {
        let input = sine(440.0, 0.5, 48_000);
        let s = FxSettings {
            denoise: true,
            ..Default::default()
        };
        let out = run(s, input.clone());
        let (before, after) = (rms(&input[48_000..]), rms(&out[48_000..]));
        assert!(
            (after / before - 1.0).abs() < 0.1,
            "tone {before} -> {after}"
        );
        assert!(out.iter().all(|v| v.abs() <= 1.0));
    }

    #[test]
    fn tail_hold_lets_the_gain_deepen_only_slowly() {
        let mut t = TailHold::default();
        // Speech: RNNoise passes everything, nothing is mixed in.
        assert_eq!(t.weight(1.0), 0.0);
        // Speech ends: RNNoise drops to 0.1 at once. The held gain falls
        // from 1 by 8 % a frame (effective gain 0.92), so most of the input
        // is mixed back in …
        let first = t.weight(0.1);
        assert!((first - 0.911).abs() < 0.01, "{first}");
        let mut last = first;
        // … less and less, until nothing is.
        for _ in 0..80 {
            let w = t.weight(0.1);
            assert!(w <= last + 1e-6);
            last = w;
        }
        assert!(last < 1e-3, "{last}");
        // Steady noise suppression never mixes anything in.
        assert_eq!(t.weight(0.1), 0.0);
    }

    #[test]
    fn denoise_delays_by_one_frame_and_starts_silent() {
        let s = FxSettings {
            denoise: true,
            ..Default::default()
        };
        let out = run(s, sine(440.0, 0.5, 4800));
        assert!(out[..RNN_FRAME * 2].iter().all(|v| *v == 0.0));
    }

    /// The amount only blends after the suppression: 0 plays the input
    /// (one frame late), 1 the suppressed signal, in between the average.
    #[test]
    fn denoise_amount_blends_between_input_and_suppressed() {
        let input = noise(0.1, 48_000);
        let run_with = |amount: f32| {
            let s = FxSettings {
                denoise: true,
                denoise_amount: amount,
                ..Default::default()
            };
            run(s, input.clone())
        };
        let (full, half, none) = (run_with(1.0), run_with(0.5), run_with(0.0));
        let delay = RNN_FRAME * 2;
        for n in delay..input.len() {
            assert!((none[n] - input[n - delay]).abs() < 1e-4, "{n}");
            let mid = (full[n] + none[n]) / 2.0;
            assert!((half[n] - mid).abs() < 1e-4, "{n}");
        }
        assert!(rms(&full) != rms(&none));
    }

    #[test]
    fn denoise_is_skipped_off_48_khz() {
        let fx = InputFx::new();
        fx.set(FxSettings {
            denoise: true,
            ..Default::default()
        });
        let input = sine(440.0, 0.5, 4410);
        let mut out = input.clone();
        let mut chain = FxChain::new(44_100);
        for block in out.chunks_mut(128) {
            chain.process(&fx, block);
        }
        assert_eq!(out, input);
    }

    #[test]
    fn switching_denoise_off_restores_the_plain_signal() {
        let fx = InputFx::new();
        let mut chain = FxChain::new(RATE);
        fx.set(FxSettings {
            denoise: true,
            ..Default::default()
        });
        let mut buf = noise(0.1, 4800);
        chain.process(&fx, &mut buf);
        fx.set(FxSettings::default());
        let input = sine(440.0, 0.5, 1000);
        let mut out = input.clone();
        chain.process(&fx, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn low_cut_removes_rumble_keeps_voice() {
        let s = FxSettings {
            low_cut_hz: 100.0,
            ..Default::default()
        };
        assert!(peak(&run(s, sine(30.0, 0.5, 9600))) < 0.06);
        assert!(peak(&run(s, sine(1000.0, 0.5, 9600))) > 0.49);
    }

    #[test]
    fn eq_bands_boost_their_range() {
        let boost = |s: FxSettings, hz| peak(&run(s, sine(hz, 0.1, 9600))) / 0.1;
        let low = FxSettings {
            low_db: 6.0,
            ..Default::default()
        };
        assert!((boost(low, 40.0) - 2.0).abs() < 0.1);
        assert!((boost(low, 5000.0) - 1.0).abs() < 0.05);
        let mid = FxSettings {
            mid_db: -6.0,
            ..Default::default()
        };
        assert!((boost(mid, 2500.0) - 0.5).abs() < 0.03);
        let high = FxSettings {
            high_db: 6.0,
            ..Default::default()
        };
        assert!((boost(high, 18_000.0) - 2.0).abs() < 0.15);
        assert!((boost(high, 200.0) - 1.0).abs() < 0.05);
    }

    #[test]
    fn gate_mutes_quiet_and_passes_loud() {
        let s = FxSettings {
            gate: true,
            gate_db: -40.0,
            ..Default::default()
        };
        // -60 dBFS noise floor: closed.
        assert!(peak(&run(s, sine(440.0, 0.001, 9600))) < 1e-6);
        // -12 dBFS speech: open and untouched.
        let loud = run(s, sine(440.0, 0.25, 9600));
        assert!((peak(&loud) - 0.25).abs() < 1e-3);
    }

    #[test]
    fn gate_holds_then_fades() {
        let s = FxSettings {
            gate: true,
            gate_db: -40.0,
            ..Default::default()
        };
        let mut buf = sine(440.0, 0.25, 4800);
        buf.extend(sine(440.0, 0.001, 60_000));
        let out = run(s, buf);
        let at = |ms: usize| {
            let i = (4800 + ms * 48) * 2;
            out[i..i + 960].iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        // Still open while a word fades out, closed well after it.
        assert!(at(50) > 0.0009);
        assert!(at(350) > 0.0009);
        assert!(at(900) < 1e-6);
    }

    #[test]
    fn sanitizes_settings() {
        let s = FxSettings {
            low_cut_hz: f32::NAN,
            low_db: 40.0,
            gate_db: -500.0,
            comp_ratio: 100.0,
            limiter_ceiling_db: 5.0,
            reverb_room: -1.0,
            pan: 2.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.low_cut_hz, 0.0);
        assert_eq!(s.low_db, 12.0);
        assert_eq!(s.gate_db, -90.0);
        assert_eq!(s.comp_ratio, 20.0);
        assert_eq!(s.limiter_ceiling_db, 0.0);
        assert_eq!(s.reverb_room, 0.0);
        assert_eq!(s.pan, 1.0);
    }

    #[test]
    fn compressor_attenuates_above_threshold() {
        let s = FxSettings {
            comp: true,
            comp_threshold_db: -20.0,
            comp_ratio: 4.0,
            comp_attack_ms: 1.0,
            comp_release_ms: 50.0,
            comp_makeup_db: 0.0,
            ..Default::default()
        };
        // -6 dBFS (0.5) is 14 dB above -20 dBFS -> compressed noticeably.
        let loud = run(s, sine(440.0, 0.5, 19_200));
        assert!(peak(&loud) < 0.35, "got {}", peak(&loud));
        // -30 dBFS (0.0316) is below threshold -> untouched.
        let quiet = run(s, sine(440.0, 0.03, 9600));
        assert!((peak(&quiet) - 0.03).abs() < 1e-3);
    }

    #[test]
    fn limiter_enforces_ceiling() {
        let ceiling_db = -6.0;
        let ceiling = linear(ceiling_db);
        let s = FxSettings {
            limiter: true,
            limiter_ceiling_db: ceiling_db,
            ..Default::default()
        };
        let out = run(s, sine(440.0, 0.95, 9600));
        let max_sample = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(
            max_sample <= ceiling + 1e-4,
            "max {max_sample} exceeded ceiling {ceiling}"
        );
    }

    #[test]
    fn reverb_adds_tail_after_impulse() {
        let s = FxSettings {
            reverb: true,
            reverb_room: 0.7,
            reverb_damp: 0.3,
            reverb_mix: 0.5,
            ..Default::default()
        };
        let mut buf = vec![0.0f32; 24_000 * 2];
        buf[0] = 0.8;
        buf[1] = 0.8;
        let out = run(s, buf);
        let tail_peak = out[2000..20_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(tail_peak > 1e-3, "expected reverb tail, got {tail_peak}");
    }

    #[test]
    fn pan_steers_stereo_balance() {
        let input = sine(440.0, 0.5, 2000);
        let left = run(
            FxSettings {
                pan: -1.0,
                ..Default::default()
            },
            input.clone(),
        );
        assert!(left[100] != 0.0);
        assert!(left[101].abs() < 1e-5);

        let right = run(
            FxSettings {
                pan: 1.0,
                ..Default::default()
            },
            input,
        );
        assert!(right[100].abs() < 1e-5);
        assert!(right[101] != 0.0);
    }

    #[test]
    fn biquad_f64_low_freq_high_q_is_stable_and_flushes_denormals() {
        let mut f = Biquad::IDENTITY.peak_q(48_000.0, 20.0, 12.0, 10.0);
        // Feed an impulse, then long silence.
        let y0 = f.run(0, 1.0);
        assert!(y0.is_finite());
        let mut max_abs = y0.abs();
        for _ in 0..96_000 {
            let y = f.run(0, 0.0);
            assert!(y.is_finite(), "non-finite biquad output: {y}");
            max_abs = max_abs.max(y.abs());
        }
        assert!(max_abs < 10.0, "filter blew up: max_abs={max_abs}");
        // After 2 seconds of silence, a 20 Hz Q=10 filter has decayed deeply.
        assert!(f.z[0][0].abs() < 1e-5 && f.z[0][1].abs() < 1e-5);
        // Sub-denormal state flushes straight to zero.
        f.z[0] = [1e-32, -1e-32];
        assert_eq!(f.run(0, 0.0), 1e-32f32);
        assert_eq!(f.z[0], [0.0, 0.0]);
    }
}
