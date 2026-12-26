//! Device slots, hot-plug and the lanes between them.
//!
//! The configuration names one slot per wanted device. A slot is connected
//! whenever its device is present; [`Engine::maintain`] checks this and
//! (re)connects or removes single devices while all others keep playing.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::backend::{AudioBackend, BackendError, DeviceInfo, OutputMode, StreamFormat};
use crate::duck::{InputDuck, Levels};
use crate::fx::InputFx;
use crate::lane::{lane, LaneSpec, LaneStats, ResamplerQuality};
use crate::matrix::MixMatrix;
use crate::meter::PeakMeter;
use crate::node::{DuckLink, InputCommand, InputNode, NodeHandle, OutputCommand, OutputNode};
use crate::output_fx::OutputFx;
use crate::recorder::Recorder;

#[derive(Debug, Clone)]
pub struct InputConfig {
    /// Device id, or part of the device name (case-insensitive).
    pub device: String,
    /// Per-lane resampler quality profile (Fast for Game, HqSinc for Music, etc.).
    pub resampler_quality: ResamplerQuality,
    /// Enables Smart Direct / Auto-Rate bit-perfect passthrough when routed solo
    /// to a WASAPI Exclusive output.
    pub direct_mode: bool,
}

#[derive(Debug, Clone)]
pub struct OutputConfig {
    /// Device id, or part of the device name (case-insensitive).
    pub device: String,
    /// Buffer each input keeps for this output. Bluetooth needs more than USB.
    pub buffer_ms: u32,
    /// Close the device after this long without signal for it, and open it
    /// again when signal returns. Lets Bluetooth headphones switch to
    /// another device (multipoint) while Faderust has nothing to play.
    pub release_after: Option<Duration>,
    /// Try opening the output in WASAPI Exclusive mode (falls back to Shared
    /// Mode temporarily if Exclusive cannot be opened).
    pub exclusive: bool,
}

/// A reopened output plays nothing for this long, and then the sound it
/// collected: a Bluetooth headset drops what it gets while it wakes up.
/// Below this peak (−60 dBFS) an input counts as silent.
const SILENCE: f32 = 0.001;
/// An input heard this recently still counts as playing.
const SIGNAL_HOLD: Duration = Duration::from_millis(1500);
/// How often [`Engine::maintain`] lists the devices while every slot is
/// connected. Failing streams are noticed at once without a listing; this
/// only catches devices that vanish silently.
/// An output is checked for a stall over windows of this length.
const STALL_WINDOW: Duration = Duration::from_secs(5);
/// More frames than this dropped within one window (about a second of audio)
/// means the output takes nothing: ordinary clock drift loses a few.
const STALL_FRAMES: u64 = 48_000;
const RECHECK_EVERY: Duration = Duration::from_secs(10);
/// A pause between two `maintain` calls longer than this counts as sleep.
const SLEEP_GAP: Duration = Duration::from_secs(10);
/// A released output whose reopening failed is tried again this often while
/// sound plays, without waiting for the slower `maintain`.
const REOPEN_EVERY: Duration = Duration::from_millis(150);
/// After this long of failed reopening, `maintain` takes over.
const REOPEN_FOR: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default)]
pub struct EngineConfig {
    pub inputs: Vec<InputConfig>,
    pub outputs: Vec<OutputConfig>,
    /// Use full 256-tap Sinc resampling even for same-rate drift correction.
    pub hq_drift: bool,
}

#[derive(Debug)]
pub enum EngineError {
    Backend(BackendError),
    NoDevices,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Backend(e) => write!(f, "audio backend: {e}"),
            EngineError::NoDevices => f.write_str("at least one input and one output are required"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<BackendError> for EngineError {
    fn from(e: BackendError) -> Self {
        EngineError::Backend(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Input,
    Output,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Direction::Input => "in",
            Direction::Output => "out",
        })
    }
}

/// What [`Engine::maintain`] changed.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    Connected {
        dir: Direction,
        slot: usize,
        device: DeviceInfo,
        format: StreamFormat,
    },
    Lost {
        dir: Direction,
        slot: usize,
        reason: LostReason,
    },
    /// An output closed after silence; it opens again with signal.
    Released { slot: usize },
    /// Exclusive mode failed to open, so the output temporarily fell back to Shared Mode.
    ExclusiveFallback { slot: usize, error: String },
    ConnectFailed {
        dir: Direction,
        slot: usize,
        error: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReason {
    /// The stream reported an error (unplugged, format change, ...).
    StreamError,
    /// The device is no longer listed.
    Removed,
    /// An output stopped taking audio without reporting an error (typically
    /// after sleep): the inputs kept dropping frames.
    Stalled,
}

impl fmt::Display for EngineEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineEvent::Connected {
                dir,
                slot,
                device,
                format,
            } => write!(
                f,
                "{dir}{slot} connected: {} ({} Hz, {} ch)",
                device.name, format.sample_rate, format.channels
            ),
            EngineEvent::Lost { dir, slot, reason } => {
                let why = match reason {
                    LostReason::StreamError => "stream error",
                    LostReason::Removed => "device removed",
                    LostReason::Stalled => "stalled, no audio taken",
                };
                write!(f, "{dir}{slot} lost ({why})")
            }
            EngineEvent::Released { slot } => write!(f, "out{slot} released (silent)"),
            EngineEvent::ExclusiveFallback { slot, error } => {
                write!(f, "out{slot} exclusive fallback to shared mode: {error}")
            }
            EngineEvent::ConnectFailed { dir, slot, error } => {
                write!(f, "{dir}{slot} could not connect: {error}")
            }
        }
    }
}

/// Public state of one device slot.
#[derive(Debug)]
pub struct SlotState {
    /// Device id or name pattern from the configuration.
    pub pattern: String,
    /// The connected device and its format, if any.
    pub device: Option<(DeviceInfo, StreamFormat)>,
    /// True when an output is currently running in Exclusive Mode.
    pub exclusive_active: bool,
    /// Active bit-perfect Direct sample rate (Hz) when Smart Direct is engaged.
    pub direct_active_rate: Option<u32>,
    pub meter: Arc<PeakMeter>,
    /// Stream errors since the engine started.
    pub stream_errors: Arc<AtomicU64>,
}

/// A connected device: its stream and the control end of its node.
struct Live<S, C> {
    stream: S,
    handle: NodeHandle<C>,
    failed: Arc<AtomicBool>,
}

impl<S, C> Live<S, C> {
    /// Stops the stream first, so its callback no longer runs, then frees
    /// whatever the node handed back.
    fn close(self) {
        drop(self.stream);
        let mut handle = self.handle;
        handle.collect_garbage();
    }
}

impl<B: AudioBackend> Engine<B> {
    /// Closes the streams one by one and tells `note` which one it is on, so
    /// a stream that never closes can be named. Dropping the engine does the
    /// same without the commentary.
    pub fn shutdown(mut self, note: &dyn Fn(&str)) {
        let slow = std::time::Duration::from_millis(200);
        for (i, slot) in self.live_in.iter_mut().enumerate() {
            if let Some(live) = slot.take() {
                note(&format!("closing in{i}"));
                let started = Instant::now();
                live.close();
                if started.elapsed() >= slow {
                    note(&format!(
                        "in{i} closed after {} ms",
                        started.elapsed().as_millis()
                    ));
                }
            }
        }
        for (i, slot) in self.live_out.iter_mut().enumerate() {
            if let Some(live) = slot.take() {
                note(&format!("closing out{i}"));
                let started = Instant::now();
                live.close();
                if started.elapsed() >= slow {
                    note(&format!(
                        "out{i} closed after {} ms",
                        started.elapsed().as_millis()
                    ));
                }
            }
        }
    }
}

/// The audio engine. Dropping it stops all streams.
///
/// Not `Send`: keep it on the thread that calls [`Engine::maintain`].
pub struct Engine<B: AudioBackend> {
    backend: B,
    config: EngineConfig,
    pub matrix: Arc<MixMatrix>,
    inputs: Vec<SlotState>,
    outputs: Vec<SlotState>,
    live_in: Vec<Option<Live<B::Stream, InputCommand>>>,
    live_out: Vec<Option<Live<B::Stream, OutputCommand>>>,
    /// `lanes[input][output]`, stable across reconnections.
    lanes: Vec<Vec<Arc<LaneStats>>>,
    /// Effect settings per input, stable across reconnections.
    fx: Vec<Arc<InputFx>>,
    /// Effect settings per output bus, stable across reconnections.
    out_fx: Vec<Arc<OutputFx>>,
    /// Optional stereo WAV recorder per output bus.
    recorders: Vec<Recorder>,
    in_recorders: Vec<Recorder>,
    /// Ducking settings per input, stable across reconnections.
    duck: Vec<Arc<InputDuck>>,
    /// Last callback peak of every input, read by the ducked ones.
    levels: Arc<Levels>,
    idle: Vec<Idle>,
    /// Per output: start of the current stall window and the frames dropped
    /// for it by then.
    stall: Vec<(Instant, u64)>,
    /// When each input last played above [`SILENCE`].
    heard: Vec<Option<Instant>>,
    /// When `maintain` last listed the devices.
    listed: Option<Instant>,
    /// When `release_silent` last ran, to notice a sleeping computer.
    last_release_check: Option<Instant>,
}

/// Silence tracking of one output, see [`OutputConfig::release_after`].
#[derive(Debug, Default)]
struct Idle {
    quiet_since: Option<Instant>,
    released: bool,
    /// The device to reopen, kept from before the release.
    device: Option<DeviceInfo>,
    /// Whether the connected device is worth releasing at all, see
    /// [`AudioBackend::releasable`].
    releasable: bool,
    /// Set after a failed reopening: when to try again, and since when.
    reopen: Option<(Instant, Instant)>,
    /// Released by hand: stays closed while the sound playing at the press
    /// goes on; once that is quiet, new sound opens it as usual.
    manual: bool,
}

/// Whether a slot has no working stream, so `maintain` must look for its
/// device.
fn needs_device<S, C>(live: &Option<Live<S, C>>) -> bool {
    live.as_ref().is_none_or(|l| l.failed.load(Relaxed))
}

fn slot(pattern: &str) -> SlotState {
    SlotState {
        pattern: pattern.to_string(),
        device: None,
        exclusive_active: false,
        direct_active_rate: None,
        meter: Arc::new(PeakMeter::new()),
        stream_errors: Arc::new(AtomicU64::new(0)),
    }
}

fn error_flag(state: &SlotState) -> (Arc<AtomicBool>, Box<dyn FnMut() + Send>) {
    let failed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&failed);
    let errors = Arc::clone(&state.stream_errors);
    let callback = Box::new(move || {
        flag.store(true, Relaxed);
        errors.fetch_add(1, Relaxed);
    });
    (failed, callback)
}

impl<B: AudioBackend> Engine<B> {
    /// Creates the engine with every slot disconnected. Call
    /// [`maintain`](Self::maintain) to connect the devices that are present.
    pub fn new(backend: B, config: EngineConfig) -> Result<Self, EngineError> {
        if config.inputs.is_empty() || config.outputs.is_empty() {
            return Err(EngineError::NoDevices);
        }
        let (n_in, n_out) = (config.inputs.len(), config.outputs.len());
        Ok(Self {
            backend,
            matrix: Arc::new(MixMatrix::new(n_in, n_out)),
            inputs: config.inputs.iter().map(|c| slot(&c.device)).collect(),
            outputs: config.outputs.iter().map(|c| slot(&c.device)).collect(),
            live_in: (0..n_in).map(|_| None).collect(),
            live_out: (0..n_out).map(|_| None).collect(),
            lanes: (0..n_in)
                .map(|_| (0..n_out).map(|_| Arc::default()).collect())
                .collect(),
            fx: (0..n_in).map(|_| Arc::default()).collect(),
            out_fx: (0..n_out).map(|_| Arc::default()).collect(),
            recorders: (0..n_out).map(|_| Recorder::new()).collect(),
            in_recorders: (0..n_in).map(|_| Recorder::new()).collect(),
            duck: (0..n_in).map(|_| Arc::default()).collect(),
            levels: Arc::new(Levels::new(n_in)),
            idle: (0..n_out).map(|_| Idle::default()).collect(),
            heard: vec![None; n_in],
            listed: None,
            stall: vec![(Instant::now(), 0); n_out],
            last_release_check: None,
            config,
        })
    }

    pub fn inputs(&self) -> &[SlotState] {
        &self.inputs
    }

    pub fn outputs(&self) -> &[SlotState] {
        &self.outputs
    }

    /// Effect settings of `input`; changes apply while it plays.
    pub fn input_fx(&self, input: usize) -> &Arc<InputFx> {
        &self.fx[input]
    }

    /// Effect settings of `output` (6-band EQ, limiter, sync delay).
    pub fn output_fx(&self, output: usize) -> &Arc<OutputFx> {
        &self.out_fx[output]
    }

    /// Stereo recorder tap attached to `output`.
    pub fn output_recorder(&self, output: usize) -> &Recorder {
        &self.recorders[output]
    }

    /// Stereo recorder tap attached to `input` (post-FX, for multitrack recording).
    pub fn input_recorder(&self, input: usize) -> &Recorder {
        &self.in_recorders[input]
    }

    /// Ducking settings of `input`; changes apply while it plays.
    pub fn input_duck(&self, input: usize) -> &Arc<InputDuck> {
        &self.duck[input]
    }

    /// Whether `output` is closed because nothing played for it.
    pub fn is_released(&self, output: usize) -> bool {
        self.idle[output].released
    }

    /// Statistics of the lane from `input` to `output`.
    pub fn lane_stats(&self, input: usize, output: usize) -> &Arc<LaneStats> {
        &self.lanes[input][output]
    }

    /// Removes lost devices and connects the ones that (re)appeared. Call it
    /// regularly, e.g. twice a second, and after device notifications.
    pub fn maintain(&mut self) -> Vec<EngineEvent> {
        self.maintain_at(Instant::now())
    }

    /// [`maintain`](Self::maintain) with the current time given, for tests.
    pub fn maintain_at(&mut self, now: Instant) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        for live in self.live_in.iter_mut().flatten() {
            live.handle.collect_garbage();
        }
        for live in self.live_out.iter_mut().flatten() {
            live.handle.collect_garbage();
        }

        self.release_silent(now, &mut events);

        // Listing devices is the expensive part: only when a slot waits for
        // its device, and now and then to catch silently vanished ones.
        let recheck = self
            .listed
            .is_none_or(|t| now.duration_since(t) >= RECHECK_EVERY);
        let want_out = recheck
            || (0..self.outputs.len())
                .any(|o| !self.idle[o].released && needs_device(&self.live_out[o]));
        let want_in = recheck || self.live_in.iter().any(needs_device);
        if recheck {
            self.listed = Some(now);
        }
        // A failed listing must not tear down devices that still work.
        let in_list = want_in.then(|| self.backend.input_devices().ok()).flatten();
        let out_list = want_out
            .then(|| self.backend.output_devices().ok())
            .flatten();

        for o in 0..self.outputs.len() {
            let stalled = self.output_stalled(o, now);
            let lost = self.lost(Direction::Output, o, out_list.as_deref());
            if let Some(reason) = lost.or(stalled.then_some(LostReason::Stalled)) {
                self.disconnect_output(o);
                events.push(EngineEvent::Lost {
                    dir: Direction::Output,
                    slot: o,
                    reason,
                });
            }
        }
        for i in 0..self.inputs.len() {
            if let Some(reason) = self.lost(Direction::Input, i, in_list.as_deref()) {
                self.disconnect_input(i);
                events.push(EngineEvent::Lost {
                    dir: Direction::Input,
                    slot: i,
                    reason,
                });
            }
        }

        // Outputs first, so a new input gets lanes to every output at once.
        if let Some(list) = &out_list {
            for o in 0..self.outputs.len() {
                if self.live_out[o].is_none() && !self.idle[o].released {
                    if let Some(device) = find_device(list, &self.outputs[o].pattern) {
                        events.extend(self.connect_output(o, device));
                    }
                }
            }
        }
        for i in 0..self.inputs.len() {
            if self.live_in[i].is_none() {
                let pattern = &self.inputs[i].pattern;
                if pattern.starts_with("group:") {
                    let device = DeviceInfo {
                        id: pattern.clone(),
                        name: pattern.clone(),
                    };
                    events.push(self.connect_input(i, device));
                } else if let Some(list) = &in_list {
                    if let Some(device) = find_device(list, pattern) {
                        events.push(self.connect_input(i, device));
                    }
                }
            }
        }
        self.block_loops();
        self.update_direct_mode(now, &mut events);
        events
    }

    /// Evaluates Smart Direct / Auto-Rate bit-perfect passthrough for every
    /// connected Exclusive output.
    ///
    /// When a `direct_mode` input is the sole active routed source into an
    /// Exclusive output, at unity gain (0 dB), with both InputFx and OutputFx
    /// neutral, Faderust automatically matches the DAC sample rate to the
    /// input's rate (if supported) and engages the zero-resampling bypass path.
    /// Whenever another routed input becomes active (or gain/FX change), it
    /// immediately falls back to Mix mode without interrupting playback.
    fn update_direct_mode(&mut self, now: Instant, events: &mut Vec<EngineEvent>) {
        self.listen(now);
        for o in 0..self.outputs.len() {
            let Some((out_dev, out_fmt)) = self.outputs[o].device.clone() else {
                self.outputs[o].direct_active_rate = None;
                continue;
            };
            if !self.outputs[o].exclusive_active || self.live_out[o].is_none() {
                for i in 0..self.inputs.len() {
                    self.lanes[i][o].direct_bypass.store(false, Relaxed);
                }
                self.outputs[o].direct_active_rate = None;
                continue;
            }

            let mut active_inputs = Vec::new();
            for i in 0..self.inputs.len() {
                let heard = self.heard[i]
                    .is_some_and(|t| now.duration_since(t) < SIGNAL_HOLD);
                if heard && self.matrix.effective_gain(i, o) > 0.0 {
                    active_inputs.push(i);
                }
            }

            let direct_candidate = if active_inputs.len() == 1 {
                let i = active_inputs[0];
                let unity = (self.matrix.effective_gain(i, o) - 1.0).abs() < 1e-4;
                let fx_clean = self.fx[i].is_neutral() && self.out_fx[o].is_neutral();
                if self.config.inputs[i].direct_mode && unity && fx_clean {
                    self.inputs[i]
                        .device
                        .as_ref()
                        .map(|(_, in_fmt)| (i, in_fmt.sample_rate))
                } else {
                    None
                }
            } else {
                None
            };

            if let Some((direct_i, in_rate)) = direct_candidate {
                let mut current_out_rate = out_fmt.sample_rate;
                if current_out_rate != in_rate {
                    let target_fmt = StreamFormat {
                        sample_rate: in_rate,
                        channels: out_fmt.channels,
                    };
                    if self.backend.supports_exclusive_rate(&out_dev.id, target_fmt) {
                        self.disconnect_output(o);
                        if let Ok(ev) = self.try_connect_output_with_rate(
                            o,
                            &out_dev,
                            OutputMode::Exclusive,
                            Some(in_rate),
                        ) {
                            events.push(ev);
                            current_out_rate = in_rate;
                        } else {
                            // Restore previous output stream cleanly on error.
                            events.extend(self.connect_output(o, out_dev));
                        }
                    }
                }
                let matched = current_out_rate == in_rate;
                for i in 0..self.inputs.len() {
                    self.lanes[i][o]
                        .direct_bypass
                        .store(matched && i == direct_i, Relaxed);
                }
                self.outputs[o].direct_active_rate = matched.then_some(in_rate);
            } else {
                for i in 0..self.inputs.len() {
                    self.lanes[i][o].direct_bypass.store(false, Relaxed);
                }
                self.outputs[o].direct_active_rate = None;
            }
        }
    }

    /// Silences every pair whose output feeds straight back into the input,
    /// e.g. "CABLE Input" to "CABLE Output": it would howl.
    fn block_loops(&self) {
        for (i, input) in self.inputs.iter().enumerate() {
            for (o, output) in self.outputs.iter().enumerate() {
                let looped = match (&input.device, &output.device) {
                    (Some((i_dev, _)), Some((o_dev, _))) => feeds_back(&o_dev.name, &i_dev.name),
                    _ => false,
                };
                self.matrix.set_blocked(i, o, looped);
            }
        }
    }

    /// Whether the pair is silenced because it would feed back.
    pub fn is_loop(&self, input: usize, output: usize) -> bool {
        self.matrix.is_blocked(input, output)
    }

    /// Notes which inputs play right now.
    fn listen(&mut self, now: Instant) {
        for (state, heard) in self.inputs.iter().zip(&mut self.heard) {
            if state.meter.take_activity() > SILENCE {
                *heard = Some(now);
            }
        }
    }

    /// Whether an input that plays reaches `output`.
    fn has_signal(&self, output: usize, now: Instant) -> bool {
        self.heard.iter().enumerate().any(|(i, heard)| {
            heard.is_some_and(|t| now.duration_since(t) < SIGNAL_HOLD)
                && self.matrix.effective_gain(i, output) > 0.0
        })
    }

    /// Closes outputs that had no signal for their `release_after` and marks
    /// released ones with signal again for reconnection.
    fn release_silent(&mut self, now: Instant, events: &mut Vec<EngineEvent>) {
        self.listen(now);
        // A long gap between two checks means the computer slept: the silence
        // measured before says nothing about the devices that wake up again.
        if self
            .last_release_check
            .is_some_and(|t| now.duration_since(t) > SLEEP_GAP)
        {
            for idle in &mut self.idle {
                idle.quiet_since = None;
            }
        }
        self.last_release_check = Some(now);
        for o in 0..self.outputs.len() {
            let Some(after) = self.config.outputs[o].release_after else {
                continue;
            };
            if self.idle[o].manual {
                continue;
            }
            if self.has_signal(o, now) {
                self.idle[o].quiet_since = None;
                self.idle[o].released = false;
                self.idle[o].reopen = None;
            } else if self.live_out[o].is_some() && self.idle[o].releasable {
                let since = *self.idle[o].quiet_since.get_or_insert(now);
                if now.duration_since(since) >= after {
                    let device = self.outputs[o].device.as_ref().map(|(d, _)| d.clone());
                    self.idle[o] = Idle {
                        quiet_since: None,
                        released: true,
                        device,
                        releasable: true,
                        reopen: None,
                        manual: false,
                    };
                    self.disconnect_output(o);
                    events.push(EngineEvent::Released { slot: o });
                }
            }
        }
    }

    /// Closes output `o` now, whatever is playing, for another device to use
    /// it (a Bluetooth headset switching to the phone). It stays closed while
    /// that sound goes on, and opens again with the next sound or
    /// [`reopen_now`](Self::reopen_now).
    pub fn release_now(&mut self, o: usize) -> Vec<EngineEvent> {
        if o >= self.outputs.len() || self.live_out[o].is_none() {
            return Vec::new();
        }
        let device = self.outputs[o].device.as_ref().map(|(d, _)| d.clone());
        let Some(device) = device else {
            return Vec::new();
        };
        self.idle[o] = Idle {
            quiet_since: None,
            released: true,
            device: Some(device),
            releasable: true,
            reopen: None,
            manual: true,
        };
        self.disconnect_output(o);
        vec![EngineEvent::Released { slot: o }]
    }

    /// Opens an output released by hand again.
    pub fn reopen_now(&mut self, o: usize) -> Vec<EngineEvent> {
        if o >= self.outputs.len() || !self.idle[o].released {
            return Vec::new();
        }
        self.idle[o].manual = false;
        let Some(device) = self.idle[o].device.clone() else {
            // Nothing remembered: the next maintain finds the device.
            self.idle[o].released = false;
            return Vec::new();
        };
        let out_events = self.connect_output(o, device);
        let failed = out_events
            .iter()
            .any(|e| matches!(e, EngineEvent::ConnectFailed { .. }));
        if failed {
            // Tried again by wake as soon as sound comes.
            let now = Instant::now();
            self.idle[o].reopen = Some((now, now));
        } else {
            self.idle[o].released = false;
            self.idle[o].device = None;
            self.idle[o].reopen = None;
        }
        out_events
    }

    /// Reopens released outputs as soon as signal for them returns. Cheap
    /// (no device listing): call it often, e.g. every 50 ms, so little of
    /// the returning sound is lost.
    pub fn wake(&mut self) -> Vec<EngineEvent> {
        self.wake_at(Instant::now())
    }

    /// [`wake`](Self::wake) with the current time given, for tests.
    pub fn wake_at(&mut self, now: Instant) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        if !self.idle.iter().any(|i| i.released) {
            return events;
        }
        self.listen(now);
        for o in 0..self.outputs.len() {
            if self.idle[o].released && self.idle[o].manual && !self.has_signal(o, now) {
                // The sound that was playing at the press has ended: from
                // here on, new sound opens the output again.
                self.idle[o].manual = false;
            }
            if !(self.idle[o].released && !self.idle[o].manual && self.has_signal(o, now)) {
                continue;
            }
            let (next, since) = self.idle[o].reopen.unwrap_or((now, now));
            if now < next {
                continue;
            }
            // Without a remembered device, maintain finds it.
            let Some(device) = self.idle[o].device.clone() else {
                self.idle[o].released = false;
                continue;
            };
            let out_events = self.connect_output(o, device);
            let failed = out_events
                .iter()
                .any(|e| matches!(e, EngineEvent::ConnectFailed { .. }));
            if failed && now.duration_since(since) < REOPEN_FOR {
                // A Bluetooth device often needs a moment: try again soon.
                self.idle[o].reopen = Some((now + REOPEN_EVERY, since));
            } else {
                self.idle[o].released = false;
                self.idle[o].device = None;
                self.idle[o].reopen = None;
            }
            events.extend(out_events);
        }
        if !events.is_empty() {
            self.block_loops();
        }
        events
    }

    /// Whether `output` dropped a second of audio or more over the last
    /// window: it is open but takes nothing.
    fn output_stalled(&mut self, o: usize, now: Instant) -> bool {
        let dropped: u64 = self
            .lanes
            .iter()
            .map(|row| row[o].dropped_frames.load(Relaxed))
            .sum();
        let (since, before) = self.stall[o];
        if self.live_out[o].is_none() {
            self.stall[o] = (now, dropped);
            return false;
        }
        if now.duration_since(since) < STALL_WINDOW {
            return false;
        }
        self.stall[o] = (now, dropped);
        // Scale stall threshold with actual sample rate (1 s of dropped frames)
        // so 192/384 kHz outputs do not false-trigger at 48_000 frames.
        let threshold = self.outputs[o]
            .device
            .as_ref()
            .map_or(STALL_FRAMES, |(_, fmt)| fmt.sample_rate as u64);
        dropped.saturating_sub(before) >= threshold
    }

    fn lost(
        &self,
        dir: Direction,
        index: usize,
        list: Option<&[DeviceInfo]>,
    ) -> Option<LostReason> {
        let (failed, state) = match dir {
            Direction::Input => (
                self.live_in[index].as_ref()?.failed.load(Relaxed),
                &self.inputs[index],
            ),
            Direction::Output => (
                self.live_out[index].as_ref()?.failed.load(Relaxed),
                &self.outputs[index],
            ),
        };
        if failed {
            return Some(LostReason::StreamError);
        }
        let (device, _) = state.device.as_ref()?;
        if device.id.starts_with("group:") || self.backend.reports_own_end(&device.id) {
            return None;
        }
        match list {
            Some(list) if !list.iter().any(|d| d.id == device.id) => Some(LostReason::Removed),
            _ => None,
        }
    }

    fn connect_output(&mut self, o: usize, device: DeviceInfo) -> Vec<EngineEvent> {
        let want_exclusive = self.config.outputs[o].exclusive;
        if want_exclusive {
            match self.try_connect_output(o, &device, OutputMode::Exclusive) {
                Ok(event) => return vec![event],
                Err(excl_err) => {
                    // Option A: auto-fallback temporarily to Shared Mode so audio stays alive.
                    return match self.try_connect_output(o, &device, OutputMode::Shared) {
                        Ok(connected) => vec![
                            EngineEvent::ExclusiveFallback {
                                slot: o,
                                error: excl_err.0,
                            },
                            connected,
                        ],
                        Err(shared_err) => vec![EngineEvent::ConnectFailed {
                            dir: Direction::Output,
                            slot: o,
                            error: format!(
                                "exclusive failed ({}); shared fallback failed ({})",
                                excl_err.0, shared_err.0
                            ),
                        }],
                    };
                }
            }
        }
        match self.try_connect_output(o, &device, OutputMode::Shared) {
            Ok(event) => vec![event],
            Err(e) => vec![EngineEvent::ConnectFailed {
                dir: Direction::Output,
                slot: o,
                error: e.0,
            }],
        }
    }

    fn try_connect_output(
        &mut self,
        o: usize,
        device: &DeviceInfo,
        mode: OutputMode,
    ) -> Result<EngineEvent, BackendError> {
        self.try_connect_output_with_rate(o, device, mode, None)
    }

    fn try_connect_output_with_rate(
        &mut self,
        o: usize,
        device: &DeviceInfo,
        mode: OutputMode,
        rate_override: Option<u32>,
    ) -> Result<EngineEvent, BackendError> {
        let mut format = match self.backend.output_format(&device.id, mode) {
            Ok(f) if f.sample_rate > 0 => f,
            Ok(_) => return Err(BackendError("invalid sample rate".into())),
            Err(e) => return Err(e),
        };
        if mode == OutputMode::Exclusive {
            if let Some(rate) = rate_override {
                format.sample_rate = rate;
            }
        }
        let buffer_ms = self.config.outputs[o].buffer_ms;
        let hq_drift = self.config.hq_drift;

        // One lane from every connected input.
        let mut lanes = Vec::with_capacity(self.inputs.len());
        let mut producers = Vec::new();
        for (i, state) in self.inputs.iter().enumerate() {
            match (&self.live_in[i], &state.device) {
                // A stream that just failed is about to be rebuilt: no lane to it.
                (Some(live), Some((_, in_format))) if !live.failed.load(Relaxed) => {
                    let spec = LaneSpec {
                        input_rate: in_format.sample_rate,
                        output_rate: format.sample_rate,
                        target_ms: buffer_ms,
                        hq_drift,
                        quality: self.config.inputs[i].resampler_quality,
                    };
                    let stats = Arc::clone(&self.lanes[i][o]);
                    let (producer, lane) = lane(spec, Arc::clone(&stats));
                    lanes.push(Some(Box::new(lane)));
                    producers.push((i, (producer, stats)));
                }
                _ => lanes.push(None),
            }
        }

        let state = &self.outputs[o];
        let (node, handle) =
            OutputNode::new(o, lanes, Arc::clone(&self.matrix), Arc::clone(&state.meter));
        let mut node = node
            .with_fx(Arc::clone(&self.out_fx[o]), format.sample_rate)
            .with_recorder(self.recorders[o].clone());
        let (flag, on_error) = error_flag(state);
        let channels = format.channels as usize;
        let stream = self.backend.open_output(
            &device.id,
            format,
            mode,
            Box::new(move |data| node.render(data, channels)),
            on_error,
        )?;

        for (i, lane_input) in producers {
            if let Some(live) = &mut self.live_in[i] {
                // A full queue means the input stalled; it will be rebuilt.
                let _ = live.handle.send(InputCommand::SetLane(o, Some(lane_input)));
            }
        }
        self.live_out[o] = Some(Live {
            stream,
            handle,
            failed: flag,
        });
        self.idle[o].releasable = self.backend.releasable(&device.id);
        self.outputs[o].device = Some((device.clone(), format));
        self.outputs[o].exclusive_active = mode == OutputMode::Exclusive;
        Ok(EngineEvent::Connected {
            dir: Direction::Output,
            slot: o,
            device: device.clone(),
            format,
        })
    }

    fn connect_input(&mut self, i: usize, device: DeviceInfo) -> EngineEvent {
        let failed = |error: BackendError| EngineEvent::ConnectFailed {
            dir: Direction::Input,
            slot: i,
            error: error.0,
        };
        let format = match self.backend.input_format(&device.id) {
            Ok(f) if f.sample_rate > 0 => f,
            Ok(_) => return failed(BackendError("invalid sample rate".into())),
            Err(e) => return failed(e),
        };

        // A new stream has new ring buffers: waiting lanes no longer fit.
        // One lane to every connected output.
        let mut producers = Vec::with_capacity(self.outputs.len());
        let mut lanes = Vec::new();
        for (o, state) in self.outputs.iter().enumerate() {
            match (&self.live_out[o], &state.device) {
                (Some(live), Some((_, out_format))) if !live.failed.load(Relaxed) => {
                    let stats = Arc::clone(&self.lanes[i][o]);
                    let (producer, lane) = lane(
                        LaneSpec {
                            input_rate: format.sample_rate,
                            output_rate: out_format.sample_rate,
                            target_ms: self.config.outputs[o].buffer_ms,
                            hq_drift: self.config.hq_drift,
                            quality: self.config.inputs[i].resampler_quality,
                        },
                        Arc::clone(&stats),
                    );
                    producers.push(Some((producer, stats)));
                    lanes.push((o, Box::new(lane)));
                }
                _ => producers.push(None),
            }
        }

        let state = &self.inputs[i];
        let (mut node, handle) = InputNode::new(
            producers,
            Arc::clone(&state.meter),
            Arc::clone(&self.fx[i]),
            format.sample_rate,
            DuckLink {
                index: i,
                duck: Arc::clone(&self.duck[i]),
                levels: Arc::clone(&self.levels),
                matrix: Arc::clone(&self.matrix),
            },
        );
        node = node.with_recorder(self.in_recorders[i].clone());
        let (flag, on_error) = error_flag(state);
        let channels = format.channels as usize;
        let stream = match self.backend.open_input(
            &device.id,
            format,
            Box::new(move |data| node.process(data, channels)),
            on_error,
        ) {
            Ok(s) => s,
            Err(e) => return failed(e),
        };

        for (o, lane) in lanes {
            if let Some(live) = &mut self.live_out[o] {
                let _ = live.handle.send(OutputCommand::SetLane(i, Some(lane)));
            }
        }
        self.live_in[i] = Some(Live {
            stream,
            handle,
            failed: flag,
        });
        self.inputs[i].device = Some((device.clone(), format));
        EngineEvent::Connected {
            dir: Direction::Input,
            slot: i,
            device,
            format,
        }
    }

    fn disconnect_output(&mut self, o: usize) {
        if let Some(live) = self.live_out[o].take() {
            live.close();
        }
        self.outputs[o].device = None;
        self.outputs[o].exclusive_active = false;
        // Silence measured before the loss says nothing about the device that
        // comes back (e.g. after sleep): it must not be released at once.
        self.idle[o].quiet_since = None;
        for live in self.live_in.iter_mut().flatten() {
            let _ = live.handle.send(InputCommand::SetLane(o, None));
        }
    }

    fn disconnect_input(&mut self, i: usize) {
        if let Some(live) = self.live_in[i].take() {
            live.close();
        }
        self.inputs[i].device = None;
        // A gone trigger must not keep other inputs down.
        self.levels.set(i, 0.0);
        for live in self.live_out.iter_mut().flatten() {
            let _ = live.handle.send(OutputCommand::SetLane(i, None));
        }
    }
}

/// Whether playing on `output` reaches the recording device `input`: the
/// two ends of one virtual cable: Faderust's own (named alike) and, as a
/// safety net, other cables named alike except for "Input"/"Output".
pub fn feeds_back(output: &str, input: &str) -> bool {
    // Faderust's USB cables: "Speakers (Faderust Cable 2)" / "Microphone (Faderust Cable 2)".
    if let Some(cable) = crate::apps::own_cable_tag(output) {
        return crate::apps::own_cable_tag(input).is_some_and(|c| c.eq_ignore_ascii_case(cable));
    }
    let output = output.to_lowercase();
    output.contains("input") && output.replace("input", "output") == input.to_lowercase()
}

/// Finds a device whose id equals `pattern` or whose name contains it
/// (case-insensitive).
pub fn find_device(devices: &[DeviceInfo], pattern: &str) -> Option<DeviceInfo> {
    if pattern.is_empty() {
        return None;
    }
    let needle = pattern.to_lowercase();
    devices
        .iter()
        .find(|d| d.id == pattern)
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.name.to_lowercase().contains(&needle))
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{ErrorCallback, InputCallback, OutputCallback};
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    #[derive(Default)]
    struct FakeState {
        inputs: Vec<(DeviceInfo, StreamFormat)>,
        outputs: Vec<(DeviceInfo, StreamFormat)>,
        in_streams: BTreeMap<String, (InputCallback, ErrorCallback, StreamFormat)>,
        out_streams: BTreeMap<String, (OutputCallback, ErrorCallback, StreamFormat)>,
        wired: Vec<String>,
        listings: u32,
        /// Ids whose streams refuse to open.
        broken: Vec<String>,
        /// Ids whose Exclusive Mode open fails (Shared fallback still works).
        exclusive_broken: Vec<String>,
        /// Makes device listings fail.
        listing_fails: bool,
    }

    /// Backend whose devices a test plugs in and out and whose callbacks it
    /// drives by hand.
    #[derive(Clone, Default)]
    struct FakeBackend(Rc<RefCell<FakeState>>);

    struct FakeStream {
        id: String,
        state: Rc<RefCell<FakeState>>,
    }

    impl Drop for FakeStream {
        fn drop(&mut self) {
            let mut s = self.state.borrow_mut();
            s.in_streams.remove(&self.id);
            s.out_streams.remove(&self.id);
        }
    }

    fn dev(id: &str, rate: u32, channels: u16) -> (DeviceInfo, StreamFormat) {
        (
            DeviceInfo {
                id: format!("{{{id}}}"),
                name: id.to_string(),
            },
            StreamFormat {
                sample_rate: rate,
                channels,
            },
        )
    }

    impl FakeBackend {
        fn plug_input(&self, id: &str, rate: u32, channels: u16) {
            self.0.borrow_mut().inputs.push(dev(id, rate, channels));
        }

        fn plug_output(&self, id: &str, rate: u32, channels: u16) {
            self.0.borrow_mut().outputs.push(dev(id, rate, channels));
        }

        /// Marks an output as wired: not worth releasing.
        fn wire(&self, id: &str) {
            self.0.borrow_mut().wired.push(format!("{{{id}}}"));
        }

        /// Removes the device without an error from its stream.
        fn vanish(&self, id: &str) {
            let id = format!("{{{id}}}");
            self.0.borrow_mut().outputs.retain(|(d, _)| d.id != id);
        }

        /// Makes opening the device's stream fail, or work again.
        fn break_device(&self, id: &str, broken: bool) {
            let id = format!("{{{id}}}");
            let mut s = self.0.borrow_mut();
            s.broken.retain(|b| *b != id);
            if broken {
                s.broken.push(id);
            }
        }

        fn fail_listing(&self, fails: bool) {
            self.0.borrow_mut().listing_fails = fails;
        }

        fn listings(&self) -> u32 {
            self.0.borrow().listings
        }

        /// Removes the device and makes its stream report an error.
        fn unplug(&self, id: &str) {
            let id = format!("{{{id}}}");
            let mut s = self.0.borrow_mut();
            s.inputs.retain(|(d, _)| d.id != id);
            s.outputs.retain(|(d, _)| d.id != id);
            if let Some((_, err, _)) = s.in_streams.get_mut(&id) {
                err();
            }
            if let Some((_, err, _)) = s.out_streams.get_mut(&id) {
                err();
            }
        }

        fn fail_stream(&self, id: &str) {
            let id = format!("{{{id}}}");
            let mut s = self.0.borrow_mut();
            if let Some((_, err, _)) = s.out_streams.get_mut(&id) {
                err();
            }
        }

        /// Like [`pump`](Self::pump), but only the inputs run: outputs that
        /// take nothing.
        fn pump_inputs(&self, ms: u32, level: impl Fn(&str) -> f32) {
            for _ in 0..ms / 10 {
                let mut s = self.0.borrow_mut();
                for (id, (cb, _, f)) in s.in_streams.iter_mut() {
                    let name = id.trim_matches(|c| c == '{' || c == '}');
                    let frames = f.sample_rate as usize / 100;
                    cb(&vec![level(name); frames * f.channels as usize]);
                }
            }
        }

        /// Runs every stream for `ms` in 10 ms periods. Every input
        /// delivers the constant `level(id)`. Returns the last block of
        /// each output by name.
        fn pump(&self, ms: u32, level: impl Fn(&str) -> f32) -> BTreeMap<String, Vec<f32>> {
            let mut last = BTreeMap::new();
            for _ in 0..ms / 10 {
                let mut s = self.0.borrow_mut();
                for (id, (cb, _, f)) in s.in_streams.iter_mut() {
                    let name = id.trim_matches(|c| c == '{' || c == '}');
                    let frames = f.sample_rate as usize / 100;
                    cb(&vec![level(name); frames * f.channels as usize]);
                }
                for (id, (cb, _, f)) in s.out_streams.iter_mut() {
                    let frames = f.sample_rate as usize / 100;
                    let mut buf = vec![0.0; frames * f.channels as usize];
                    cb(&mut buf);
                    last.insert(id.trim_matches(|c| c == '{' || c == '}').to_string(), buf);
                }
            }
            last
        }
    }

    fn find(list: &[(DeviceInfo, StreamFormat)], id: &str) -> Result<StreamFormat, BackendError> {
        list.iter()
            .find(|(d, _)| d.id == id)
            .map(|(_, f)| *f)
            .ok_or_else(|| BackendError(format!("{id} not found")))
    }

    impl AudioBackend for FakeBackend {
        type Stream = FakeStream;
        fn input_devices(&self) -> Result<Vec<DeviceInfo>, BackendError> {
            if self.0.borrow().listing_fails {
                return Err(BackendError("listing failed".into()));
            }
            Ok(self
                .0
                .borrow()
                .inputs
                .iter()
                .map(|(d, _)| d.clone())
                .collect())
        }
        fn output_devices(&self) -> Result<Vec<DeviceInfo>, BackendError> {
            self.0.borrow_mut().listings += 1;
            if self.0.borrow().listing_fails {
                return Err(BackendError("listing failed".into()));
            }
            Ok(self
                .0
                .borrow()
                .outputs
                .iter()
                .map(|(d, _)| d.clone())
                .collect())
        }
        fn default_input(&self) -> Option<DeviceInfo> {
            None
        }
        fn default_output(&self) -> Option<DeviceInfo> {
            None
        }
        fn input_format(&self, id: &str) -> Result<StreamFormat, BackendError> {
            find(&self.0.borrow().inputs, id)
        }
        fn output_format(&self, id: &str, _mode: OutputMode) -> Result<StreamFormat, BackendError> {
            find(&self.0.borrow().outputs, id)
        }
        fn open_input(
            &self,
            id: &str,
            format: StreamFormat,
            data: InputCallback,
            error: ErrorCallback,
        ) -> Result<FakeStream, BackendError> {
            if self.0.borrow().broken.iter().any(|b| b == id) {
                return Err(BackendError(format!("{id} busy")));
            }
            let mut s = self.0.borrow_mut();
            s.in_streams.insert(id.to_string(), (data, error, format));
            Ok(FakeStream {
                id: id.to_string(),
                state: Rc::clone(&self.0),
            })
        }
        fn open_output(
            &self,
            id: &str,
            format: StreamFormat,
            mode: OutputMode,
            data: OutputCallback,
            error: ErrorCallback,
        ) -> Result<FakeStream, BackendError> {
            if self.0.borrow().broken.iter().any(|b| b == id) {
                return Err(BackendError(format!("{id} busy")));
            }
            if mode == OutputMode::Exclusive
                && self.0.borrow().exclusive_broken.iter().any(|b| b == id)
            {
                return Err(BackendError(format!("{id} exclusive denied (-2004287474)")));
            }
            let mut s = self.0.borrow_mut();
            s.out_streams.insert(id.to_string(), (data, error, format));
            Ok(FakeStream {
                id: id.to_string(),
                state: Rc::clone(&self.0),
            })
        }
        fn releasable(&self, id: &str) -> bool {
            !self.0.borrow().wired.iter().any(|w| w == id)
        }
        fn reports_own_end(&self, id: &str) -> bool {
            id.starts_with("{app:")
        }
    }

    fn config(inputs: &[&str], outputs: &[(&str, u32)]) -> EngineConfig {
        EngineConfig {
            inputs: inputs
                .iter()
                .map(|d| InputConfig {
                    device: d.to_string(),
                    resampler_quality: ResamplerQuality::Standard,
                    direct_mode: false,
                })
                .collect(),
            outputs: outputs
                .iter()
                .map(|(d, ms)| OutputConfig {
                    device: d.to_string(),
                    buffer_ms: *ms,
                    release_after: None,
                    exclusive: false,
                })
                .collect(),
            hq_drift: false,
        }
    }

    fn level(name: &str) -> f32 {
        match name {
            "mic" => 0.2,
            "game" => 0.4,
            _ => 0.0,
        }
    }

    fn assert_level(block: &[f32], expected: f32, tol: f32) {
        assert!(
            block.iter().all(|v| (v - expected).abs() < tol),
            "expected {expected}, got {:?}",
            &block[..4.min(block.len())]
        );
    }

    fn connected(events: &[EngineEvent]) -> usize {
        events
            .iter()
            .filter(|e| matches!(e, EngineEvent::Connected { .. }))
            .count()
    }

    #[test]
    fn routes_two_inputs_to_two_outputs() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_input("game", 48_000, 2);
        b.plug_output("usb", 48_000, 2);
        b.plug_output("bt", 48_000, 2);
        let mut engine = Engine::new(
            b.clone(),
            config(&["mic", "game"], &[("usb", 20), ("bt", 60)]),
        )
        .unwrap();
        assert_eq!(connected(&engine.maintain()), 4);

        // Output 0 hears only the mic, output 1 hears both at -6 dB.
        engine.matrix.set_muted(1, 0, true);
        engine.matrix.set_gain_db(0, 1, -6.0);
        engine.matrix.set_gain_db(1, 1, -6.0);
        let out = b.pump(3000, level);
        assert_level(&out["usb"], 0.2, 1e-3);
        assert_level(&out["bt"], 0.6 * 0.501, 2e-3);
        assert!(engine.inputs()[1].meter.take()[0] > 0.39);
        for i in 0..2 {
            for o in 0..2 {
                assert_eq!(engine.lane_stats(i, o).underruns.load(Relaxed), 0);
            }
        }
    }

    #[test]
    fn game_ducks_while_mic_talks() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_input("game", 48_000, 2);
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(b.clone(), config(&["mic", "game"], &[("usb", 20)])).unwrap();
        assert_eq!(connected(&engine.maintain()), 3);
        engine.input_duck(1).set(crate::DuckSettings {
            trigger: Some(0),
            threshold_db: -30.0,
            amount_db: 12.0,
            attack_ms: 10.0,
            release_ms: 100.0,
        });
        // Mic at 0.2 (-14 dBFS) talks: game 0.4 drops by 12 dB.
        let out = b.pump(2000, level);
        let drop = 10f32.powf(-12.0 / 20.0);
        assert_level(&out["usb"], 0.2 + 0.4 * drop, 2e-3);
        // Muting the mic ends the ducking.
        engine.matrix.set_input_muted(0, true);
        let out = b.pump(2000, level);
        assert_level(&out["usb"], 0.4, 2e-3);
    }

    #[test]
    fn output_comes_and_goes_without_disturbing_others() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        b.plug_output("bt", 48_000, 2);
        let mut engine =
            Engine::new(b.clone(), config(&["mic"], &[("usb", 20), ("bt", 80)])).unwrap();
        engine.maintain();
        b.pump(2000, level);

        b.unplug("bt");
        let events = engine.maintain();
        assert_eq!(
            events,
            vec![EngineEvent::Lost {
                dir: Direction::Output,
                slot: 1,
                reason: LostReason::StreamError
            }]
        );
        assert!(engine.outputs()[1].device.is_none());
        let out = b.pump(2000, level);
        assert_level(&out["usb"], 0.2, 1e-3);
        assert!(!out.contains_key("bt"));
        assert_eq!(engine.lane_stats(0, 0).underruns.load(Relaxed), 0);

        // Back in hands-free mode at 16 kHz mono: rebuilt with the new format.
        b.plug_output("bt", 16_000, 1);
        assert_eq!(connected(&engine.maintain()), 1);
        let out = b.pump(3000, level);
        assert_level(&out["usb"], 0.2, 1e-3);
        assert_level(&out["bt"], 0.2, 1e-2);
        assert_eq!(engine.lane_stats(0, 0).underruns.load(Relaxed), 0);
        assert_eq!(
            engine.outputs()[1].device.as_ref().unwrap().1.sample_rate,
            16_000
        );
    }

    #[test]
    fn silent_output_is_released_and_comes_back_with_signal() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_input("game", 48_000, 2);
        b.plug_output("usb", 48_000, 2);
        b.plug_output("bt", 48_000, 2);
        let mut cfg = config(&["mic", "game"], &[("usb", 20), ("bt", 80)]);
        cfg.outputs[1].release_after = Some(Duration::from_secs(5));
        let mut engine = Engine::new(b.clone(), cfg).unwrap();
        // The mic goes only to usb, so bt hears nothing while the game is quiet.
        engine.matrix.set_muted(0, 1, true);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(connected(&engine.maintain_at(at(0))), 4);
        let quiet_game = |n: &str| if n == "game" { 0.0 } else { level(n) };

        b.pump(100, quiet_game);
        assert!(engine.maintain_at(at(1)).is_empty());
        b.pump(100, quiet_game);
        assert_eq!(
            engine.maintain_at(at(6)),
            vec![EngineEvent::Released { slot: 1 }]
        );
        assert!(engine.is_released(1));
        assert!(engine.outputs()[1].device.is_none());
        let out = b.pump(100, quiet_game);
        assert!(!out.contains_key("bt"));
        assert_level(&out["usb"], 0.2, 1e-3);
        assert!(engine.maintain_at(at(20)).is_empty());

        // Still quiet: waking finds nothing to do.
        b.pump(100, quiet_game);
        assert!(engine.wake_at(at(21)).is_empty());

        // The game plays again: bt opens at once and hears it.
        b.pump(100, level);
        assert_eq!(connected(&engine.wake_at(at(22))), 1);
        assert!(!engine.is_released(1));
        let out = b.pump(3000, level);
        assert_level(&out["bt"], 0.4, 1e-2);
        assert!(engine.maintain_at(at(25)).is_empty());

        // Quiet again, released again; maintain alone reopens it too.
        b.pump(100, quiet_game);
        engine.maintain_at(at(30));
        b.pump(100, quiet_game);
        assert_eq!(
            engine.maintain_at(at(36)),
            vec![EngineEvent::Released { slot: 1 }]
        );
        b.pump(100, level);
        assert_eq!(connected(&engine.maintain_at(at(40))), 1);
    }

    #[test]
    fn an_output_released_by_hand_opens_again_with_new_sound() {
        let b = FakeBackend::default();
        b.plug_input("game", 48_000, 2);
        b.plug_output("bt", 48_000, 2);
        let cfg = config(&["game"], &[("bt", 80)]);
        let mut engine = Engine::new(b.clone(), cfg).unwrap();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        engine.maintain_at(at(0));
        b.pump(100, level);

        // Sound is playing, and the output is released all the same.
        assert_eq!(
            engine.release_now(0),
            vec![EngineEvent::Released { slot: 0 }]
        );
        assert!(engine.is_released(0));
        assert!(engine.outputs()[0].device.is_none());
        // Sound goes on: nothing opens it again, neither wake nor maintain.
        b.pump(100, level);
        assert!(engine.wake_at(at(1_000)).is_empty());
        b.pump(100, level);
        assert!(engine.maintain_at(at(20_000)).is_empty());
        assert!(engine.is_released(0));

        // The sound ends; new sound opens the output again.
        let quiet = |_: &str| 0.0;
        b.pump(100, quiet);
        assert!(engine.wake_at(at(30_000)).is_empty());
        b.pump(100, quiet);
        assert!(engine.wake_at(at(40_000)).is_empty());
        b.pump(100, level);
        assert_eq!(connected(&engine.wake_at(at(40_100))), 1);
        assert!(!engine.is_released(0));
        let out = b.pump(2_500, level);
        assert_level(&out["bt"], 0.4, 1e-2);
    }

    #[test]
    fn failed_reopen_is_retried_quickly_by_wake() {
        let b = FakeBackend::default();
        b.plug_input("game", 48_000, 2);
        b.plug_output("bt", 48_000, 2);
        let mut cfg = config(&["game"], &[("bt", 80)]);
        cfg.outputs[0].release_after = Some(Duration::from_secs(5));
        let mut engine = Engine::new(b.clone(), cfg).unwrap();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let quiet = |_: &str| 0.0;
        engine.maintain_at(at(0));
        b.pump(100, quiet);
        engine.maintain_at(at(1_000));
        b.pump(100, quiet);
        assert_eq!(
            engine.maintain_at(at(7_000)),
            vec![EngineEvent::Released { slot: 0 }]
        );

        // Sound returns, but the device is not ready yet.
        b.break_device("bt", true);
        b.pump(100, level);
        let failed = |e: &[EngineEvent]| {
            e.iter()
                .filter(|e| matches!(e, EngineEvent::ConnectFailed { .. }))
                .count()
        };
        assert_eq!(failed(&engine.wake_at(at(8_000))), 1);
        assert!(engine.is_released(0));
        // Too early for another try, then the next one succeeds.
        assert!(engine.wake_at(at(8_050)).is_empty());
        b.break_device("bt", false);
        assert_eq!(connected(&engine.wake_at(at(8_200))), 1);
        assert!(!engine.is_released(0));
    }

    #[test]
    fn output_lost_while_quiet_is_not_released_right_after_reconnect() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("bt", 48_000, 2);
        let mut cfg = config(&["mic"], &[("bt", 80)]);
        cfg.outputs[0].release_after = Some(Duration::from_secs(5));
        let mut engine = Engine::new(b.clone(), cfg).unwrap();
        engine.matrix.set_muted(0, 0, true);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(connected(&engine.maintain_at(at(0))), 2);
        b.pump(100, level);
        engine.maintain_at(at(1));
        b.pump(100, level);
        engine.maintain_at(at(4));
        // The stream breaks (sleep); the device reconnects much later.
        b.fail_stream("bt");
        engine.maintain_at(at(600));
        b.pump(100, level);
        let events = engine.maintain_at(at(601));
        assert!(
            !events.contains(&EngineEvent::Released { slot: 0 }),
            "{events:?}"
        );
        assert!(!engine.is_released(0));
    }

    #[test]
    fn output_that_takes_nothing_is_reconnected() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(connected(&engine.maintain_at(at(0))), 2);

        // A healthy output keeps up: nothing is lost.
        b.pump(1000, level);
        assert!(engine.maintain_at(at(5)).is_empty());

        // The output stops (the computer slept) while the input goes on.
        b.pump_inputs(6000, level);
        let events = engine.maintain_at(at(11));
        assert!(
            events.contains(&EngineEvent::Lost {
                dir: Direction::Output,
                slot: 0,
                reason: LostReason::Stalled,
            }),
            "{events:?}"
        );
        assert_eq!(connected(&events), 1);
    }

    #[test]
    fn wired_output_stays_open_when_silent() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("speakers", 48_000, 2);
        b.wire("speakers");
        let mut cfg = config(&["mic"], &[("speakers", 20)]);
        cfg.outputs[0].release_after = Some(Duration::from_secs(5));
        let mut engine = Engine::new(b.clone(), cfg).unwrap();
        engine.matrix.set_muted(0, 0, true);
        let t0 = Instant::now();
        assert_eq!(connected(&engine.maintain_at(t0)), 2);
        b.pump(100, level);
        assert!(engine.maintain_at(t0 + Duration::from_secs(60)).is_empty());
        assert!(!engine.is_released(0));
        assert!(engine.outputs()[0].device.is_some());
    }

    #[test]
    fn silent_program_stays_until_its_recording_ends() {
        let b = FakeBackend::default();
        b.plug_input("app:brave.exe", 48_000, 2);
        b.plug_output("usb", 48_000, 2);
        let mut engine =
            Engine::new(b.clone(), config(&["app:brave.exe"], &[("usb", 20)])).unwrap();
        let t0 = Instant::now();
        assert_eq!(connected(&engine.maintain_at(t0)), 2);

        // Quiet programs drop out of the listing but keep recording.
        b.0.borrow_mut().inputs.clear();
        assert!(engine.maintain_at(t0 + Duration::from_secs(10)).is_empty());
        assert!(engine.inputs()[0].device.is_some());

        // The program quits: its recording reports it.
        b.unplug("app:brave.exe");
        assert_eq!(
            engine.maintain_at(t0 + Duration::from_secs(11)),
            vec![EngineEvent::Lost {
                dir: Direction::Input,
                slot: 0,
                reason: LostReason::StreamError
            }]
        );
    }

    #[test]
    fn lists_devices_only_when_needed() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        let mut engine =
            Engine::new(b.clone(), config(&["mic"], &["usb"].map(|o| (o, 20)))).unwrap();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(connected(&engine.maintain_at(at(0))), 2);
        assert_eq!(b.listings(), 1);
        for s in 1..10 {
            assert!(engine.maintain_at(at(s)).is_empty());
        }
        assert_eq!(b.listings(), 1);

        // A device that vanishes without a stream error turns up on the
        // next recheck; from then on maintain looks for it every time.
        b.vanish("usb");
        assert_eq!(
            engine.maintain_at(at(10)),
            vec![EngineEvent::Lost {
                dir: Direction::Output,
                slot: 0,
                reason: LostReason::Removed
            }]
        );
        engine.maintain_at(at(11));
        assert_eq!(b.listings(), 3);
        b.plug_output("usb", 48_000, 2);
        assert_eq!(connected(&engine.maintain_at(at(12))), 1);
    }

    #[test]
    fn cable_ends_feed_back() {
        assert!(feeds_back(
            "CABLE Input (VB-Audio Virtual Cable)",
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        assert!(feeds_back(
            "CABLE-A Input (VB-Audio Cable A)",
            "CABLE-A Output (VB-Audio Cable A)"
        ));
        assert!(feeds_back(
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)",
            "VoiceMeeter Output (VB-Audio VoiceMeeter VAIO)"
        ));
        assert!(!feeds_back(
            "CABLE-A Input (VB-Audio Cable A)",
            "CABLE-B Output (VB-Audio Cable B)"
        ));
        assert!(feeds_back(
            "Lautsprecher (Faderust Cable)",
            "Mikrofon (Faderust Cable)"
        ));
        assert!(feeds_back(
            "Speakers (Faderust Cable 2)",
            "Microphone (Faderust Cable 2)"
        ));
        assert!(!feeds_back(
            "Speakers (Faderust Cable 2)",
            "Microphone (Faderust Cable)"
        ));
        assert!(!feeds_back(
            "Lautsprecher (Faderust Cable)",
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        assert!(!feeds_back(
            "Lautsprecher (USB Audio)",
            "Mikrofon (USB Audio)"
        ));
        // Every "input" is swapped, not just the first.
        assert!(feeds_back(
            "Input Mixer (Cable Input)",
            "Output Mixer (Cable Output)"
        ));
    }

    #[test]
    fn loop_through_a_cable_stays_silent() {
        let b = FakeBackend::default();
        b.plug_input("CABLE Output", 48_000, 2);
        b.plug_input("mic", 48_000, 1);
        b.plug_output("CABLE Input", 48_000, 2);
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(
            b.clone(),
            config(
                &["CABLE Output", "mic"],
                &[("CABLE Input", 20), ("usb", 20)],
            ),
        )
        .unwrap();
        engine.maintain();
        assert!(engine.is_loop(0, 0));
        assert!(!engine.is_loop(0, 1) && !engine.is_loop(1, 0));
        let out = b.pump(3000, |n| if n == "CABLE Output" { 0.4 } else { level(n) });
        assert_level(&out["CABLE Input"], 0.2, 1e-3);
        assert_level(&out["usb"], 0.6, 2e-3);

        // Gone with the device: a fresh one with another name is no loop.
        b.unplug("CABLE Input");
        engine.maintain();
        assert!(!engine.is_loop(0, 0));
    }

    #[test]
    fn input_plugged_in_later() {
        let b = FakeBackend::default();
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();
        assert_eq!(connected(&engine.maintain()), 1);
        assert_level(&b.pump(500, level)["usb"], 0.0, 1e-6);

        b.plug_input("mic", 44_100, 1);
        assert_eq!(connected(&engine.maintain()), 1);
        assert_level(&b.pump(2000, level)["usb"], 0.2, 1e-2);

        b.unplug("mic");
        engine.maintain();
        b.pump(200, level);
        assert_level(&b.pump(100, level)["usb"], 0.0, 1e-3);
    }

    #[test]
    fn stream_error_reconnects_present_device() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();
        engine.maintain();
        b.pump(1000, level);

        b.fail_stream("usb");
        let events = engine.maintain();
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(matches!(
            events[0],
            EngineEvent::Lost {
                reason: LostReason::StreamError,
                ..
            }
        ));
        assert!(matches!(
            events[1],
            EngineEvent::Connected {
                dir: Direction::Output,
                ..
            }
        ));
        assert_level(&b.pump(1000, level)["usb"], 0.2, 1e-3);
        assert_eq!(engine.outputs()[0].stream_errors.load(Relaxed), 1);
    }

    #[test]
    fn busy_device_is_retried() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        b.break_device("usb", true);
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();

        let events = engine.maintain();
        assert!(
            events.iter().any(|e| matches!(
                e,
                EngineEvent::ConnectFailed {
                    dir: Direction::Output,
                    ..
                }
            )),
            "{events:?}"
        );
        assert!(engine.outputs()[0].device.is_none());
        // The input works regardless of the broken output.
        assert!(engine.inputs()[0].device.is_some());

        b.break_device("usb", false);
        let events = engine.maintain();
        assert_eq!(connected(&events), 1, "{events:?}");
        assert_level(&b.pump(1000, level)["usb"], 0.2, 1e-3);
    }

    #[test]
    fn failed_listing_keeps_working_devices() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();
        engine.maintain();
        b.pump(500, level);

        b.fail_listing(true);
        // Far enough ahead that the engine lists the devices again.
        let later = Instant::now() + RECHECK_EVERY * 2;
        assert!(engine.maintain_at(later).is_empty());
        assert!(engine.outputs()[0].device.is_some());
        assert_level(&b.pump(1000, level)["usb"], 0.2, 1e-3);
    }

    #[test]
    fn input_unplugged_and_back() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("usb", 48_000, 2);
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();
        engine.maintain();
        assert_level(&b.pump(1000, level)["usb"], 0.2, 1e-3);

        b.unplug("mic");
        let events = engine.maintain();
        assert!(matches!(
            events[..],
            [EngineEvent::Lost {
                dir: Direction::Input,
                ..
            }]
        ));
        // The output keeps running, silent.
        assert_level(&b.pump(500, level)["usb"], 0.0, 1e-6);

        b.plug_input("mic", 48_000, 1);
        let events = engine.maintain();
        assert_eq!(connected(&events), 1, "{events:?}");
        assert_level(&b.pump(1500, level)["usb"], 0.2, 1e-3);
    }

    #[test]
    fn missing_devices_stay_offline() {
        let b = FakeBackend::default();
        let mut engine = Engine::new(b.clone(), config(&["mic"], &[("usb", 20)])).unwrap();
        assert!(engine.maintain().is_empty());
        assert!(engine.inputs()[0].device.is_none());
    }

    #[test]
    fn rejects_empty_config() {
        assert!(matches!(
            Engine::new(FakeBackend::default(), EngineConfig::default()),
            Err(EngineError::NoDevices)
        ));
    }

    #[test]
    fn finds_devices_by_id_or_name() {
        let devices = vec![
            DeviceInfo {
                id: "{1}".into(),
                name: "USB Microphone".into(),
            },
            DeviceInfo {
                id: "{2}".into(),
                name: "Galaxy Buds".into(),
            },
        ];
        assert_eq!(find_device(&devices, "buds").unwrap().id, "{2}");
        assert_eq!(find_device(&devices, "{1}").unwrap().name, "USB Microphone");
        assert!(find_device(&devices, "ps5").is_none());
    }

    #[test]
    fn exclusive_output_falls_back_to_shared_and_retries_on_reconnect() {
        let b = FakeBackend::default();
        b.plug_input("mic", 48_000, 1);
        b.plug_output("dac", 48_000, 2);
        b.plug_output("spkr", 48_000, 2);
        b.0.borrow_mut().exclusive_broken.push("{dac}".into());

        let mut cfg = config(&["mic"], &[("dac", 20), ("spkr", 20)]);
        cfg.outputs[0].exclusive = true;
        let mut engine = Engine::new(b.clone(), cfg).unwrap();

        let events = engine.maintain();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, EngineEvent::ExclusiveFallback { slot: 0, .. })),
            "expected ExclusiveFallback, got {events:?}"
        );
        assert!(engine.outputs()[0].device.is_some());
        assert!(!engine.outputs()[0].exclusive_active);
        assert!(engine.outputs()[1].device.is_some());

        // Simulate hotplug after exclusive mode becomes available again.
        b.0.borrow_mut().exclusive_broken.clear();
        b.unplug("dac");
        let _ = engine.maintain();
        assert!(engine.outputs()[0].device.is_none());
        assert!(engine.outputs()[1].device.is_some());

        b.plug_output("dac", 48_000, 2);
        let events = engine.maintain();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, EngineEvent::ExclusiveFallback { .. })),
            "expected clean Exclusive reconnect, got {events:?}"
        );
        assert!(engine.outputs()[0].exclusive_active);
    }
}
