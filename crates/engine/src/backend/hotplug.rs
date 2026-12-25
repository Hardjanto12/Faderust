//! Lightweight Windows audio endpoint hot-plug watcher built on
//! `IMMNotificationClient`.
//!
//! COM callbacks run on Windows' notification thread, so they only set an
//! atomic dirty flag and timestamp; the engine thread debounces and runs
//! `Engine::maintain()` off-thread.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eAll, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    MMDeviceEnumerator, DEVICE_STATE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

struct State {
    dirty: AtomicBool,
    last_change_ms: AtomicU64,
    epoch: Instant,
}

impl State {
    fn new() -> Self {
        Self {
            dirty: AtomicBool::new(false),
            last_change_ms: AtomicU64::new(0),
            epoch: Instant::now(),
        }
    }

    fn mark_dirty(&self) {
        let ms = self.epoch.elapsed().as_millis() as u64;
        self.last_change_ms.store(ms, Ordering::Release);
        self.dirty.store(true, Ordering::Release);
    }

    fn take_if_settled(&self, debounce: Duration) -> bool {
        if !self.dirty.load(Ordering::Acquire) {
            return false;
        }
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        let last_ms = self.last_change_ms.load(Ordering::Acquire);
        if now_ms.saturating_sub(last_ms) < debounce.as_millis() as u64 {
            return false;
        }
        self.dirty.swap(false, Ordering::AcqRel)
    }
}

#[implement(IMMNotificationClient)]
struct Callback {
    state: Arc<State>,
}

impl IMMNotificationClient_Impl for Callback_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
        self.state.mark_dirty();
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        self.state.mark_dirty();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        self.state.mark_dirty();
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        _flow: EDataFlow,
        _role: ERole,
        _id: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.state.mark_dirty();
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _id: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Process-wide device change watcher. Safe to call from any thread.
pub struct DeviceWatcher {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    state: Arc<State>,
    com_owned: bool,
}

// The COM enumerator lives for the lifetime of the watcher and is only
// unregistered on Drop.
unsafe impl Send for DeviceWatcher {}
unsafe impl Sync for DeviceWatcher {}

impl DeviceWatcher {
    pub fn start() -> Option<Self> {
        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_owned = com_hr.is_ok();
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
        let state = Arc::new(State::new());
        let client: IMMNotificationClient = Callback {
            state: Arc::clone(&state),
        }
        .into();
        if unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.is_err() {
            if com_owned {
                unsafe { CoUninitialize() };
            }
            return None;
        }
        // Touch `eAll` unused import warning guard in case feature differs.
        let _ = eAll;
        Some(Self {
            enumerator,
            client,
            state,
            com_owned,
        })
    }

    /// Returns `true` once if an audio endpoint changed and at least
    /// `debounce` has elapsed since the last notification.
    pub fn take_changed_after(&self, debounce: Duration) -> bool {
        self.state.take_if_settled(debounce)
    }
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client);
            if self.com_owned {
                CoUninitialize();
            }
        }
    }
}

/// Shared global watcher instance started lazily on first use.
pub fn global() -> Option<&'static DeviceWatcher> {
    static WATCHER: OnceLock<Option<DeviceWatcher>> = OnceLock::new();
    WATCHER.get_or_init(DeviceWatcher::start).as_ref()
}
