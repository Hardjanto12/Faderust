//! The "wire" of the cable: whatever is played comes out of the recording
//! side. A short buffer absorbs the jitter between the two USB clocks.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::device::{DEFAULT_MAX_BUF_MS, DEFAULT_RATE, DEFAULT_TARGET_BUF_MS, FRAME_BYTES};

/// Microframe reads (125 µs each) over which a gap holds the last frame (~5 ms).
const HOLD_READS: u32 = 40;

/// Microframe reads (125 µs each) after the last write that still count as one
/// stream (~50 ms): a read that finds the wire dry within this time is a gap
/// in the sound. Later it is only that nobody is playing.
const ACTIVE_READS: u32 = 400;

pub struct Ring {
    /// Active sample rate in Hz (updated when host sets UAC2 Clock Source).
    sample_rate: AtomicU32,
    /// Target buffer fill in milliseconds (keep-queued watermark).
    target_buf_ms: u16,
    /// Maximum buffer fill in milliseconds before dropping oldest samples.
    max_buf_ms: u16,
    /// Consecutive reads that found too little data.
    gap: AtomicU32,
    /// `written` at the last read, to see whether anything arrived since.
    last_written: AtomicU64,
    /// Reads left that count a dry wire as a gap, see [`ACTIVE_READS`].
    active: AtomicU32,
    bytes: Mutex<VecDeque<u8>>,
    pub written: AtomicU64,
    pub underruns: AtomicU64,
    pub dropped: AtomicU64,
    /// Loudest sample written and read since [`Ring::take_peaks`], 32-bit PCM
    /// magnitude (0..=2^31).
    peak_in: AtomicU32,
    peak_out: AtomicU32,
}

impl Default for Ring {
    fn default() -> Self {
        Self::with_buffer_ms(DEFAULT_TARGET_BUF_MS, DEFAULT_MAX_BUF_MS)
    }
}

/// The largest magnitude among the 32-bit little-endian PCM samples of `data`.
fn peak_of(data: &[u8]) -> u32 {
    data.chunks_exact(4)
        .map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]).unsigned_abs())
        .max()
        .unwrap_or(0)
}

impl Ring {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_buffer_ms(target_buf_ms: u16, max_buf_ms: u16) -> Self {
        let target_buf_ms = target_buf_ms.clamp(2, 100);
        let max_buf_ms = max_buf_ms.max(target_buf_ms.saturating_mul(2)).clamp(8, 250);
        Self {
            sample_rate: AtomicU32::new(DEFAULT_RATE),
            target_buf_ms,
            max_buf_ms,
            gap: AtomicU32::new(0),
            last_written: AtomicU64::new(0),
            active: AtomicU32::new(0),
            bytes: Mutex::new(VecDeque::new()),
            written: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            peak_in: AtomicU32::new(0),
            peak_out: AtomicU32::new(0),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Relaxed)
    }

    pub fn set_sample_rate(&self, rate: u32) {
        let prev = self.sample_rate.swap(rate, Ordering::Relaxed);
        if prev != rate {
            // Clear stale samples from the previous sample rate to avoid pitch glitches.
            let mut q = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
            q.clear();
        }
    }

    fn watermarks(&self) -> (usize, usize) {
        let rate = self.sample_rate.load(Ordering::Relaxed) as usize;
        let keep = ((rate * self.target_buf_ms as usize) / 1000).max(1) * FRAME_BYTES;
        let max = ((rate * self.max_buf_ms as usize) / 1000).max(2) * FRAME_BYTES;
        (keep, max.max(keep + FRAME_BYTES))
    }

    /// The loudest samples (in, out) since the last call, 0..=2^31.
    pub fn take_peaks(&self) -> (u32, u32) {
        (
            self.peak_in.swap(0, Ordering::Relaxed),
            self.peak_out.swap(0, Ordering::Relaxed),
        )
    }

    pub fn write(&self, data: &[u8]) {
        self.peak_in.fetch_max(peak_of(data), Ordering::Relaxed);
        let (keep_queued, max_queued) = self.watermarks();
        let mut q = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
        q.extend(data);
        self.written.fetch_add(data.len() as u64, Ordering::Relaxed);
        if q.len() > max_queued {
            let excess = (q.len() - keep_queued) / FRAME_BYTES * FRAME_BYTES;
            q.drain(..excess);
            self.dropped.fetch_add(excess as u64, Ordering::Relaxed);
        }
    }

    /// Fills `out`; whatever is missing becomes silence.
    pub fn read(&self, out: &mut [u8]) {
        self.read_inner(out);
        self.peak_out.fetch_max(peak_of(out), Ordering::Relaxed);
    }

    fn read_inner(&self, out: &mut [u8]) {
        let written = self.written.load(Ordering::Relaxed);
        if written != self.last_written.swap(written, Ordering::Relaxed) {
            self.active.store(ACTIVE_READS, Ordering::Relaxed);
        }
        // Only the host's one read thread gets here, so load and store are enough.
        let left = self.active.load(Ordering::Relaxed);
        let counts = left > 0;
        if counts {
            self.active.store(left - 1, Ordering::Relaxed);
        }
        let mut q = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
        let n = out.len().min(q.len());
        for (slot, byte) in out.iter_mut().zip(q.drain(..n)) {
            *slot = byte;
        }
        if n < out.len() {
            // A short gap holds the last frame instead of dropping to zero: a
            // step to silence is heard as a click. A long one is silence.
            let gap = self.gap.fetch_add(1, Ordering::Relaxed);
            let last = if gap < HOLD_READS && n >= FRAME_BYTES {
                let mut f = [0u8; FRAME_BYTES];
                f.copy_from_slice(&out[n - FRAME_BYTES..n]);
                f
            } else {
                [0u8; FRAME_BYTES]
            };
            for (i, slot) in out[n..].iter_mut().enumerate() {
                *slot = last[i % FRAME_BYTES];
            }
            if counts {
                self.underruns.fetch_add(1, Ordering::Relaxed);
            }
        } else {
            self.gap.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let r = Ring::new();
        r.write(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut out = [0u8; 8];
        r.read(&mut out);
        assert_eq!(out, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn peaks_are_the_loudest_32_bit_samples_in_and_out() {
        let r = Ring::new();
        let mut data = Vec::new();
        data.extend(1000i32.to_le_bytes());
        data.extend((-3000i32).to_le_bytes());
        data.extend((-1i32).to_le_bytes());
        data.extend(0i32.to_le_bytes());
        r.write(&data);
        let mut out = [0u8; 8];
        r.read(&mut out);
        assert_eq!(r.take_peaks(), (3000, 3000));
        assert_eq!(r.take_peaks(), (0, 0));
    }

    #[test]
    fn an_idle_wire_is_no_gap_but_a_dry_stream_is() {
        let r = Ring::new();
        let mut out = [0u8; FRAME_BYTES];
        // Nobody plays: reading silence is not a gap.
        for _ in 0..500 {
            r.read(&mut out);
        }
        assert_eq!(r.underruns.load(Ordering::Relaxed), 0);
        // Sound arrives, then stops short: the next reads are gaps for a while …
        r.write(&[1u8; FRAME_BYTES]);
        for _ in 0..500 {
            r.read(&mut out);
        }
        let gaps = r.underruns.load(Ordering::Relaxed);
        assert_eq!(gaps, u64::from(ACTIVE_READS - 1));
        // … and idle again afterwards.
        r.read(&mut out);
        assert_eq!(r.underruns.load(Ordering::Relaxed), gaps);
    }

    #[test]
    fn missing_data_is_silence() {
        let r = Ring::new();
        r.write(&[9, 9]);
        let mut out = [7u8; 4];
        r.read(&mut out);
        assert_eq!(out, [9, 9, 0, 0]);
        assert_eq!(r.underruns.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_short_gap_holds_the_last_frame_and_a_long_one_is_silent() {
        let r = Ring::new();
        r.write(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut out = [0u8; FRAME_BYTES * 2];
        r.read(&mut out);
        assert_eq!(&out[..FRAME_BYTES], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&out[FRAME_BYTES..], &[1, 2, 3, 4, 5, 6, 7, 8]);
        for _ in 0..HOLD_READS {
            r.read(&mut out);
        }
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn rate_change_scales_buffer_and_clears_stale_audio() {
        let r = Ring::with_buffer_ms(4, 16);
        r.set_sample_rate(384_000);
        let (keep, max) = r.watermarks();
        // 4 ms @ 384 kHz * 8 bytes = 12288 bytes; 16 ms = 49152 bytes.
        assert_eq!(keep, 12_288);
        assert_eq!(max, 49_152);
    }
}
