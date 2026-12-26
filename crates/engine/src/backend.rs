//! Device access, abstracted so the engine does not depend on WASAPI.

use std::fmt;

#[cfg(feature = "cpal")]
pub mod cpal;
#[cfg(windows)]
pub mod hotplug;
#[cfg(all(windows, feature = "cpal"))]
pub mod wasapi_exclusive;

/// How an output device stream is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputMode {
    /// OS mixer (WASAPI Shared Mode on Windows).
    #[default]
    Shared,
    /// Exclusive hardware access (WASAPI Exclusive Mode on Windows).
    Exclusive,
}

/// A device as listed by a backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable identifier to open the device with.
    pub id: String,
    /// Human-readable name.
    pub name: String,
}

/// Sample rate and channel count a stream runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Called with interleaved `f32` samples captured from an input device.
pub type InputCallback = Box<dyn FnMut(&[f32]) + Send + 'static>;
/// Called to fill interleaved `f32` samples for an output device.
pub type OutputCallback = Box<dyn FnMut(&mut [f32]) + Send + 'static>;
/// Called when a stream reports an error (e.g. the device disappeared).
/// May run on the audio thread: keep it allocation-free.
pub type ErrorCallback = Box<dyn FnMut() + Send + 'static>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

/// Platform audio API. Opened streams run until they are dropped.
pub trait AudioBackend {
    type Stream;

    fn input_devices(&self) -> Result<Vec<DeviceInfo>, BackendError>;
    fn output_devices(&self) -> Result<Vec<DeviceInfo>, BackendError>;
    fn default_input(&self) -> Option<DeviceInfo>;
    fn default_output(&self) -> Option<DeviceInfo>;

    /// Format the device runs with natively (shared mode mix format).
    fn input_format(&self, id: &str) -> Result<StreamFormat, BackendError>;
    fn output_format(&self, id: &str, mode: OutputMode) -> Result<StreamFormat, BackendError>;

    fn open_input(
        &self,
        id: &str,
        format: StreamFormat,
        data: InputCallback,
        error: ErrorCallback,
    ) -> Result<Self::Stream, BackendError>;

    fn open_output(
        &self,
        id: &str,
        format: StreamFormat,
        mode: OutputMode,
        data: OutputCallback,
        error: ErrorCallback,
    ) -> Result<Self::Stream, BackendError>;

    /// Whether the output device supports `format` in Exclusive Mode
    /// (used by Smart Direct / Auto-Rate to switch DAC rates cleanly).
    fn supports_exclusive_rate(&self, _id: &str, _format: StreamFormat) -> bool {
        false
    }

    /// Whether closing the output while it is silent frees it for something
    /// else, e.g. Bluetooth headphones switching to a phone. Reopening costs
    /// time, so wired devices are better kept open.
    fn releasable(&self, _id: &str) -> bool {
        true
    }

    /// Whether the stream reports its own end, so a device missing from the
    /// listing is not gone. Program recordings: a silent program drops out
    /// of the list but keeps running.
    fn reports_own_end(&self, _id: &str) -> bool {
        false
    }
}
