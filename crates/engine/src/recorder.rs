//! Integrated audio recorder: captures an output bus (stereo `f32`) to a WAV
//! file on disk using a lock-free ring buffer and a background writer thread.
//!
//! Calling [`Recorder::push_stereo`] from an audio callback never blocks or
//! allocates.

use std::fmt;
use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rtrb::{Producer, RingBuffer};

/// Ring buffer capacity in seconds of stereo audio.
const BUFFER_SECONDS: usize = 4;

/// Summary returned when a recording stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecorderStats {
    pub frames_written: u64,
    pub frames_dropped: u64,
    pub sample_rate: u32,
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
        let mut session = self.inner.session.lock().unwrap();
        if session.is_some() {
            return Err(RecorderError::AlreadyRecording);
        }
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: sample_rate.max(1),
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let file = File::create(&path).map_err(|e| RecorderError::Io(e.to_string()))?;
        let mut writer = hound::WavWriter::new(BufWriter::new(file), spec)
            .map_err(|e| RecorderError::Io(e.to_string()))?;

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
                        writer
                            .write_sample(sample_l)
                            .and_then(|()| writer.write_sample(sample_r))
                            .map_err(|e| e.to_string())?;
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
                writer.finalize().map_err(|e| e.to_string())?;
                Ok(RecorderStats {
                    frames_written: written,
                    frames_dropped: inner.frames_dropped.load(Ordering::Relaxed),
                    sample_rate,
                })
            })
            .map_err(|e| RecorderError::Io(e.to_string()))?;

        self.inner.recording.store(true, Ordering::Release);
        *session = Some(Session {
            stop,
            thread,
            sample_rate,
        });
        Ok(())
    }

    /// Stops recording, flushes remaining samples and finalizes the WAV header.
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
}
