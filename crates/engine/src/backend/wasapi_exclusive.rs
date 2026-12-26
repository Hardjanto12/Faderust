//! Native Windows WASAPI Exclusive mode output stream (event-driven).
//!
//! Bypasses the Windows Audio Engine shared-mode mixer for lower latency and
//! bit-exact format delivery straight to the DAC/audio interface.
//!
//! Negotiates the best supported PCM/float format automatically because many
//! USB DACs reject `f32` in exclusive mode and only accept 24-bit or 32-bit
//! integer PCM.

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::core::{w, GUID, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, S_OK, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE,
    AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_SHAREMODE_EXCLUSIVE,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    GetCurrentThread, SetEvent, SetThreadDescription, SetThreadPriority, WaitForMultipleObjects,
    THREAD_PRIORITY_TIME_CRITICAL,
};

use super::{BackendError, ErrorCallback, OutputCallback, StreamFormat};
use crate::apps::power::{going_to_sleep, watch_power, SleepGuard};

/// `WAVE_FORMAT_PCM` from mmreg.h.
const WAVE_FORMAT_PCM: u16 = 1;
/// `WAVE_FORMAT_IEEE_FLOAT` from mmreg.h.
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
/// `WAVE_FORMAT_EXTENSIBLE` from mmreg.h.
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// `KSDATAFORMAT_SUBTYPE_PCM`
const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
/// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// Maximum wait time for the render loop before checking `stop` / sleep flags.
const WAIT_TIMEOUT_MS: u32 = 200;
/// Maximum time `open()` waits for the render thread to initialize the device.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
/// Micro fade-out duration when stopping/suspending to prevent pops.
const FADE_OUT_S: f32 = 0.005;

/// Negotiated exclusive sample encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleEncoding {
    F32,
    I32,
    I24In32,
    I24Packed,
    I16,
}

impl SampleEncoding {
    const fn bytes_per_sample(self) -> usize {
        match self {
            Self::F32 | Self::I32 | Self::I24In32 => 4,
            Self::I24Packed => 3,
            Self::I16 => 2,
        }
    }

    const fn container_bits(self) -> u16 {
        (self.bytes_per_sample() * 8) as u16
    }

    const fn valid_bits(self) -> u16 {
        match self {
            Self::F32 | Self::I32 => 32,
            Self::I24In32 | Self::I24Packed => 24,
            Self::I16 => 16,
        }
    }

    fn channel_mask(channels: u16) -> u32 {
        match channels {
            1 => 0x4,   // SPEAKER_FRONT_CENTER
            2 => 0x3,   // SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
            4 => 0x33,  // quad
            6 => 0x3F,  // 5.1
            8 => 0x63F, // 7.1
            n if n < 32 => (1u32 << n) - 1,
            _ => 0,
        }
    }

    fn to_wave_format(self, format: StreamFormat) -> WAVEFORMATEXTENSIBLE {
        let block_align = format.channels * (self.bytes_per_sample() as u16);
        let avg_bytes = format.sample_rate * u32::from(block_align);
        let (tag, cb_size, subformat) = match self {
            Self::F32 if format.channels <= 2 => (WAVE_FORMAT_IEEE_FLOAT, 0, SUBTYPE_IEEE_FLOAT),
            Self::I16 if format.channels <= 2 => (WAVE_FORMAT_PCM, 0, SUBTYPE_PCM),
            Self::F32 => (
                WAVE_FORMAT_EXTENSIBLE,
                (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
                SUBTYPE_IEEE_FLOAT,
            ),
            _ => (
                WAVE_FORMAT_EXTENSIBLE,
                (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
                SUBTYPE_PCM,
            ),
        };
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: tag,
                nChannels: format.channels,
                nSamplesPerSec: format.sample_rate,
                nAvgBytesPerSec: avg_bytes,
                nBlockAlign: block_align,
                wBitsPerSample: self.container_bits(),
                cbSize: cb_size,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: self.valid_bits(),
            },
            dwChannelMask: Self::channel_mask(format.channels),
            SubFormat: subformat,
        }
    }
}

/// Converts interleaved `f32` samples in `src` into `dst` using `encoding`.
/// `dst` must have length `src.len() * encoding.bytes_per_sample()`.
pub fn encode_samples(encoding: SampleEncoding, src: &[f32], dst: &mut [u8]) {
    match encoding {
        SampleEncoding::F32 => {
            for (d, &s) in dst.chunks_exact_mut(4).zip(src.iter()) {
                let v = if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                d.copy_from_slice(&v.to_le_bytes());
            }
        }
        SampleEncoding::I32 => {
            for (d, &s) in dst.chunks_exact_mut(4).zip(src.iter()) {
                let v = if s.is_finite() {
                    (s.clamp(-1.0, 1.0) as f64 * 2_147_483_647.0).round() as i32
                } else {
                    0
                };
                d.copy_from_slice(&v.to_le_bytes());
            }
        }
        SampleEncoding::I24In32 => {
            for (d, &s) in dst.chunks_exact_mut(4).zip(src.iter()) {
                let v24 = if s.is_finite() {
                    (s.clamp(-1.0, 1.0) as f64 * 8_388_607.0).round() as i32
                } else {
                    0
                };
                d.copy_from_slice(&(v24 << 8).to_le_bytes());
            }
        }
        SampleEncoding::I24Packed => {
            for (d, &s) in dst.chunks_exact_mut(3).zip(src.iter()) {
                let v24 = if s.is_finite() {
                    (s.clamp(-1.0, 1.0) as f64 * 8_388_607.0).round() as i32
                } else {
                    0
                };
                let b = v24.to_le_bytes();
                d[0] = b[0];
                d[1] = b[1];
                d[2] = b[2];
            }
        }
        SampleEncoding::I16 => {
            for (d, &s) in dst.chunks_exact_mut(2).zip(src.iter()) {
                let v = if s.is_finite() {
                    (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16
                } else {
                    0
                };
                d.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

/// Maps Windows HRESULT failures to readable `BackendError` strings containing
/// the decimal HRESULT so `audio::explain()` can match them accurately.
fn fmt_hr(context: &str, e: windows::core::Error) -> BackendError {
    let code = e.code();
    let msg = e.message();
    BackendError(format!("{context}: {msg} ({})", code.0))
}

fn is_fatal_hr(hr: HRESULT) -> bool {
    matches!(
        hr,
        AUDCLNT_E_DEVICE_INVALIDATED
            | AUDCLNT_E_RESOURCES_INVALIDATED
            | AUDCLNT_E_SERVICE_NOT_RUNNING
            | AUDCLNT_E_DEVICE_IN_USE
            | AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED
    ) || hr.is_err()
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, BackendError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr.0 == 1 {
            // S_OK or S_FALSE: we should pair with CoUninitialize.
            Ok(Self { uninit: true })
        } else {
            // RPC_E_CHANGED_MODE: COM already initialized on this thread.
            Ok(Self { uninit: false })
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

struct EventHandle(HANDLE);

unsafe impl Send for EventHandle {}
unsafe impl Sync for EventHandle {}

impl EventHandle {
    fn new() -> Result<Self, BackendError> {
        let h = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|e| fmt_hr("CreateEventW failed", e))?;
        Ok(Self(h))
    }

    fn signal(&self) {
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}

impl Drop for EventHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn resolve_device(id: &str) -> Result<IMMDevice, BackendError> {
    let endpoint = id.strip_prefix("wasapi:").unwrap_or(id);
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| fmt_hr("MMDeviceEnumerator failed", e))?;
    let wide = HSTRING::from(endpoint);
    unsafe { enumerator.GetDevice(&wide) }.map_err(|e| fmt_hr("GetDevice failed", e))
}

fn mix_format(client: &IAudioClient) -> Result<StreamFormat, BackendError> {
    let ptr = unsafe { client.GetMixFormat() }.map_err(|e| fmt_hr("GetMixFormat failed", e))?;
    let fmt = unsafe {
        StreamFormat {
            sample_rate: (*ptr).nSamplesPerSec,
            channels: (*ptr).nChannels,
        }
    };
    unsafe { CoTaskMemFree(Some(ptr.cast())) };
    Ok(fmt)
}

fn negotiate_format(
    client: &IAudioClient,
    format: StreamFormat,
) -> Result<(SampleEncoding, WAVEFORMATEXTENSIBLE), BackendError> {
    let candidates = [
        SampleEncoding::F32,
        SampleEncoding::I24In32,
        SampleEncoding::I32,
        SampleEncoding::I24Packed,
        SampleEncoding::I16,
    ];
    let mut last_err = None;
    for enc in candidates {
        let wf = enc.to_wave_format(format);
        let hr = unsafe {
            client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &wf.Format, None)
        };
        if hr == S_OK {
            return Ok((enc, wf));
        }
        last_err = Some(hr);
    }
    Err(BackendError(format!(
        "no supported WASAPI Exclusive format for {} Hz {} ch (last HRESULT: {:?})",
        format.sample_rate, format.channels, last_err
    )))
}

/// Queries the native shared-mode mix format of a device so exclusive mode
/// opens at the device's configured Windows rate and channel count.
pub fn device_format(id: &str) -> Result<StreamFormat, BackendError> {
    let _com = ComGuard::init()?;
    let device = resolve_device(id)?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| fmt_hr("IAudioClient Activate failed", e))?;
    let fmt = mix_format(&client)?;
    let _ = negotiate_format(&client, fmt)?;
    Ok(fmt)
}

/// Checks whether a device accepts `format` (e.g. 96/192/384 kHz) in WASAPI
/// Exclusive Mode under any supported PCM/float encoding.
pub fn supports_rate(id: &str, format: StreamFormat) -> bool {
    let Ok(_com) = ComGuard::init() else {
        return false;
    };
    let Ok(device) = resolve_device(id) else {
        return false;
    };
    let Ok(client) = (unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
        return false;
    };
    negotiate_format(&client, format).is_ok()
}

fn init_exclusive_client(
    device: &IMMDevice,
    format: StreamFormat,
) -> Result<(IAudioClient, SampleEncoding, u32), BackendError> {
    let mut client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| fmt_hr("IAudioClient Activate failed", e))?;
    let (enc, wf) = negotiate_format(&client, format)?;

    let mut default_period = 0i64;
    let mut min_period = 0i64;
    unsafe { client.GetDevicePeriod(Some(&mut default_period), Some(&mut min_period)) }
        .map_err(|e| fmt_hr("GetDevicePeriod failed", e))?;
    let mut period = if default_period > 0 {
        default_period
    } else {
        min_period.max(100_000)
    };

    let init_res = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_EXCLUSIVE,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            period,
            period,
            &wf.Format,
            None,
        )
    };

    if let Err(e) = init_res {
        if e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
            // Microsoft's required alignment sequence for exclusive mode:
            let aligned_frames = unsafe { client.GetBufferSize() }
                .map_err(|er| fmt_hr("GetBufferSize failed", er))?;
            period = ((10_000_000.0 * aligned_frames as f64 / format.sample_rate as f64) + 0.5)
                as i64;
            drop(client);
            client = unsafe { device.Activate(CLSCTX_ALL, None) }
                .map_err(|er| fmt_hr("IAudioClient re-Activate failed", er))?;
            unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    period,
                    period,
                    &wf.Format,
                    None,
                )
            }
            .map_err(|er| fmt_hr("IAudioClient aligned Initialize failed", er))?;
        } else {
            return Err(fmt_hr("WASAPI Exclusive Initialize failed", e));
        }
    }

    let buffer_frames =
        unsafe { client.GetBufferSize() }.map_err(|e| fmt_hr("GetBufferSize failed", e))?;
    Ok((client, enc, buffer_frames))
}

fn boost_thread_priority() -> Option<HANDLE> {
    unsafe {
        let _ = SetThreadDescription(GetCurrentThread(), w!("audio out (excl)"));
        let mut task_index = 0u32;
        if let Ok(h) = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) {
            return Some(h);
        }
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        None
    }
}

fn apply_fade_out(buf: &mut [f32], channels: usize, fade_len: usize) {
    let total_frames = buf.len() / channels.max(1);
    let n = total_frames.min(fade_len);
    if n == 0 {
        buf.fill(0.0);
        return;
    }
    let start_frame = total_frames.saturating_sub(n);
    for frame_idx in 0..total_frames {
        let g = if frame_idx < start_frame {
            1.0
        } else {
            1.0 - ((frame_idx - start_frame + 1) as f32 / n as f32)
        };
        let base = frame_idx * channels;
        for ch in 0..channels {
            buf[base + ch] *= g;
        }
    }
}

/// Running WASAPI Exclusive output stream. Dropping it stops the render
/// thread cleanly (with a brief fade-out) and releases the device.
pub struct ExclusiveOutputStream {
    stop: Arc<AtomicBool>,
    stop_event: Arc<EventHandle>,
    thread: Option<JoinHandle<()>>,
}

impl ExclusiveOutputStream {
    pub fn open(
        id: &str,
        format: StreamFormat,
        mut data: OutputCallback,
        mut error: ErrorCallback,
    ) -> Result<Self, BackendError> {
        watch_power();
        if going_to_sleep() {
            return Err(BackendError("The computer is going to sleep".into()));
        }

        let id = id.to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_event = Arc::new(EventHandle::new()?);
        let thread_stop = Arc::clone(&stop);
        let thread_stop_event = Arc::clone(&stop_event);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), BackendError>>();

        let thread = std::thread::Builder::new()
            .name("audio out (excl)".into())
            .spawn(move || {
                let _sleep_guard = SleepGuard::new();
                let _com = match ComGuard::init() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let setup = (|| -> Result<_, BackendError> {
                    let device = resolve_device(&id)?;
                    let (client, enc, buffer_frames) = init_exclusive_client(&device, format)?;
                    let audio_event = EventHandle::new()?;
                    unsafe { client.SetEventHandle(audio_event.0) }
                        .map_err(|e| fmt_hr("SetEventHandle failed", e))?;
                    let render: IAudioRenderClient = unsafe { client.GetService() }
                        .map_err(|e| fmt_hr("GetService(IAudioRenderClient) failed", e))?;

                    // Prime the initial buffer with silence before starting.
                    let frames = buffer_frames as usize;
                    let channels = format.channels as usize;
                    let ptr = unsafe { render.GetBuffer(buffer_frames) }
                        .map_err(|e| fmt_hr("initial GetBuffer failed", e))?;
                    let byte_len = frames * channels * enc.bytes_per_sample();
                    unsafe {
                        std::ptr::write_bytes(ptr, 0, byte_len);
                        render.ReleaseBuffer(buffer_frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                    }
                    .map_err(|e| fmt_hr("initial ReleaseBuffer failed", e))?;

                    unsafe { client.Start() }.map_err(|e| fmt_hr("IAudioClient Start failed", e))?;
                    Ok((client, render, audio_event, enc, frames))
                })();

                let (client, render, audio_event, enc, buffer_frames) = match setup {
                    Ok(v) => {
                        let _ = ready_tx.send(Ok(()));
                        v
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };

                let mmcss = boost_thread_priority();
                let channels = format.channels as usize;
                let max_samples = buffer_frames * channels;
                let mut scratch = vec![0.0f32; max_samples];
                let fade_out_len = ((format.sample_rate as f32 * FADE_OUT_S).round() as usize)
                    .max(1)
                    .min(buffer_frames);

                let handles = [audio_event.0, thread_stop_event.0];
                let mut failed = false;

                while !thread_stop.load(Ordering::Acquire) && !going_to_sleep() {
                    let wait = unsafe { WaitForMultipleObjects(&handles, false, WAIT_TIMEOUT_MS) };
                    if wait.0 == WAIT_OBJECT_0.0 + 1 {
                        break;
                    }
                    if wait != WAIT_OBJECT_0 && wait != WAIT_TIMEOUT {
                        failed = true;
                        break;
                    }
                    if thread_stop.load(Ordering::Acquire) || going_to_sleep() {
                        break;
                    }

                    let buf_ptr = match unsafe { render.GetBuffer(buffer_frames as u32) } {
                        Ok(p) => p,
                        Err(e) => {
                            if is_fatal_hr(e.code()) {
                                failed = true;
                                break;
                            }
                            continue;
                        }
                    };

                    let out = &mut scratch[..max_samples];
                    data(out);
                    if thread_stop.load(Ordering::Acquire) || going_to_sleep() {
                        apply_fade_out(out, channels, fade_out_len);
                    }
                    let byte_len = max_samples * enc.bytes_per_sample();
                    let dst = unsafe { std::slice::from_raw_parts_mut(buf_ptr, byte_len) };
                    encode_samples(enc, out, dst);

                    if let Err(e) = unsafe { render.ReleaseBuffer(buffer_frames as u32, 0) } {
                        if is_fatal_hr(e.code()) {
                            failed = true;
                            break;
                        }
                    }
                }

                unsafe {
                    let _ = client.Stop();
                }
                if let Some(h) = mmcss {
                    unsafe {
                        let _ = AvRevertMmThreadCharacteristics(h);
                    }
                }
                drop(render);
                drop(client);

                if failed || (going_to_sleep() && !thread_stop.load(Ordering::Acquire)) {
                    error();
                }
            })
            .map_err(|e| BackendError(format!("spawn exclusive audio thread: {e}")))?;

        match ready_rx.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                stop,
                stop_event,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Release);
                stop_event.signal();
                let _ = thread.join();
                Err(BackendError(
                    "WASAPI Exclusive stream timed out while opening".into(),
                ))
            }
        }
    }
}

impl Drop for ExclusiveOutputStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.stop_event.signal();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_f32_i16_i24_and_i32_with_clamping() {
        let src = [-1.5f32, -1.0, 0.0, 0.5, 1.0, 2.0, f32::NAN];

        let mut dst_i16 = vec![0u8; src.len() * 2];
        encode_samples(SampleEncoding::I16, &src, &mut dst_i16);
        let vals_i16: Vec<i16> = dst_i16
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(vals_i16[0], -32_767);
        assert_eq!(vals_i16[1], -32_767);
        assert_eq!(vals_i16[2], 0);
        assert_eq!(vals_i16[4], 32_767);
        assert_eq!(vals_i16[5], 32_767);
        assert_eq!(vals_i16[6], 0);

        let mut dst_i24 = vec![0u8; src.len() * 3];
        encode_samples(SampleEncoding::I24Packed, &src, &mut dst_i24);
        assert_eq!(&dst_i24[6..9], &[0, 0, 0]);
        assert_eq!(&dst_i24[12..15], &8_388_607i32.to_le_bytes()[..3]);
        assert_eq!(&dst_i24[18..21], &[0, 0, 0]);

        let mut dst_i24_32 = vec![0u8; src.len() * 4];
        encode_samples(SampleEncoding::I24In32, &src, &mut dst_i24_32);
        let v_pos = i32::from_le_bytes(dst_i24_32[16..20].try_into().unwrap());
        assert_eq!(v_pos, 8_388_607i32 << 8);
        assert_eq!(dst_i24_32[16], 0);

        let mut dst_i32 = vec![0u8; src.len() * 4];
        encode_samples(SampleEncoding::I32, &src, &mut dst_i32);
        let v_i32 = i32::from_le_bytes(dst_i32[16..20].try_into().unwrap());
        assert_eq!(v_i32, i32::MAX);
        assert_eq!(i32::from_le_bytes(dst_i32[24..28].try_into().unwrap()), 0);

        let mut dst_f32 = vec![0u8; src.len() * 4];
        encode_samples(SampleEncoding::F32, &src, &mut dst_f32);
        assert_eq!(f32::from_le_bytes(dst_f32[0..4].try_into().unwrap()), -1.0);
        assert_eq!(f32::from_le_bytes(dst_f32[20..24].try_into().unwrap()), 1.0);
        assert_eq!(f32::from_le_bytes(dst_f32[24..28].try_into().unwrap()), 0.0);
    }
}
