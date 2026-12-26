//! The virtual device: a USB Audio Class 2.0 (UAC2) High-Speed sound card with
//! one stereo speaker (endpoint 1 OUT) and one stereo microphone (endpoint 2 IN),
//! 32-bit PCM, multi-rate 44.1 kHz – 384 kHz. What is played into the speaker
//! comes out of the microphone, like a cable.

use crate::wire::DeviceInfo;

/// Default sample rate until the host selects one via UAC2 Clock Source.
pub const DEFAULT_RATE: u32 = 48_000;
/// Alias retained for callers expecting the nominal default rate.
pub const RATE: u32 = DEFAULT_RATE;

/// Discrete sample rates exposed via UAC2 `CS_SAM_FREQ_CONTROL` (`RANGE`).
pub const SUPPORTED_RATES: [u32; 8] = [
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
];

/// 32-bit PCM stereo frames (8 bytes per stereo frame).
pub const BYTES_PER_SAMPLE: usize = 4;
pub const FRAME_BYTES: usize = 2 * BYTES_PER_SAMPLE;

/// USB 2.0 High-Speed microframes per second (125 µs each).
pub const MICROFRAMES_PER_SEC: u32 = 8_000;

/// Nominal bytes of one 125 µs USB microframe at `rate` Hz.
pub const fn microframe_bytes(rate: u32) -> usize {
    (rate as usize / MICROFRAMES_PER_SEC as usize) * FRAME_BYTES
}

/// Nominal bytes of one 125 µs microframe at [`DEFAULT_RATE`] (48 bytes).
pub const PACKET_BYTES: usize = microframe_bytes(DEFAULT_RATE);

/// Maximum isochronous packet size in bytes (384 kHz = 384 bytes/microframe;
/// 512 bytes leaves ample headroom for async clock drift within the 1024-byte
/// USB 2.0 High-Speed limit).
pub const MAX_PACKET: u16 = 512;

pub const EP_PLAY: u32 = 1;
pub const EP_REC: u32 = 2;

/// UAC2 Clock Source entity ID.
pub const CLOCK_SOURCE_ID: u8 = 0x10;

/// Default product name prefix shown by Windows ("Speakers (Faderust Cable)").
pub const PRODUCT_NAME: &str = "Faderust Cable";

/// Most cables one server offers.
pub const MAX_CABLES: usize = 8;

/// Default target ring buffer fill (ms) for a balanced cable.
pub const DEFAULT_TARGET_BUF_MS: u16 = 10;
/// Default maximum ring buffer fill (ms) before dropping oldest samples.
pub const DEFAULT_MAX_BUF_MS: u16 = 40;

const VENDOR: u16 = 0x1209; // pid.codes test range
/// Bumped from 0x0001 (legacy UAC1) to 0x0002 (UAC2 High Speed) so Windows
/// binds `usbaudio2.sys` cleanly without colliding with cached UAC1 descriptors.
const PRODUCT: u16 = 0x0002;

/// Configuration of one virtual cable exported over USB/IP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableSpec {
    /// Product name shown in Windows (e.g. `"Faderust Music"`).
    pub name: String,
    /// USB serial string. Incorporating a hash of `name` forces Windows to
    /// refresh its cached device name on rename without a UAC prompt.
    pub serial: String,
    /// Target ring buffer fill in milliseconds (e.g. 4 ms Game, 20 ms Music).
    pub target_buf_ms: u16,
    /// Maximum ring buffer fill in milliseconds before dropping stale audio.
    pub max_buf_ms: u16,
}

impl CableSpec {
    /// Builds a custom cable spec with a deterministic serial derived from its
    /// slot index and normalized name.
    pub fn new(
        name: impl Into<String>,
        index: usize,
        target_buf_ms: u16,
        max_buf_ms: u16,
    ) -> Self {
        let name = name.into();
        let target_buf_ms = target_buf_ms.clamp(2, 100);
        let max_buf_ms = max_buf_ms.max(target_buf_ms.saturating_mul(2)).clamp(8, 250);
        let serial = serial_for(index, &name);
        Self {
            name,
            serial,
            target_buf_ms,
            max_buf_ms,
        }
    }

    /// Legacy numbered cable (`Faderust Cable`, `Faderust Cable 2`, …).
    pub fn legacy(cable: usize) -> Self {
        Self::new(
            product_name(cable),
            cable,
            DEFAULT_TARGET_BUF_MS,
            DEFAULT_MAX_BUF_MS,
        )
    }
}

/// Deterministic FNV-1a 32-bit hash for USB serial generation.
fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Computes a USB serial string tied to both slot index and product name.
pub fn serial_for(index: usize, name: &str) -> String {
    format!("{:02}-{:08X}", index + 1, fnv1a_32(name.as_bytes()))
}

/// Default product name of cable `cable` (counted from 0): the first keeps the
/// plain name, the others are numbered ("Faderust Cable 2").
pub fn product_name(cable: usize) -> String {
    match cable {
        0 => PRODUCT_NAME.to_string(),
        n => format!("{PRODUCT_NAME} {}", n + 1),
    }
}

/// The strings of a cable; the serial number tells Windows the cables apart
/// and forces a friendly-name refresh when the user renames a cable.
fn string_table(index: u8, spec: &CableSpec) -> Option<String> {
    match index {
        1 => Some("Faderust".to_string()),
        2 => Some(spec.name.clone()),
        3 => Some(spec.serial.clone()),
        // Terminal names: Windows may use them instead of "Speakers" and
        // "Microphone" in front of the device name.
        4 => Some("Playback".to_string()),
        5 => Some("Recording".to_string()),
        _ => None,
    }
}

pub fn device_descriptor() -> Vec<u8> {
    // USB 2.0 High Speed with Interface Association Descriptor (EF/02/01).
    let mut d = vec![18, 1, 0x00, 0x02, 0xEF, 0x02, 0x01, 64];
    d.extend(VENDOR.to_le_bytes());
    d.extend(PRODUCT.to_le_bytes());
    d.extend([0x00, 0x02, 1, 2, 3, 1]);
    d
}

pub fn device_qualifier_descriptor() -> Vec<u8> {
    vec![10, 6, 0x00, 0x02, 0xEF, 0x02, 0x01, 64, 1, 0]
}

fn streaming_interface(number: u8, terminal: u8, endpoint: u8, attributes: u8) -> Vec<u8> {
    let mut d = Vec::new();
    // Alternate setting 0: zero-bandwidth idle (no endpoints).
    d.extend([9, 4, number, 0, 0, 0x01, 0x02, 0x20, 0]);
    // Alternate setting 1: 32-bit stereo PCM stream (UAC2).
    d.extend([9, 4, number, 1, 1, 0x01, 0x02, 0x20, 0]);
    // Class-specific AS interface descriptor (UAC2, 16 bytes):
    // terminal link, bmControls=0, FORMAT_TYPE_I, bmFormats=PCM (0x01),
    // 2 channels, FL+FR (0x0000_0003), iChannelNames=0.
    d.extend([
        16, 0x24, 0x01, terminal, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 2, 0x03, 0x00, 0x00, 0x00, 0,
    ]);
    // Class-specific AS Format Type I descriptor (UAC2, 6 bytes):
    // 4-byte subslot, 32-bit resolution.
    d.extend([6, 0x24, 0x02, 0x01, BYTES_PER_SAMPLE as u8, 32]);
    // Standard USB 2.0 isochronous endpoint descriptor (7 bytes, 125 µs interval).
    d.extend([7, 5, endpoint, attributes]);
    d.extend(MAX_PACKET.to_le_bytes());
    d.push(1);
    // Class-specific AS isochronous audio data endpoint descriptor (UAC2, 8 bytes).
    d.extend([8, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]);
    d
}

pub fn configuration_descriptor() -> Vec<u8> {
    let mut body = Vec::new();

    // Interface Association Descriptor (IAD): groups IF 0, 1, 2 as UAC2 Audio.
    body.extend([8, 0x0B, 0, 3, 0x01, 0x00, 0x20, 0]);

    // Interface 0: Audio Control (UAC2, protocol 0x20).
    body.extend([9, 4, 0, 0, 0, 0x01, 0x01, 0x20, 0]);

    let mut control = vec![
        // Clock Source (ID 0x10): internal programmable clock, freq RW + validity RO.
        8, 0x24, 0x0A, CLOCK_SOURCE_ID, 0x03, 0x07, 0x00, 0x00,
        // Input Terminal 1: USB Streaming from host (17 bytes).
        17, 0x24, 0x02, 1, 0x01, 0x01, 0, CLOCK_SOURCE_ID, 2, 0x03, 0x00, 0x00, 0x00, 0, 0x00,
        0x00, 0,
        // Output Terminal 2: Speaker (12 bytes, iTerminal = 4 "Playback").
        12, 0x24, 0x03, 2, 0x01, 0x03, 0, 1, CLOCK_SOURCE_ID, 0x00, 0x00, 4,
        // Input Terminal 3: Microphone (17 bytes, iTerminal = 5 "Recording").
        17, 0x24, 0x02, 3, 0x01, 0x02, 0, CLOCK_SOURCE_ID, 2, 0x03, 0x00, 0x00, 0x00, 0, 0x00,
        0x00, 5,
        // Output Terminal 4: USB Streaming to host (12 bytes).
        12, 0x24, 0x03, 4, 0x01, 0x01, 0, 3, CLOCK_SOURCE_ID, 0x00, 0x00, 0,
    ];
    // Class-specific AC Interface Header (UAC2, 9 bytes): bcdADC=0x0200, category=Desktop Speaker.
    let total = (9 + control.len()) as u16;
    body.extend([9, 0x24, 0x01, 0x00, 0x02, 0x01]);
    body.extend(total.to_le_bytes());
    body.push(0x00); // bmControls
    body.append(&mut control);

    // Playback adapts to host rate (0x09); recording is asynchronous (0x05).
    body.extend(streaming_interface(1, 1, 0x01, 0x09));
    body.extend(streaming_interface(2, 4, 0x82, 0x05));

    let mut d = vec![9, 2];
    d.extend(((9 + body.len()) as u16).to_le_bytes());
    d.extend([3, 1, 0, 0x80, 50]);
    d.extend(body);
    d
}

fn string_descriptor(index: u8, spec: &CableSpec) -> Option<Vec<u8>> {
    if index == 0 {
        return Some(vec![4, 3, 0x09, 0x04]);
    }
    let text = string_table(index, spec)?;
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut d = vec![(2 + units.len()) as u8, 3];
    d.extend(units);
    Some(d)
}

/// Encodes the UAC2 Layout 3 `RANGE` parameter block for all [`SUPPORTED_RATES`].
fn clock_rate_range() -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + SUPPORTED_RATES.len() * 12);
    out.extend((SUPPORTED_RATES.len() as u16).to_le_bytes());
    for rate in SUPPORTED_RATES {
        out.extend(rate.to_le_bytes()); // dMIN
        out.extend(rate.to_le_bytes()); // dMAX
        out.extend(0u32.to_le_bytes()); // dRES (0 = discrete)
    }
    out
}

pub fn info(busid: &str, cable: usize) -> DeviceInfo {
    DeviceInfo {
        path: format!("/faderust/usbcable/{busid}"),
        busid: busid.to_string(),
        busnum: 1,
        devnum: 2 + cable as u32,
        // High speed (USB 2.0): 125 µs microframes, required for UAC2 up to 384 kHz / 32-bit.
        speed: 3,
        vendor: VENDOR,
        product: PRODUCT,
        bcd_device: 0x0200,
        class: 0xEF,
        subclass: 0x02,
        protocol: 0x01,
        configuration_value: 1,
        configurations: 1,
        interfaces: vec![(1, 1, 0x20), (1, 2, 0x20), (1, 2, 0x20)],
    }
}

/// Outcome of a control transfer on endpoint 0.
pub enum Control {
    /// Data to return (empty for requests without a data stage).
    Done(Vec<u8>),
    /// The device does not support the request.
    Stall,
}

/// State a host can change: configuration, alternate settings, and active UAC2
/// sample rate.
pub struct State {
    /// Spec of this cable (name, serial, buffer targets).
    pub spec: CableSpec,
    pub configuration: u8,
    pub alt: [u8; 3],
    /// Active sample rate selected via UAC2 Clock Source (Hz).
    pub sample_rate: u32,
}

impl Default for State {
    fn default() -> Self {
        Self::new(CableSpec::legacy(0))
    }
}

impl State {
    pub fn new(spec: CableSpec) -> Self {
        Self {
            spec,
            configuration: 0,
            alt: [0; 3],
            sample_rate: DEFAULT_RATE,
        }
    }

    pub fn playing(&self) -> bool {
        self.alt[1] == 1
    }

    pub fn recording(&self) -> bool {
        self.alt[2] == 1
    }

    /// Handles one control request. `setup` is the 8-byte setup packet and
    /// `data` is the optional host-to-device payload (e.g. UAC2 `SET CUR`).
    pub fn control(&mut self, setup: [u8; 8], data: &[u8]) -> Control {
        let request_type = setup[0];
        let request = setup[1];
        let value = u16::from_le_bytes([setup[2], setup[3]]);
        let index = u16::from_le_bytes([setup[4], setup[5]]);
        let length = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        let device_to_host = request_type & 0x80 != 0;
        let kind = (request_type >> 5) & 3;
        let truncated = |mut d: Vec<u8>| {
            d.truncate(length);
            Control::Done(d)
        };
        match (kind, request) {
            // Standard requests.
            (0, 0x06) if device_to_host => {
                let (desc_type, number) = ((value >> 8) as u8, (value & 0xff) as u8);
                match (desc_type, number) {
                    (1, 0) => truncated(device_descriptor()),
                    (2, 0) => truncated(configuration_descriptor()),
                    (3, n) => string_descriptor(n, &self.spec).map_or(Control::Stall, truncated),
                    (6, 0) => truncated(device_qualifier_descriptor()),
                    _ => Control::Stall,
                }
            }
            (0, 0x00) => truncated(vec![0, 0]), // GET_STATUS
            // CLEAR_FEATURE / SET_FEATURE, mostly ENDPOINT_HALT: Windows
            // clears the halt of each audio endpoint before it streams.
            (0, 0x01 | 0x03) => Control::Done(Vec::new()),
            (0, 0x08) => truncated(vec![self.configuration]),
            (0, 0x09) => {
                self.configuration = value as u8;
                if value == 0 {
                    self.alt = [0; 3];
                }
                Control::Done(Vec::new())
            }
            (0, 0x0a) => truncated(vec![self.alt.get(index as usize).copied().unwrap_or(0)]),
            (0, 0x0b) => match self.alt.get_mut(index as usize) {
                Some(alt) if value <= 1 => {
                    *alt = value as u8;
                    Control::Done(Vec::new())
                }
                _ => Control::Stall,
            },
            // UAC2 class-specific requests: CUR (0x01) and RANGE (0x02).
            (1, 0x01) => {
                let entity_id = (index >> 8) as u8;
                let cs = (value >> 8) as u8;
                match (entity_id, cs, device_to_host) {
                    // CS_SAM_FREQ_CONTROL GET CUR -> 4-byte sample rate.
                    (CLOCK_SOURCE_ID, 0x01, true) => truncated(self.sample_rate.to_le_bytes().to_vec()),
                    // CS_SAM_FREQ_CONTROL SET CUR -> 4-byte sample rate.
                    (CLOCK_SOURCE_ID, 0x01, false) => {
                        if data.len() >= 4 {
                            let req_rate = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                            if SUPPORTED_RATES.contains(&req_rate) {
                                self.sample_rate = req_rate;
                                return Control::Done(Vec::new());
                            }
                            return Control::Stall;
                        }
                        Control::Done(Vec::new())
                    }
                    // CS_CLOCK_VALID_CONTROL GET CUR -> 1 (clock valid).
                    (CLOCK_SOURCE_ID, 0x02, true) => truncated(vec![1]),
                    _ => Control::Stall,
                }
            }
            (1, 0x02) if device_to_host => {
                let entity_id = (index >> 8) as u8;
                let cs = (value >> 8) as u8;
                match (entity_id, cs) {
                    // CS_SAM_FREQ_CONTROL GET RANGE -> all 8 discrete rates.
                    (CLOCK_SOURCE_ID, 0x01) => truncated(clock_rate_range()),
                    _ => Control::Stall,
                }
            }
            _ => Control::Stall,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(request_type: u8, request: u8, value: u16, index: u16, length: u16) -> [u8; 8] {
        let mut s = [0u8; 8];
        s[0] = request_type;
        s[1] = request;
        s[2..4].copy_from_slice(&value.to_le_bytes());
        s[4..6].copy_from_slice(&index.to_le_bytes());
        s[6..8].copy_from_slice(&length.to_le_bytes());
        s
    }

    #[test]
    fn configuration_length_field_matches() {
        let c = configuration_descriptor();
        assert_eq!(u16::from_le_bytes([c[2], c[3]]) as usize, c.len());
    }

    #[test]
    fn descriptors_are_well_formed() {
        let c = configuration_descriptor();
        let mut at = 0;
        while at < c.len() {
            assert!(c[at] >= 2, "descriptor at {at} has length {}", c[at]);
            at += c[at] as usize;
        }
        assert_eq!(at, c.len());
    }

    #[test]
    fn audio_control_header_covers_clock_and_terminals() {
        let c = configuration_descriptor();
        // 9 (config) + 8 (IAD) + 9 (AC interface) then the UAC2 CS header.
        let header = &c[26..];
        assert_eq!(&header[..5], &[9, 0x24, 0x01, 0x00, 0x02]);
        let total = u16::from_le_bytes([header[6], header[7]]) as usize;
        // 9 (header) + 8 (clock) + 17 (IT1) + 12 (OT2) + 17 (IT3) + 12 (OT4)
        assert_eq!(total, 9 + 8 + 17 + 12 + 17 + 12);
    }

    #[test]
    fn host_can_read_descriptors_and_select_streams() {
        let mut s = State::default();
        let Control::Done(d) = s.control(setup(0x80, 6, 0x0100, 0, 18), &[]) else {
            panic!("stalled");
        };
        assert_eq!(d, device_descriptor());
        let Control::Done(d) = s.control(setup(0x80, 6, 0x0200, 0, 9), &[]) else {
            panic!("stalled");
        };
        assert_eq!(d.len(), 9);
        s.control(setup(0, 9, 1, 0, 0), &[]);
        assert_eq!(s.configuration, 1);
        s.control(setup(1, 11, 1, 1, 0), &[]);
        s.control(setup(1, 11, 1, 2, 0), &[]);
        assert!(s.playing() && s.recording());
        s.control(setup(1, 11, 0, 1, 0), &[]);
        assert!(!s.playing() && s.recording());
    }

    #[test]
    fn uac2_clock_source_range_and_rate_selection() {
        let mut s = State::default();
        assert_eq!(s.sample_rate, DEFAULT_RATE);

        // GET RANGE on Clock Source 0x10, CS_SAM_FREQ_CONTROL (0x01).
        let idx = u16::from(CLOCK_SOURCE_ID) << 8;
        let Control::Done(range) = s.control(setup(0xA1, 0x02, 0x0100, idx, 256), &[]) else {
            panic!("RANGE stalled");
        };
        assert_eq!(u16::from_le_bytes([range[0], range[1]]) as usize, SUPPORTED_RATES.len());
        assert_eq!(range.len(), 2 + SUPPORTED_RATES.len() * 12);

        // SET CUR to 384 kHz.
        let Control::Done(_) = s.control(
            setup(0x21, 0x01, 0x0100, idx, 4),
            &384_000u32.to_le_bytes(),
        ) else {
            panic!("SET CUR 384 kHz stalled");
        };
        assert_eq!(s.sample_rate, 384_000);

        // GET CUR returns 384 kHz.
        let Control::Done(cur) = s.control(setup(0xA1, 0x01, 0x0100, idx, 4), &[]) else {
            panic!("GET CUR stalled");
        };
        assert_eq!(cur, 384_000u32.to_le_bytes());

        // Unsupported rate stalls.
        assert!(matches!(
            s.control(setup(0x21, 0x01, 0x0100, idx, 4), &12_345u32.to_le_bytes()),
            Control::Stall
        ));
        assert_eq!(s.sample_rate, 384_000);

        // Clock validity returns 1.
        let Control::Done(valid) = s.control(setup(0xA1, 0x01, 0x0200, idx, 1), &[]) else {
            panic!("GET CUR validity stalled");
        };
        assert_eq!(valid, vec![1]);
    }

    #[test]
    fn host_can_clear_an_endpoint_halt() {
        let mut s = State::default();
        assert!(matches!(
            s.control(setup(0x02, 1, 0, 1, 0), &[]),
            Control::Done(d) if d.is_empty()
        ));
    }

    #[test]
    fn unknown_requests_stall() {
        let mut s = State::default();
        assert!(matches!(
            s.control(setup(0x80, 6, 0x0900, 0, 10), &[]),
            Control::Stall
        ));
        assert!(matches!(
            s.control(setup(1, 11, 1, 9, 0), &[]),
            Control::Stall
        ));
    }

    #[test]
    fn custom_names_change_usb_serial_hash() {
        let a = CableSpec::new("Faderust Music", 0, 20, 60);
        let b = CableSpec::new("Faderust Game", 0, 4, 16);
        assert_ne!(a.serial, b.serial);
        let text = |d: Vec<u8>| {
            let units: Vec<u16> = d[2..]
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&units).unwrap()
        };
        assert_eq!(text(string_descriptor(2, &a).unwrap()), "Faderust Music");
        assert_eq!(text(string_descriptor(3, &a).unwrap()), a.serial);
    }
}
