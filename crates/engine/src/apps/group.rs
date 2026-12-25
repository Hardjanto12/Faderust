//! Multi-app WASAPI process loopback capture for virtual category strips
//! (`group:<id>`). Multiple programs are mixed simultaneously into one
//! 48 kHz stereo `f32` input stream without reopening the engine slot.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::capture::{Source, CHANNELS, SAMPLE_RATE, SILENCE_FRAMES};
use super::power::{going_to_sleep, watch_power, SleepGuard};
use super::wasapi::Com;
use crate::backend::{ErrorCallback, InputCallback};

/// Prefix for group capture input IDs, e.g. `group:voice`, `group:game`.
pub const GROUP_PREFIX: &str = "group:";

/// Mix tick size: 10 ms at 48 kHz stereo = 480 frames (960 samples).
const MIX_FRAMES: usize = (SAMPLE_RATE / 100) as usize;
const MIX_SAMPLES: usize = MIX_FRAMES * CHANNELS as usize;
const TICK_INTERVAL: Duration = Duration::from_millis(10);
/// Cap each source's staging buffer at ~200 ms so bursty delivery cannot grow unbounded.
const MAX_QUEUE_SAMPLES: usize = (SAMPLE_RATE as usize / 5) * CHANNELS as usize;
/// Wait before retrying a PID that failed to open loopback capture.
const RETRY_PID_AFTER: Duration = Duration::from_secs(30);
/// A long wall-clock gap between ticks indicates Windows slept.
const SLEPT_AFTER: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupTarget {
    pub exe: String,
    pub root_pids: Vec<u32>,
}

struct RegistryState {
    targets: HashMap<String, Vec<GroupTarget>>,
    version: u64,
}

struct Registry {
    state: Mutex<RegistryState>,
    changed: Condvar,
}

fn registry() -> &'static Registry {
    static REG: OnceLock<Registry> = OnceLock::new();
    REG.get_or_init(|| Registry {
        state: Mutex::new(RegistryState {
            targets: HashMap::new(),
            version: 0,
        }),
        changed: Condvar::new(),
    })
}

/// Replaces the target PIDs for `group_id` (case-insensitive, with or without `group:` prefix).
/// Wakes any running [`GroupCapture`] listening for that group.
pub fn update_targets(group_id: &str, targets: Vec<GroupTarget>) {
    let key = normalize_group_id(group_id);
    let reg = registry();
    let mut state = reg.state.lock().unwrap_or_else(|e| e.into_inner());
    let unchanged = state.targets.get(&key).is_some_and(|old| *old == targets);
    if unchanged {
        return;
    }
    state.targets.insert(key, targets);
    state.version = state.version.wrapping_add(1);
    reg.changed.notify_all();
}

/// Resolves each app's PIDs to topmost same-exe root PIDs using the cached
/// process list and updates the target registry for `group_id`.
pub fn update_targets_from_apps(group_id: &str, apps: &[(String, Vec<u32>)]) {
    let procs = super::capture::processes().unwrap_or_default();
    let targets = apps
        .iter()
        .map(|(exe, pids)| {
            let roots = if procs.is_empty() {
                pids.clone()
            } else {
                let r = super::capture_roots(pids, &procs);
                if r.is_empty() { pids.clone() } else { r }
            };
            GroupTarget {
                exe: exe.clone(),
                root_pids: roots,
            }
        })
        .collect();
    update_targets(group_id, targets);
}

/// Returns the canonical lowercase key without the `group:` prefix.
pub fn normalize_group_id(id: &str) -> String {
    id.strip_prefix(GROUP_PREFIX)
        .unwrap_or(id)
        .trim()
        .to_ascii_lowercase()
}

fn current_targets(key: &str) -> (u64, Vec<u32>) {
    let reg = registry();
    let state = reg.state.lock().unwrap_or_else(|e| e.into_inner());
    let mut pids = Vec::new();
    if let Some(list) = state.targets.get(key) {
        for t in list {
            for &pid in &t.root_pids {
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
            }
        }
    }
    (state.version, pids)
}

fn wait_for_update(last_version: u64, timeout: Duration) -> u64 {
    let reg = registry();
    let state = reg.state.lock().unwrap_or_else(|e| e.into_inner());
    if state.version != last_version {
        return state.version;
    }
    let (state, _) = reg
        .changed
        .wait_timeout(state, timeout)
        .unwrap_or_else(|e| e.into_inner());
    state.version
}

/// Mixes up to `out.len()` interleaved samples from all `queues` into `out`.
/// Returns `true` if at least one queue supplied audio samples.
pub(crate) fn mix_sources(queues: &mut [VecDeque<f32>], out: &mut [f32]) -> bool {
    out.fill(0.0);
    let mut any = false;
    for q in queues.iter_mut() {
        let take = q.len().min(out.len());
        if take == 0 {
            continue;
        }
        any = true;
        for (dst, sample) in out[..take].iter_mut().zip(q.drain(..take)) {
            *dst += sample;
        }
    }
    if any {
        for s in out.iter_mut() {
            *s = s.clamp(-4.0, 4.0);
        }
    }
    any
}

struct ActiveSource {
    source: Source,
    queue: VecDeque<f32>,
}

/// Running multi-app group capture; dropping stops its background thread.
pub struct GroupCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GroupCapture {
    /// Opens a group capture stream for `group_id` (e.g. `group:voice` or `voice`).
    pub fn open(
        group_id: &str,
        mut data: InputCallback,
        mut error: ErrorCallback,
    ) -> Result<Self, super::capture::CaptureError> {
        watch_power();
        let key = normalize_group_id(group_id);
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_key = key.clone();
        let thread = std::thread::Builder::new()
            .name(format!("group {key}"))
            .spawn(move || {
                let _counted = SleepGuard::new();
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_group(&thread_key, &thread_stop, &mut *data)
                }));
                let stopped_by_us =
                    matches!(outcome, Ok(true)) || thread_stop.load(Ordering::Relaxed);
                if !stopped_by_us {
                    error();
                }
            })
            .map_err(|e| super::capture::CaptureError(e.to_string()))?;

        // Wake the thread immediately if someone shuts down quickly.
        let _ = wait_for_update(u64::MAX, Duration::ZERO);
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for GroupCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        registry().changed.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run_group(key: &str, stop: &AtomicBool, data: &mut dyn FnMut(&[f32])) -> bool {
    let Ok(_com) = Com::init() else {
        return false;
    };
    let silence = vec![0.0f32; SILENCE_FRAMES * CHANNELS as usize];
    let mut active: Vec<ActiveSource> = Vec::new();
    let mut failed_pids: HashMap<u32, Instant> = HashMap::new();
    let mut queues_tmp: Vec<VecDeque<f32>> = Vec::new();
    let mut mix_buf = [0.0f32; MIX_SAMPLES];
    let mut last_version = u64::MAX;
    let mut next_tick = Instant::now() + TICK_INTERVAL;
    let mut last_round = SystemTime::now();

    while !stop.load(Ordering::Relaxed) {
        if going_to_sleep() {
            return false;
        }
        if last_round.elapsed().is_ok_and(|gap| gap >= SLEPT_AFTER) {
            return false;
        }
        last_round = SystemTime::now();

        // Sync active sources with the latest target PIDs.
        let (ver, desired_pids) = current_targets(key);
        if ver != last_version {
            last_version = ver;
            active.retain(|a| desired_pids.contains(&a.source.pid) && !a.source.ended());
            failed_pids.retain(|_, at| at.elapsed() < RETRY_PID_AFTER);
            for pid in desired_pids {
                if active.iter().any(|a| a.source.pid == pid) {
                    continue;
                }
                if failed_pids.contains_key(&pid) {
                    continue;
                }
                match Source::new(pid) {
                    Ok(source) => {
                        if unsafe { source.client.Start() }.is_ok() {
                            active.push(ActiveSource {
                                source,
                                queue: VecDeque::with_capacity(MIX_SAMPLES * 4),
                            });
                        } else {
                            failed_pids.insert(pid, Instant::now());
                        }
                    }
                    Err(_) => {
                        failed_pids.insert(pid, Instant::now());
                    }
                }
            }
        }

        // Remove exited processes.
        active.retain(|a| !a.source.ended());

        // When no apps match this group, sleep cheaply until targets change.
        if active.is_empty() {
            last_version = wait_for_update(last_version, Duration::from_millis(200));
            next_tick = Instant::now() + TICK_INTERVAL;
            continue;
        }

        // Drain all available packets from every active source into its staging buffer.
        let mut dead = Vec::new();
        for (idx, a) in active.iter_mut().enumerate() {
            let queue = &mut a.queue;
            let res = a.source.drain(
                &mut |samples| {
                    if queue.len() + samples.len() > MAX_QUEUE_SAMPLES {
                        let drop_n = (queue.len() + samples.len()) - MAX_QUEUE_SAMPLES;
                        let drop_n = drop_n.min(queue.len());
                        queue.drain(..drop_n);
                    }
                    queue.extend(samples.iter().copied());
                },
                &silence,
            );
            if res.is_err() {
                dead.push(idx);
            }
        }
        for idx in dead.into_iter().rev() {
            active.remove(idx);
        }

        // Mix one 10 ms frame across all active sources and push to the engine.
        queues_tmp.clear();
        for a in &mut active {
            queues_tmp.push(std::mem::take(&mut a.queue));
        }
        let mixed = mix_sources(&mut queues_tmp, &mut mix_buf);
        for (a, q) in active.iter_mut().zip(queues_tmp.drain(..)) {
            a.queue = q;
        }
        if mixed {
            data(&mix_buf);
        }

        let now = Instant::now();
        if now < next_tick {
            std::thread::sleep(next_tick - now);
            next_tick += TICK_INTERVAL;
        } else {
            next_tick = now + TICK_INTERVAL;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_group_ids() {
        assert_eq!(normalize_group_id("group:Voice"), "voice");
        assert_eq!(normalize_group_id("GAME"), "game");
        assert_eq!(normalize_group_id("group: music "), "music");
    }

    #[test]
    fn mixes_multiple_sources_simultaneously() {
        let q1: VecDeque<f32> = [0.25, -0.25, 0.5, -0.5].into_iter().collect();
        let q2: VecDeque<f32> = [0.5, 0.5].into_iter().collect();
        let mut queues = vec![q1, q2];
        let mut out = [0.0f32; 4];
        assert!(mix_sources(&mut queues, &mut out));
        assert_eq!(out, [0.75, 0.25, 0.5, -0.5]);
        assert!(queues[0].is_empty());
        assert!(queues[1].is_empty());
    }

    #[test]
    fn empty_sources_return_false_and_zero_out() {
        let mut queues = vec![VecDeque::new(), VecDeque::new()];
        let mut out = [1.0f32; 4];
        assert!(!mix_sources(&mut queues, &mut out));
        assert_eq!(out, [0.0; 4]);
    }
}
