//! One input feeding one output: ring buffer, resampler and drift control.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

use audioadapter_buffers::direct::InterleavedSlice;
use rtrb::{Consumer, Producer, RingBuffer};
use rubato::{
    Adjustable, Async, FixedAsync, PolynomialDegree, Resampler, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};

use crate::drift::{DriftController, MAX_CORRECTION};
use crate::BUS_CHANNELS;

/// Output frames the resampler produces per step.
const CHUNK_FRAMES: usize = 128;
/// Time constant of the gain smoothing that avoids clicks on fader moves.
const GAIN_SMOOTHING_S: f32 = 0.01;
/// Fill beyond this many targets is a backlog (e.g. after the output stalled)
/// that drift control would take minutes to work off: it is cut instead.
const BACKLOG_TARGETS: usize = 3;
/// Filter length and table oversampling of the rate converter.
const SINC_TAPS: usize = 256;
const SINC_OVERSAMPLING: usize = 256;
/// Below this applied gain a muted lane counts as silent.
const SILENT_GAIN: f32 = 1e-5;

/// Per-lane resampler quality profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResamplerQuality {
    /// Low-latency polynomial resampler even across sample-rate changes
    /// (ideal for Game inputs mixed into a 192/384 kHz DAC).
    Fast,
    /// Polynomial for same-rate drift, 256-tap Sinc for rate changes.
    #[default]
    Standard,
    /// Full 256-tap Sinc everywhere (flat to 20 kHz even under drift).
    HqSinc,
}

/// Counters for one lane, readable from any thread.
#[derive(Debug, Default)]
pub struct LaneStats {
    /// Ring buffer fill in input frames, as seen by the output side.
    pub fill_frames: AtomicU64,
    /// Current drift correction in ppm (negative: consuming input faster).
    pub correction_ppm: AtomicI32,
    /// Input frames dropped because the ring buffer was full.
    pub dropped_frames: AtomicU64,
    /// Output chunks filled with silence because the buffer ran empty.
    pub underruns: AtomicU64,
    /// When true (and input/output rates match at unity gain), bypasses the
    /// resampler completely for bit-perfect passthrough.
    pub direct_bypass: AtomicBool,
}

/// Lane parameters fixed when the topology is built.
#[derive(Debug, Clone, Copy)]
pub struct LaneSpec {
    pub input_rate: u32,
    pub output_rate: u32,
    /// Ring buffer fill the drift control aims for, in milliseconds.
    pub target_ms: u32,
    /// Legacy global HQ drift toggle (promotes `Standard` to `HqSinc`).
    pub hq_drift: bool,
    /// Per-lane resampler quality profile.
    pub quality: ResamplerQuality,
}

/// Creates both ends of a lane. The producer goes to the input callback,
/// the [`Lane`] to the output callback. `stats` outlives reconnections, so
/// the UI can keep one handle per (input, output) pair.
pub fn lane(spec: LaneSpec, stats: Arc<LaneStats>) -> (Producer<f32>, Lane) {
    let target_frames = (spec.input_rate as u64 * spec.target_ms as u64 / 1000).max(1) as usize;
    let capacity_frames = (target_frames * 4).max(spec.input_rate as usize / 2);
    let (producer, consumer) = RingBuffer::new(capacity_frames * BUS_CHANNELS);

    let resampler = make_resampler(&spec);

    let in_buf = vec![0.0; resampler.input_frames_max() * BUS_CHANNELS];
    let out_buf = vec![0.0; resampler.output_frames_max() * BUS_CHANNELS];
    let lane = Lane {
        consumer,
        resampler,
        controller: DriftController::new(target_frames, spec.input_rate),
        same_rate: spec.input_rate == spec.output_rate,
        target_frames,
        chunk_dt_s: CHUNK_FRAMES as f64 / spec.output_rate as f64,
        gain_alpha: 1.0 - (-1.0 / (GAIN_SMOOTHING_S * spec.output_rate as f32)).exp(),
        in_buf,
        out_buf,
        out_pos: 0,
        out_len: 0,
        primed: false,
        gain: 0.0,
        stats,
    };
    (producer, lane)
}

/// The resampler of a lane: selected per [`ResamplerQuality`].
fn make_resampler(spec: &LaneSpec) -> Async<f32> {
    let ratio = spec.output_rate as f64 / spec.input_rate as f64;
    let max_rel = 1.0 + 2.0 * MAX_CORRECTION;
    let effective = match spec.quality {
        ResamplerQuality::Standard if spec.hq_drift => ResamplerQuality::HqSinc,
        q => q,
    };
    let use_poly = match effective {
        ResamplerQuality::Fast => true,
        ResamplerQuality::Standard => spec.input_rate == spec.output_rate,
        ResamplerQuality::HqSinc => false,
    };
    if use_poly {
        Async::new_poly(
            ratio,
            max_rel,
            PolynomialDegree::Septic,
            CHUNK_FRAMES,
            BUS_CHANNELS,
            FixedAsync::Output,
        )
    } else {
        // Real rate conversion (e.g. 44.1 -> 48 kHz) or HQ Sinc mode
        // uses a 256-tap Sinc filter to keep the top octave flat to 20 kHz.
        let params = SincInterpolationParameters::new(SINC_TAPS, WindowFunction::Blackman2)
            .oversampling_factor(SINC_OVERSAMPLING)
            .interpolation(SincInterpolationType::Cubic);
        Async::new_sinc(
            ratio,
            max_rel,
            &params,
            CHUNK_FRAMES,
            BUS_CHANNELS,
            FixedAsync::Output,
        )
    }
    .expect("valid resampler parameters")
}

/// Output side of a lane. Owned by the output callback; never allocates
/// after construction.
pub struct Lane {
    consumer: Consumer<f32>,
    resampler: Async<f32>,
    controller: DriftController,
    same_rate: bool,
    target_frames: usize,
    chunk_dt_s: f64,
    gain_alpha: f32,
    in_buf: Vec<f32>,
    out_buf: Vec<f32>,
    out_pos: usize,
    out_len: usize,
    primed: bool,
    gain: f32,
    stats: Arc<LaneStats>,
}

impl Lane {
    /// Mixes the next `out.len() / 2` frames into `out` (interleaved stereo),
    /// moving the applied gain smoothly towards `target_gain`.
    pub fn render_add(&mut self, out: &mut [f32], target_gain: f32) {
        if target_gain == 0.0 && self.gain < SILENT_GAIN {
            // Muted or off: skip the resampler, it is most of the cost.
            self.gain = 0.0;
            return self.idle();
        }
        if self.same_rate
            && self.stats.direct_bypass.load(Relaxed)
            && (target_gain - 1.0).abs() < 1e-4
        {
            return self.render_direct_bypass(out);
        }
        let frames = out.len() / BUS_CHANNELS;
        let mut done = 0;
        while done < frames {
            if self.out_pos == self.out_len {
                self.next_chunk();
            }
            let n = (self.out_len - self.out_pos).min(frames - done);
            let src = &self.out_buf[self.out_pos * BUS_CHANNELS..(self.out_pos + n) * BUS_CHANNELS];
            let dst = &mut out[done * BUS_CHANNELS..(done + n) * BUS_CHANNELS];
            for (d, s) in dst
                .chunks_exact_mut(BUS_CHANNELS)
                .zip(src.chunks_exact(BUS_CHANNELS))
            {
                self.gain += (target_gain - self.gain) * self.gain_alpha;
                for (d, s) in d.iter_mut().zip(s) {
                    *d += s * self.gain;
                }
            }
            self.out_pos += n;
            done += n;
        }
    }

    /// Bit-perfect passthrough: copies samples straight from the ring buffer
    /// into `out` without invoking the resampler or gain scaling.
    fn render_direct_bypass(&mut self, out: &mut [f32]) {
        self.gain = 1.0;
        self.out_pos = self.out_len;
        self.stats.correction_ppm.store(0, Relaxed);

        let frames = out.len() / BUS_CHANNELS;
        let mut fill = self.consumer.slots() / BUS_CHANNELS;
        if fill > self.target_frames * BACKLOG_TARGETS {
            self.trim_to_target(fill);
            fill = self.target_frames;
        }
        self.stats.fill_frames.store(fill as u64, Relaxed);

        if !self.primed {
            if fill < self.target_frames {
                return;
            }
            self.primed = true;
        }

        if fill < frames {
            self.primed = false;
            self.stats.underruns.fetch_add(1, Relaxed);
            return;
        }

        let samples = frames * BUS_CHANNELS;
        if let Ok(chunk) = self.consumer.read_chunk(samples) {
            let (a, b) = chunk.as_slices();
            for (d, &s) in out[..a.len()].iter_mut().zip(a) {
                *d += s;
            }
            for (d, &s) in out[a.len()..samples].iter_mut().zip(b) {
                *d += s;
            }
            chunk.commit_all();
        }
    }

    /// Drops input beyond the target fill, so the lane stays in step and
    /// plays on without delay once it is unmuted.
    fn idle(&mut self) {
        let fill = self.consumer.slots() / BUS_CHANNELS;
        self.stats.fill_frames.store(fill as u64, Relaxed);
        if fill > self.target_frames {
            if let Ok(chunk) = self
                .consumer
                .read_chunk((fill - self.target_frames) * BUS_CHANNELS)
            {
                chunk.commit_all();
            }
        }
        // Whatever was resampled before is stale now.
        self.out_pos = self.out_len;
    }

    /// Drops the oldest input beyond the target fill.
    fn trim_to_target(&mut self, fill: usize) {
        let excess = fill - self.target_frames;
        if let Ok(chunk) = self.consumer.read_chunk(excess * BUS_CHANNELS) {
            chunk.commit_all();
            self.stats.dropped_frames.fetch_add(excess as u64, Relaxed);
        }
    }

    fn silence(&mut self) {
        self.out_buf[..CHUNK_FRAMES * BUS_CHANNELS].fill(0.0);
        self.out_pos = 0;
        self.out_len = CHUNK_FRAMES;
    }

    fn next_chunk(&mut self) {
        let mut fill = self.consumer.slots() / BUS_CHANNELS;
        if fill > self.target_frames * BACKLOG_TARGETS {
            self.trim_to_target(fill);
            fill = self.target_frames;
            self.controller.reset();
        }
        self.stats.fill_frames.store(fill as u64, Relaxed);

        if !self.primed {
            if fill < self.target_frames {
                return self.silence();
            }
            self.primed = true;
            self.controller.reset();
        }

        let rel = self.controller.update(fill, self.chunk_dt_s);
        self.stats
            .correction_ppm
            .store(((rel - 1.0) * 1e6).round() as i32, Relaxed);
        // Cannot fail: |rel - 1| <= MAX_CORRECTION is within the configured range.
        let _ = self.resampler.set_resample_ratio_relative(rel, true);

        let needed = self.resampler.input_frames_next();
        if fill < needed {
            // Ran dry: play silence until the target fill is reached again.
            self.primed = false;
            self.stats.underruns.fetch_add(1, Relaxed);
            return self.silence();
        }

        let samples = needed * BUS_CHANNELS;
        // Never panic in the audio callback: silence is the fallback.
        let Ok(chunk) = self.consumer.read_chunk(samples) else {
            return self.silence();
        };
        let (a, b) = chunk.as_slices();
        self.in_buf[..a.len()].copy_from_slice(a);
        self.in_buf[a.len()..samples].copy_from_slice(b);
        chunk.commit_all();

        let Ok(input) = InterleavedSlice::new(&self.in_buf[..samples], BUS_CHANNELS, needed) else {
            return self.silence();
        };
        let out_frames = self.out_buf.len() / BUS_CHANNELS;
        let Ok(mut output) = InterleavedSlice::new_mut(&mut self.out_buf, BUS_CHANNELS, out_frames)
        else {
            return self.silence();
        };
        match self
            .resampler
            .process_into_buffer(&input, &mut output, None)
        {
            Ok((_, produced)) => {
                if produced == 0 {
                    self.silence();
                } else {
                    self.out_pos = 0;
                    self.out_len = produced;
                }
            }
            Err(_) => self.silence(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn test_lane() -> (Producer<f32>, Lane, Arc<LaneStats>) {
        let stats = Arc::new(LaneStats::default());
        let spec = LaneSpec {
            input_rate: RATE,
            output_rate: RATE,
            target_ms: 20,
            hq_drift: false,
            quality: ResamplerQuality::Standard,
        };
        let (producer, lane) = lane(spec, Arc::clone(&stats));
        (producer, lane, stats)
    }

    fn push_frames(producer: &mut Producer<f32>, frames: usize, value: f32) {
        for _ in 0..frames * BUS_CHANNELS {
            producer.push(value).unwrap();
        }
    }

    #[test]
    fn capacity_holds_at_least_half_a_second() {
        let (producer, _, _) = test_lane();
        assert!(producer.slots() >= RATE as usize / 2 * BUS_CHANNELS);
    }

    #[test]
    fn plays_silence_until_the_target_fill_is_reached() {
        let (mut producer, mut lane, stats) = test_lane();
        push_frames(&mut producer, 100, 0.5);
        let mut out = vec![0.0; 256 * BUS_CHANNELS];
        lane.render_add(&mut out, 1.0);
        assert!(out.iter().all(|&s| s == 0.0));
        // Waiting to fill up is not an underrun.
        assert_eq!(stats.underruns.load(Relaxed), 0);
    }

    #[test]
    fn passes_the_signal_once_primed() {
        let (mut producer, mut lane, _) = test_lane();
        // Below the backlog limit; the gain smoothing needs a few ms to settle.
        push_frames(&mut producer, 2_500, 0.5);
        let mut out = vec![0.0; 2_048 * BUS_CHANNELS];
        lane.render_add(&mut out, 1.0);
        let last = out[out.len() - 1];
        assert!((last - 0.5).abs() < 0.05, "last sample {last}");
    }

    #[test]
    fn counts_an_underrun_when_the_buffer_runs_dry() {
        let (mut producer, mut lane, stats) = test_lane();
        push_frames(&mut producer, 2_000, 0.5);
        let mut out = vec![0.0; 128 * BUS_CHANNELS];
        for _ in 0..40 {
            lane.render_add(&mut out, 1.0);
        }
        assert!(stats.underruns.load(Relaxed) > 0);
    }

    #[test]
    fn cuts_a_backlog_instead_of_playing_it_late() {
        let (mut producer, mut lane, stats) = test_lane();
        // Far beyond BACKLOG_TARGETS times the 960-frame target.
        push_frames(&mut producer, 8_000, 0.5);
        let mut out = vec![0.0; 128 * BUS_CHANNELS];
        lane.render_add(&mut out, 1.0);
        assert!(stats.dropped_frames.load(Relaxed) > 0);
        assert!(stats.fill_frames.load(Relaxed) <= 960);
    }

    #[test]
    fn a_muted_lane_adds_nothing_and_stays_trimmed() {
        let (mut producer, mut lane, stats) = test_lane();
        push_frames(&mut producer, 5_000, 0.5);
        let mut out = vec![0.0; 256 * BUS_CHANNELS];
        lane.render_add(&mut out, 0.0);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(stats.fill_frames.load(Relaxed) >= 960);
        assert!(lane.consumer.slots() / BUS_CHANNELS <= 960);
    }

    #[test]
    fn bit_perfect_direct_bypass_is_bit_identical() {
        let stats = Arc::new(LaneStats::default());
        stats.direct_bypass.store(true, Relaxed);
        let spec = LaneSpec {
            input_rate: 192_000,
            output_rate: 192_000,
            target_ms: 10,
            hq_drift: false,
            quality: ResamplerQuality::HqSinc,
        };
        let (mut producer, mut lane) = lane(spec, Arc::clone(&stats));
        let prime_frames = 1920; // 10 ms @ 192 kHz
        let mut expected = Vec::with_capacity(prime_frames * BUS_CHANNELS);
        for i in 0..prime_frames * BUS_CHANNELS {
            let v = ((i as f32 * 0.0137).sin()) * 0.75;
            expected.push(v);
            producer.push(v).unwrap();
        }
        let mut out = vec![0.0f32; 256 * BUS_CHANNELS];
        lane.render_add(&mut out, 1.0);
        assert_eq!(&out[..], &expected[..out.len()]);
        assert_eq!(stats.correction_ppm.load(Relaxed), 0);
    }

    #[test]
    fn fast_resampler_upsamples_48k_to_384k() {
        let spec = LaneSpec {
            input_rate: 48_000,
            output_rate: 384_000,
            target_ms: 10,
            hq_drift: false,
            quality: ResamplerQuality::Fast,
        };
        let mut rs = make_resampler(&spec);
        let need = rs.input_frames_next();
        let inb = vec![0.25f32; need * BUS_CHANNELS];
        let mut outb = vec![0.0f32; rs.output_frames_max() * BUS_CHANNELS];
        let input = InterleavedSlice::new(&inb, BUS_CHANNELS, need).unwrap();
        let frames = outb.len() / BUS_CHANNELS;
        let mut output = InterleavedSlice::new_mut(&mut outb, BUS_CHANNELS, frames).unwrap();
        let (_, produced) = rs.process_into_buffer(&input, &mut output, None).unwrap();
        assert!(produced > 0);
    }

    /// Gain and residual of a sine of `freq` Hz converted from `rin` to `rout`
    /// by the lane's resampler alone (no drift control).
    fn convert_sine(rin: f64, rout: f64, freq: f64, hq_drift: bool) -> (f64, f64) {
        let spec = LaneSpec {
            input_rate: rin as u32,
            output_rate: rout as u32,
            target_ms: 50,
            hq_drift,
            quality: ResamplerQuality::Standard,
        };
        let mut rs = make_resampler(&spec);
        let two_pi = 2.0 * std::f64::consts::PI;
        let (mut k, mut out_all) = (0usize, Vec::new());
        let mut outb = vec![0.0f32; rs.output_frames_max() * BUS_CHANNELS];
        for _ in 0..400 {
            let need = rs.input_frames_next();
            let mut inb = vec![0.0f32; need * BUS_CHANNELS];
            for (fr, f) in inb.chunks_exact_mut(BUS_CHANNELS).enumerate() {
                let v = (0.5 * (two_pi * freq * (k + fr) as f64 / rin).sin()) as f32;
                f.fill(v);
            }
            k += need;
            let input = InterleavedSlice::new(&inb, BUS_CHANNELS, need).unwrap();
            let frames = outb.len() / BUS_CHANNELS;
            let mut output = InterleavedSlice::new_mut(&mut outb, BUS_CHANNELS, frames).unwrap();
            let (_, produced) = rs.process_into_buffer(&input, &mut output, None).unwrap();
            out_all.extend(outb.chunks_exact(BUS_CHANNELS).take(produced).map(|f| f[0]));
        }
        // Fit the amplitude and phase of the output sine after the start-up;
        // what is left is distortion.
        let skip = 2_000;
        let w = two_pi * freq / rout;
        let (mut ss, mut cc, mut sc, mut ys, mut yc) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (n, y) in out_all.iter().enumerate().skip(skip) {
            let (s_, c_) = ((w * n as f64).sin(), (w * n as f64).cos());
            ss += s_ * s_;
            cc += c_ * c_;
            sc += s_ * c_;
            ys += *y as f64 * s_;
            yc += *y as f64 * c_;
        }
        let det = ss * cc - sc * sc;
        let (a, b) = ((ys * cc - yc * sc) / det, (yc * ss - ys * sc) / det);
        let (mut err, mut sig) = (0.0, 0.0);
        for (n, y) in out_all.iter().enumerate().skip(skip) {
            let fit = a * (w * n as f64).sin() + b * (w * n as f64).cos();
            err += (*y as f64 - fit).powi(2);
            sig += fit * fit;
        }
        (
            20.0 * ((a * a + b * b).sqrt() / 0.5).log10(),
            10.0 * (err / sig).log10(),
        )
    }

    #[test]
    fn rate_conversion_keeps_the_top_octave() {
        for (rin, rout) in [(44_100.0, 48_000.0), (48_000.0, 44_100.0)] {
            for freq in [1_000.0, 10_000.0, 18_000.0, 20_000.0] {
                let (gain_db, residual_db) = convert_sine(rin, rout, freq, false);
                assert!(
                    gain_db.abs() < 0.2,
                    "{rin}->{rout} at {freq} Hz: gain {gain_db:.2} dB"
                );
                assert!(
                    residual_db < -90.0,
                    "{rin}->{rout} at {freq} Hz: residual {residual_db:.1} dB"
                );
            }
        }
    }

    #[test]
    fn hq_drift_keeps_the_top_octave_flat() {
        for freq in [1_000.0, 10_000.0, 18_000.0, 20_000.0] {
            let (gain_db, residual_db) = convert_sine(48_000.0, 48_000.0, freq, true);
            assert!(
                gain_db.abs() < 0.2,
                "48k->48k hq_drift at {freq} Hz: gain {gain_db:.2} dB"
            );
            assert!(
                residual_db < -90.0,
                "48k->48k hq_drift at {freq} Hz: residual {residual_db:.1} dB"
            );
        }
    }
}
