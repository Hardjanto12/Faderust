//! Shared Windows suspend/resume notifications so both per-program loopback
//! captures and WASAPI Exclusive outputs can release their clients cleanly
//! before sleep and trigger an immediate reconnect after wake.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Power::{
    PowerRegisterSuspendResumeNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND,
};

/// How long Windows waits for active streams to close during suspend.
const SLEEP_WAIT: Duration = Duration::from_millis(1500);
/// A suspend notice expires after this many wall-clock seconds so a missing
/// resume notification can never keep streams closed permanently.
const SUSPEND_VALID_SECS: u64 = 60;

/// Wall-clock second (Unix time) when sleep started; 0 when awake.
static SUSPENDED_AT: AtomicU64 = AtomicU64::new(0);
/// Incremented whenever Windows notifies us that the system woke up.
static RESUME_EPOCH: AtomicU64 = AtomicU64::new(0);
/// Number of active stream threads that must finish closing before sleep.
static ACTIVE_STREAMS: AtomicUsize = AtomicUsize::new(0);

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_secs().max(1))
}

/// Returns true while the computer is going to sleep.
pub fn going_to_sleep() -> bool {
    let at = SUSPENDED_AT.load(Ordering::SeqCst);
    at != 0 && unix_secs().saturating_sub(at) < SUSPEND_VALID_SECS
}

/// Monotonic counter incremented on every Windows resume event.
pub fn resume_epoch() -> u64 {
    RESUME_EPOCH.load(Ordering::Acquire)
}

/// RAII guard for a stream thread that should finish closing its WASAPI client
/// before Windows suspends.
pub struct SleepGuard;

impl SleepGuard {
    pub fn new() -> Self {
        ACTIVE_STREAMS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Default for SleepGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SleepGuard {
    fn drop(&mut self) {
        ACTIVE_STREAMS.fetch_sub(1, Ordering::SeqCst);
    }
}

unsafe extern "system" fn on_power(
    _context: *const std::ffi::c_void,
    kind: u32,
    _setting: *const std::ffi::c_void,
) -> u32 {
    match kind {
        PBT_APMSUSPEND => {
            SUSPENDED_AT.store(unix_secs(), Ordering::SeqCst);
            let started = Instant::now();
            while ACTIVE_STREAMS.load(Ordering::SeqCst) > 0 && started.elapsed() < SLEEP_WAIT {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL => {
            SUSPENDED_AT.store(0, Ordering::SeqCst);
            RESUME_EPOCH.fetch_add(1, Ordering::Release);
        }
        _ => {}
    }
    0
}

/// Registers the process-wide power notification callback (idempotent).
pub fn watch_power() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Lives as long as the process.
        let params = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(on_power),
            Context: std::ptr::null_mut(),
        }));
        let mut registration = std::ptr::null_mut();
        let _ = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                HANDLE((params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast()),
                &mut registration,
            )
        };
    });
}
