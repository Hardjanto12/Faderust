//! Integrated audio recorder: captures stereo `f32` audio (output buses or
//! individual inputs for multitrack recording) to disk using a lock-free ring
//! buffer and a background writer thread.
//!
//! Supported formats: 32-bit float WAV, 24-bit PCM WAV, 16-bit PCM WAV,
//! 16-bit PCM AIFF, and 24-bit PCM AIFF.
//!
//! Calling [`Recorder::push_stereo`] from an audio callback never blocks or
//! allocates.

use std::fmt;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rtrb::{Producer, RingBuffer};

/// Ring buffer capacity in seconds of stereo audio.
const BUFFER_SECONDS: usize = 4;

/// Output file format for recordings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordFormat {
    /// 32-bit IEEE float stereo WAV (lossless, default).
    #[default]
    WavF32,
    /// 24-bit signed integer PCM stereo WAV.
    WavI24,
    /// 16-bit signed integer PCM stereo WAV.
    WavI16,
    /// 16-bit signed integer big-endian PCM stereo AIFF.
    AiffI16,
    /// 24-bit signed integer big-endian PCM stereo AIFF.
    AiffI24,
}

impl RecordFormat {
    pub const ALL: [RecordFormat; 5] = [
        Self::WavF32,
        Self::WavI24,
        Self::WavI16,
        Self::AiffI16,
        Self::AiffI24,
    ];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::WavF32 | Self::WavI24 | Self::WavI16 => "wav",
            Self::AiffI16 | Self::AiffI24 => "aiff",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::WavF32 => "WAV 32-bit Float",
            Self::WavI24 => "WAV 24-bit PCM",
            Self::WavI16 => "WAV 16-bit PCM",
            Self::AiffI16 => "AIFF 16-bit PCM",
            Self::AiffI24 => "AIFF 24-bit PCM",
        }
    }
}

/// Summary returned when a recording stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecorderStats {
    pub frames_written: u64,
    pub frames_dropped: u64,
    pub sample_rate: u32,
    pub format: RecordFormat,
}

#[derive(Debug)]
pub enum RecorderError {
    AlreadyRecording,
    NotRecording,
    Io(String),
}

impl fmt::Display for RecorderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRecording => f.write_str("recording is already in progress"),
            Self::NotRecording => f.write_str("no active recording"),
            Self::Io(e) => write!(f, "recorder I/O error: {e}"),
        }
    }
}

impl std::error::Error for RecorderError {}

struct Session {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Result<RecorderStats, String>>,
    sample_rate: u32,
    format: RecordFormat,
}

/// Minimal streaming big-endian stereo AIFF writer (16-bit or 24-bit PCM).
struct AiffWriter {
    out: BufWriter<File>,
    sample_rate: u32,
    bits: u16,
    frames: u64,
}

impl AiffWriter {
    fn create(path: &PathBuf, sample_rate: u32, bits: u16) -> Result<Self, RecorderError> {
        let file = File::create(path).map_err(|e| RecorderError::Io(e.to_string()))?;
        let mut out = BufWriter::new(file);
        // Reserve 54-byte FORM/COMM/SSND header; patched in `finalize`.
        out.write_all(&[0u8; 54])
            .map_err(|e| RecorderError::Io(e.to_string()))?;
        Ok(Self {
            out,
            sample_rate: sample_rate.max(1),
            bits,
            frames: 0,
        })
    }

    fn write_sample(&mut self, s: f32) -> Result<(), String> {
        let c = s.clamp(-1.0, 1.0);
        if self.bits == 24 {
            let v = (c * 8_388_607.0).round() as i32;
            let b = v.to_be_bytes();
            self.out
                .write_all(&b[1..4])
                .map_err(|e| e.to_string())
        } else {
            let v = (c * 32_767.0).round() as i16;
            self.out
                .write_all(&v.to_be_bytes())
                .map_err(|e| e.to_string())
        }
    }

    fn finalize(mut self) -> Result<(), String> {
        let bytes_per_sample = (self.bits / 8) as u64;
        let data_bytes = self.frames * 2 * bytes_per_sample;
        // AIFF chunks must be word-aligned (pad odd byte counts).
        let pad = (data_bytes & 1) as u8;
        if pad != 0 {
            self.out.write_all(&[0]).map_err(|e| e.to_string())?;
        }
        let ssnd_size = data_bytes.saturating_add(8).min(u32::MAX as u64) as u32;
        let form_size = (4 + 26 + 8 + ssnd_size as u64).min(u32::MAX as u64) as u32;
        let num_frames = self.frames.min(u32::MAX as u64) as u32;

        self.out
            .seek(SeekFrom::Start(0))
            .map_err(|e| e.to_string())?;
        let mut hdr = [0u8; 54];
        hdr[0..4].copy_from_slice(b"FORM");
        hdr[4..8].copy_from_slice(&form_size.to_be_bytes());
        hdr[8..12].copy_from_slice(b"AIFF");
        hdr[12..16].copy_from_slice(b"COMM");
        hdr[16..20].copy_from_slice(&18u32.to_be_bytes());
        hdr[20..22].copy_from_slice(&2u16.to_be_bytes()); // stereo
        hdr[22..26].copy_from_slice(&num_frames.to_be_bytes());
        hdr[26..28].copy_from_slice(&self.bits.to_be_bytes());
        hdr[28..38].copy_from_slice(&u32_to_f80_be(self.sample_rate));
        hdr[38..42].copy_from_slice(b"SSND");
        hdr[42..46].copy_from_slice(&ssnd_size.to_be_bytes());
        // offset = 0, block_size = 0 already zeroed
        self.out.write_all(&hdr).map_err(|e| e.to_string())?;
        self.out.flush().map_err(|e| e.to_string())
    }
}

/// Encodes a positive integer sample rate as IEEE 754 80-bit extended (big-endian).
fn u32_to_f80_be(rate: u32) -> [u8; 10] {
    let mut out = [0u8; 10];
    if rate == 0 {
        return out;
    }
    let lead = rate.leading_zeros();
    let exp = (16_383u16) + (31 - lead) as u16;
    let mantissa = (rate as u64) << (lead + 32);
    out[0..2].copy_from_slice(&exp.to_be_bytes());
    out[2..10].copy_from_slice(&mantissa.to_be_bytes());
    out
}

enum AudioWriter {
    Wav {
        writer: hound::WavWriter<BufWriter<File>>,
        format: RecordFormat,
    },
    Aiff(AiffWriter),
}

impl AudioWriter {
    fn create(
        path: &PathBuf,
        sample_rate: u32,
        format: RecordFormat,
    ) -> Result<Self, RecorderError> {
        let rate = sample_rate.max(1);
        match format {
            RecordFormat::WavF32 | RecordFormat::WavI24 | RecordFormat::WavI16 => {
                let (bits_per_sample, sample_format) = match format {
                    RecordFormat::WavF32 => (32, hound::SampleFormat::Float),
                    RecordFormat::WavI24 => (24, hound::SampleFormat::Int),
                    _ => (16, hound::SampleFormat::Int),
                };
                let spec = hound::WavSpec {
                    channels: 2,
                    sample_rate: rate,
                    bits_per_sample,
                    sample_format,
                };
                let file = File::create(path).map_err(|e| RecorderError::Io(e.to_string()))?;
                let writer = hound::WavWriter::new(BufWriter::new(file), spec)
                    .map_err(|e| RecorderError::Io(e.to_string()))?;
                Ok(Self::Wav { writer, format })
            }
            RecordFormat::AiffI16 => Ok(Self::Aiff(AiffWriter::create(path, rate, 16)?)),
            RecordFormat::AiffI24 => Ok(Self::Aiff(AiffWriter::create(path, rate, 24)?)),
        }
    }

    fn write_pair(&mut self, l: f32, r: f32) -> Result<(), String> {
        match self {
            Self::Wav { writer, format } => match format {
                RecordFormat::WavF32 => writer
                    .write_sample(l)
                    .and_then(|()| writer.write_sample(r))
                    .map_err(|e| e.to_string()),
                RecordFormat::WavI24 => {
                    let ql = (l.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    let qr = (r.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    writer
                        .write_sample(ql)
                        .and_then(|()| writer.write_sample(qr))
                        .map_err(|e| e.to_string())
                }
                _ => {
                    let ql = (l.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    let qr = (r.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    writer
                        .write_sample(ql)
                        .and_then(|()| writer.write_sample(qr))
                        .map_err(|e| e.to_string())
                }
            },
            Self::Aiff(aiff) => {
                aiff.write_sample(l)?;
                aiff.write_sample(r)?;
                aiff.frames += 1;
                Ok(())
            }
        }
    }

    fn finalize(self) -> Result<(), String> {
        match self {
            Self::Wav { writer, .. } => writer.finalize().map_err(|e| e.to_string()),
            Self::Aiff(aiff) => aiff.finalize(),
        }
    }
}

/// Shared handle to the recorder. Cloning is cheap (`Arc` inside).
#[derive(Clone, Default)]
pub struct Recorder {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    /// Set while recording; read on the audio thread via `try_lock` so the
    /// callback never blocks.
    producer: Mutex<Option<Producer<f32>>>,
    session: Mutex<Option<Session>>,
    recording: AtomicBool,
    frames_written: AtomicU64,
    frames_dropped: AtomicU64,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_recording(&self) -> bool {
        self.inner.recording.load(Ordering::Acquire)
    }

    pub fn frames_written(&self) -> u64 {
        self.inner.frames_written.load(Ordering::Relaxed)
    }

    pub fn frames_dropped(&self) -> u64 {
        self.inner.frames_dropped.load(Ordering::Relaxed)
    }

    /// Starts recording interleaved stereo samples to `path` (32-bit float WAV).
    pub fn start(&self, path: PathBuf, sample_rate: u32) -> Result<(), RecorderError> {
        self.start_with_format(path, sample_rate, RecordFormat::WavF32)
    }

    /// Starts recording interleaved stereo samples to `path` using `format`.
    pub fn start_with_format(
        &self,
        path: PathBuf,
        sample_rate: u32,
        format: RecordFormat,
    ) -> Result<(), RecorderError> {
        let mut session = self.inner.session.lock().unwrap();
        if session.is_some() {
            return Err(RecorderError::AlreadyRecording);
        }
        let mut writer = AudioWriter::create(&path, sample_rate, format)?;

        let cap = (sample_rate.max(1) as usize) * 2 * BUFFER_SECONDS;
        let (tx, mut rx) = RingBuffer::new(cap);
        self.inner.frames_written.store(0, Ordering::Relaxed);
        self.inner.frames_dropped.store(0, Ordering::Relaxed);
        *self.inner.producer.lock().unwrap() = Some(tx);

        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let inner = Arc::clone(&self.inner);

        let thread = thread::Builder::new()
            .name("faderust-recorder".into())
            .spawn(move || {
                let mut written = 0u64;
                loop {
                    let mut got_any = false;
                    while let Ok(sample_l) = rx.pop() {
                        got_any = true;
                        let sample_r = rx.pop().unwrap_or(0.0);
                        writer.write_pair(sample_l, sample_r)?;
                        written += 1;
                        if written & 0x3ff == 0 {
                            inner.frames_written.store(written, Ordering::Relaxed);
                        }
                    }
                    inner.frames_written.store(written, Ordering::Relaxed);
                    if stop_flag.load(Ordering::Acquire) && rx.is_empty() {
                        break;
                    }
                    if !got_any {
                        thread::sleep(Duration::from_millis(5));
                    }
                }
                writer.finalize()?;
                Ok(RecorderStats {
                    frames_written: written,
                    frames_dropped: inner.frames_dropped.load(Ordering::Relaxed),
                    sample_rate,
                    format,
                })
            })
            .map_err(|e| RecorderError::Io(e.to_string()))?;

        self.inner.recording.store(true, Ordering::Release);
        *session = Some(Session {
            stop,
            thread,
            sample_rate,
            format,
        });
        Ok(())
    }

    /// Stops recording, flushes remaining samples and finalizes the file header.
    pub fn stop(&self) -> Result<RecorderStats, RecorderError> {
        let session = self
            .inner
            .session
            .lock()
            .unwrap()
            .take()
            .ok_or(RecorderError::NotRecording)?;
        self.inner.recording.store(false, Ordering::Release);
        // Drop the producer before signaling stop so no more samples arrive.
        let _ = self.inner.producer.lock().unwrap().take();
        session.stop.store(true, Ordering::Release);
        match session.thread.join() {
            Ok(Ok(stats)) => Ok(RecorderStats {
                sample_rate: session.sample_rate,
                format: session.format,
                ..stats
            }),
            Ok(Err(e)) => Err(RecorderError::Io(e)),
            Err(_) => Err(RecorderError::Io("recorder thread panicked".into())),
        }
    }

    /// Real-time-safe tap for an audio callback: pushes interleaved stereo
    /// frames if recording is active, otherwise returns immediately.
    #[inline]
    pub fn push_stereo(&self, frames: &[f32]) {
        if !self.inner.recording.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut guard) = self.inner.producer.try_lock() else {
            return;
        };
        let Some(tx) = guard.as_mut() else {
            return;
        };
        let pair_count = frames.len() / 2;
        let writable_pairs = (tx.slots() / 2).min(pair_count);
        if writable_pairs < pair_count {
            self.inner
                .frames_dropped
                .fetch_add((pair_count - writable_pairs) as u64, Ordering::Relaxed);
        }
        let n = writable_pairs * 2;
        if let Ok(mut chunk) = tx.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            let (first, rest) = frames[..n].split_at(a.len());
            a.copy_from_slice(first);
            b.copy_from_slice(rest);
            chunk.commit_all();
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn records_and_finalizes_valid_wav() {
        let dir = std::env::temp_dir().join(format!(
            "faderust_rec_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.wav");

        let rec = Recorder::new();
        assert!(!rec.is_recording());
        rec.start(path.clone(), 48_000).unwrap();
        assert!(rec.is_recording());

        let frames = 4800usize;
        let mut buf = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.5 * (2.0 * PI * 440.0 * i as f32 / 48_000.0).sin();
            buf.push(s);
            buf.push(-s);
        }
        for block in buf.chunks(256) {
            rec.push_stereo(block);
        }

        let stats = rec.stop().unwrap();
        assert!(!rec.is_recording());
        assert_eq!(stats.frames_written, frames as u64);
        assert_eq!(stats.frames_dropped, 0);

        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().channels, 2);
        assert_eq!(reader.spec().sample_rate, 48_000);
        let samples: Vec<f32> = reader.into_samples::<f32>().map(Result::unwrap).collect();
        assert_eq!(samples.len(), frames * 2);
        assert!((samples[0] - buf[0]).abs() < 1e-6);
        assert!((samples[1] - buf[1]).abs() < 1e-6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn push_when_idle_is_noop() {
        let rec = Recorder::new();
        rec.push_stereo(&[0.5, -0.5, 0.25, -0.25]);
        assert_eq!(rec.frames_written(), 0);
        assert!(rec.stop().is_err());
    }

    #[test]
    fn records_wav_pcm_and_aiff_formats() {
        let dir = std::env::temp_dir().join(format!(
            "faderust_rec_fmt_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let frames = 2400usize;
        let mut buf = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.4 * (2.0 * PI * 440.0 * i as f32 / 48_000.0).sin();
            buf.push(s);
            buf.push(-s);
        }

        // 16-bit & 24-bit PCM WAV
        for (fmt, bits) in [(RecordFormat::WavI16, 16u16), (RecordFormat::WavI24, 24u16)] {
            let path = dir.join(format!("test_{bits}.wav"));
            let rec = Recorder::new();
            rec.start_with_format(path.clone(), 48_000, fmt).unwrap();
            rec.push_stereo(&buf);
            let stats = rec.stop().unwrap();
            assert_eq!(stats.format, fmt);
            assert_eq!(stats.frames_written, frames as u64);
            let reader = hound::WavReader::open(&path).unwrap();
            assert_eq!(reader.spec().bits_per_sample, bits);
            assert_eq!(reader.spec().sample_format, hound::SampleFormat::Int);
        }

        // 16-bit & 24-bit PCM AIFF
        for (fmt, bits, bps) in [
            (RecordFormat::AiffI16, 16u16, 2usize),
            (RecordFormat::AiffI24, 24u16, 3usize),
        ] {
            let path = dir.join(format!("test_{bits}.aiff"));
            let rec = Recorder::new();
            rec.start_with_format(path.clone(), 48_000, fmt).unwrap();
            rec.push_stereo(&buf);
            let stats = rec.stop().unwrap();
            assert_eq!(stats.format, fmt);
            assert_eq!(stats.frames_written, frames as u64);
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(&bytes[0..4], b"FORM");
            assert_eq!(&bytes[8..12], b"AIFF");
            assert_eq!(&bytes[12..16], b"COMM");
            assert_eq!(u16::from_be_bytes([bytes[20], bytes[21]]), 2);
            assert_eq!(
                u32::from_be_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]),
                frames as u32
            );
            assert_eq!(u16::from_be_bytes([bytes[26], bytes[27]]), bits);
            assert_eq!(&bytes[38..42], b"SSND");
            assert_eq!(bytes.len(), 54 + frames * 2 * bps);
        }

        // Verify IEEE 754 80-bit extended encoding for 48 kHz
        let f80 = u32_to_f80_be(48_000);
        assert_eq!(f80, [0x40, 0x0E, 0xBB, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
