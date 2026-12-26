//! User configuration, stored as TOML in the app's config directory.

use std::fs;
use std::io;
use std::path::Path;

use faderust_engine::{
    DuckSettings, EqBand as EngineEqBand, FxSettings, OutputFxSettings,
    RecordFormat as EngineRecordFormat, EQ_BANDS,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputEntry {
    pub label: String,
    /// Device id or part of its name.
    pub device: String,
    #[serde(default)]
    pub fx: Fx,
    /// Lowers this input while another one is loud.
    #[serde(default)]
    pub duck: Duck,
    /// Silences the input everywhere without touching its routing.
    #[serde(default)]
    pub muted: bool,
}

/// Input effects, see [`faderust_engine::FxSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Fx {
    /// RNNoise noise suppression (48 kHz devices only).
    pub denoise: bool,
    /// Share of the noise suppression, 0…1 (1 = fully).
    pub denoise_amount: f32,
    /// High-pass corner in Hz, 0 = off.
    pub low_cut_hz: f32,
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
    pub gate: bool,
    pub gate_db: f32,
    pub echo: bool,
    pub echo_ms: f32,
    pub echo_feedback: f32,
    pub echo_mix: f32,
    pub comp: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,
    pub limiter: bool,
    pub limiter_ceiling_db: f32,
    pub reverb: bool,
    pub reverb_room: f32,
    pub reverb_damp: f32,
    pub reverb_mix: f32,
    pub pan: f32,
}

impl Default for Fx {
    fn default() -> Self {
        FxSettings::default().into()
    }
}

impl From<FxSettings> for Fx {
    fn from(s: FxSettings) -> Self {
        Self {
            denoise: s.denoise,
            denoise_amount: s.denoise_amount,
            low_cut_hz: s.low_cut_hz,
            low_db: s.low_db,
            mid_db: s.mid_db,
            high_db: s.high_db,
            gate: s.gate,
            gate_db: s.gate_db,
            echo: s.echo,
            echo_ms: s.echo_ms,
            echo_feedback: s.echo_feedback,
            echo_mix: s.echo_mix,
            comp: s.comp,
            comp_threshold_db: s.comp_threshold_db,
            comp_ratio: s.comp_ratio,
            comp_attack_ms: s.comp_attack_ms,
            comp_release_ms: s.comp_release_ms,
            comp_makeup_db: s.comp_makeup_db,
            limiter: s.limiter,
            limiter_ceiling_db: s.limiter_ceiling_db,
            reverb: s.reverb,
            reverb_room: s.reverb_room,
            reverb_damp: s.reverb_damp,
            reverb_mix: s.reverb_mix,
            pan: s.pan,
        }
    }
}

impl From<Fx> for FxSettings {
    fn from(f: Fx) -> Self {
        Self {
            denoise: f.denoise,
            denoise_amount: f.denoise_amount,
            low_cut_hz: f.low_cut_hz,
            low_db: f.low_db,
            mid_db: f.mid_db,
            high_db: f.high_db,
            gate: f.gate,
            gate_db: f.gate_db,
            echo: f.echo,
            echo_ms: f.echo_ms,
            echo_feedback: f.echo_feedback,
            echo_mix: f.echo_mix,
            comp: f.comp,
            comp_threshold_db: f.comp_threshold_db,
            comp_ratio: f.comp_ratio,
            comp_attack_ms: f.comp_attack_ms,
            comp_release_ms: f.comp_release_ms,
            comp_makeup_db: f.comp_makeup_db,
            limiter: f.limiter,
            limiter_ceiling_db: f.limiter_ceiling_db,
            reverb: f.reverb,
            reverb_room: f.reverb_room,
            reverb_damp: f.reverb_damp,
            reverb_mix: f.reverb_mix,
            pan: f.pan,
        }
    }
}

/// One parametric EQ band of an output bus, see [`faderust_engine::EqBand`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqBand {
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl From<EngineEqBand> for EqBand {
    fn from(b: EngineEqBand) -> Self {
        Self {
            freq_hz: b.freq_hz,
            gain_db: b.gain_db,
            q: b.q,
        }
    }
}

impl From<EqBand> for EngineEqBand {
    fn from(b: EqBand) -> Self {
        Self {
            freq_hz: b.freq_hz,
            gain_db: b.gain_db,
            q: b.q,
        }
    }
}

/// Output bus processing, see [`faderust_engine::OutputFxSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutputFx {
    pub eq_enabled: bool,
    pub eq: [EqBand; EQ_BANDS],
    pub comp_amount: f32,
    pub limiter: bool,
    pub limiter_ceiling_db: f32,
    pub delay_ms: f32,
}

impl Default for OutputFx {
    fn default() -> Self {
        OutputFxSettings::default().into()
    }
}

impl From<OutputFxSettings> for OutputFx {
    fn from(s: OutputFxSettings) -> Self {
        Self {
            eq_enabled: s.eq_enabled,
            eq: s.eq.map(Into::into),
            comp_amount: s.comp_amount,
            limiter: s.limiter,
            limiter_ceiling_db: s.limiter_ceiling_db,
            delay_ms: s.delay_ms,
        }
    }
}

impl From<OutputFx> for OutputFxSettings {
    fn from(f: OutputFx) -> Self {
        Self {
            eq_enabled: f.eq_enabled,
            eq: f.eq.map(Into::into),
            comp_amount: f.comp_amount,
            limiter: f.limiter,
            limiter_ceiling_db: f.limiter_ceiling_db,
            delay_ms: f.delay_ms,
        }
    }
}

/// Ducking, see [`faderust_engine::DuckSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Duck {
    /// Index of the input that lowers this one; none = off.
    pub trigger: Option<usize>,
    pub threshold_db: f32,
    pub amount_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
}

impl Default for Duck {
    fn default() -> Self {
        DuckSettings::default().into()
    }
}

impl From<DuckSettings> for Duck {
    fn from(s: DuckSettings) -> Self {
        Self {
            trigger: s.trigger,
            threshold_db: s.threshold_db,
            amount_db: s.amount_db,
            attack_ms: s.attack_ms,
            release_ms: s.release_ms,
        }
    }
}

impl From<Duck> for DuckSettings {
    fn from(d: Duck) -> Self {
        Self {
            trigger: d.trigger,
            threshold_db: d.threshold_db,
            amount_db: d.amount_db,
            attack_ms: d.attack_ms,
            release_ms: d.release_ms,
        }
    }
}

fn default_true() -> bool {
    true
}

/// How an auto-routing rule matches a running audio program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum RuleMatch {
    /// Exact executable name, case-insensitive (e.g. `discord.exe`).
    Exe(String),
    /// Simple wildcard (`*`) or substring match against exe name or full path (e.g. `*steamapps*`).
    Pattern(String),
    /// Automatically matches the currently active (or Alt-Tab sticky) fullscreen/library game.
    ActiveGame,
}

impl RuleMatch {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Exe(_) => "EXE",
            Self::Pattern(_) => "PATH",
            Self::ActiveGame => "ACTIVE GAME",
        }
    }

    pub fn display_value(&self) -> String {
        match self {
            Self::Exe(v) | Self::Pattern(v) => v.clone(),
            Self::ActiveGame => "Fullscreen / Game Library".into(),
        }
    }
}

/// Rule routing matching programs into a virtual category strip (`group:<id>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingRule {
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub matcher: RuleMatch,
    /// Target group input device id, e.g. `group:voice`, `group:music`, `group:game`.
    pub target_group: String,
}

/// Condition that automatically activates a scene profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum SceneTrigger {
    /// Activates when this executable has an active audio session (case-insensitive).
    Exe(String),
    /// Activates while an active/sticky game is detected.
    ActiveGame,
}

impl SceneTrigger {
    pub fn badge(&self) -> String {
        match self {
            Self::Exe(exe) => format!("AUTO: {exe}"),
            Self::ActiveGame => "AUTO: Active Game".into(),
        }
    }
}

/// A named scene / preset: fader positions, mutes, masters, optional FX, and auto-switch triggers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub name: String,
    /// `gains[input][output]`, like [`Config::gains`].
    pub gains: Vec<Vec<Gain>>,
    #[serde(default)]
    pub input_mutes: Vec<bool>,
    #[serde(default)]
    pub output_masters: Vec<Gain>,
    /// When true, loading this scene also applies `input_fx` and `output_fx`.
    #[serde(default)]
    pub include_fx: bool,
    #[serde(default)]
    pub input_fx: Vec<Fx>,
    #[serde(default)]
    pub output_fx: Vec<OutputFx>,
    #[serde(default)]
    pub auto_triggers: Vec<SceneTrigger>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputEntry {
    pub label: String,
    /// Device id or part of its name.
    pub device: String,
    #[serde(default = "default_buffer_ms")]
    pub buffer_ms: u32,
    /// Master fader of the whole output.
    #[serde(default)]
    pub master: Gain,
    /// Seconds of silence before a Bluetooth output is released for
    /// multipoint; 0 keeps it open.
    #[serde(default = "default_release_secs", alias = "releaseAfterS")]
    pub release_secs: u32,
    /// Per-output processing: 6-band EQ, limiter, sync delay.
    #[serde(default)]
    pub fx: OutputFx,
    /// Open this output in WASAPI Exclusive Mode (auto-falls back to Shared Mode
    /// if Exclusive cannot be opened).
    #[serde(default)]
    pub exclusive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Gain {
    pub db: f32,
    pub muted: bool,
}

impl Default for Gain {
    fn default() -> Self {
        Self {
            db: 0.0,
            muted: false,
        }
    }
}

/// Output file format for recordings, see [`faderust_engine::RecordFormat`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordFormat {
    #[default]
    WavF32,
    WavI24,
    WavI16,
    AiffI16,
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

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::WavF32 => "WAV 32F",
            Self::WavI24 => "WAV 24",
            Self::WavI16 => "WAV 16",
            Self::AiffI16 => "AIFF 16",
            Self::AiffI24 => "AIFF 24",
        }
    }
}

impl From<EngineRecordFormat> for RecordFormat {
    fn from(f: EngineRecordFormat) -> Self {
        match f {
            EngineRecordFormat::WavF32 => Self::WavF32,
            EngineRecordFormat::WavI24 => Self::WavI24,
            EngineRecordFormat::WavI16 => Self::WavI16,
            EngineRecordFormat::AiffI16 => Self::AiffI16,
            EngineRecordFormat::AiffI24 => Self::AiffI24,
        }
    }
}

impl From<RecordFormat> for EngineRecordFormat {
    fn from(f: RecordFormat) -> Self {
        match f {
            RecordFormat::WavF32 => Self::WavF32,
            RecordFormat::WavI24 => Self::WavI24,
            RecordFormat::WavI16 => Self::WavI16,
            RecordFormat::AiffI16 => Self::AiffI16,
            RecordFormat::AiffI24 => Self::AiffI24,
        }
    }
}

/// Performance / quality profile for a virtual USB audio cable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CableProfile {
    /// Game: minimal ring buffer (4 ms) + fast low-latency resampler.
    LowLatency,
    /// Media / Voice: balanced ring buffer (10 ms) + standard resampler.
    #[default]
    Balanced,
    /// Music / Hi-Res: generous ring buffer (20 ms) + 256-tap HQ Sinc resampler.
    HiRes,
    /// User-defined buffer and resampler settings.
    Custom,
}

impl std::fmt::Display for CableProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LowLatency => f.write_str("Low Latency"),
            Self::Balanced => f.write_str("Balanced"),
            Self::HiRes => f.write_str("Hi-Res"),
            Self::Custom => f.write_str("Custom"),
        }
    }
}

/// Per-lane resampler quality for a virtual cable input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResamplerQuality {
    /// Low-latency polynomial (Cubic/Septic) even across sample-rate changes.
    Fast,
    /// Polynomial for same-rate drift, 256-tap Sinc for rate changes.
    #[default]
    Standard,
    /// Full 256-tap Sinc everywhere.
    HqSinc,
}

impl std::fmt::Display for ResamplerQuality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fast => f.write_str("Fast"),
            Self::Standard => f.write_str("Standard"),
            Self::HqSinc => f.write_str("HQ Sinc"),
        }
    }
}

impl From<ResamplerQuality> for faderust_engine::ResamplerQuality {
    fn from(q: ResamplerQuality) -> Self {
        match q {
            ResamplerQuality::Fast => Self::Fast,
            ResamplerQuality::Standard => Self::Standard,
            ResamplerQuality::HqSinc => Self::HqSinc,
        }
    }
}

/// Configuration for one UAC2 High-Speed virtual audio cable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CableConfig {
    /// Custom cable name (normalized to start with `"Faderust "`, e.g. `"Faderust Music"`).
    pub name: String,
    #[serde(default)]
    pub profile: CableProfile,
    /// Custom target ring buffer in ms (used when `profile == Custom`).
    #[serde(default)]
    pub buffer_ms: Option<u16>,
    /// Custom resampler quality (used when `profile == Custom`).
    #[serde(default)]
    pub resampler: Option<ResamplerQuality>,
    /// Enables Smart Direct / Auto-Rate bit-perfect passthrough when routed solo
    /// to a WASAPI Exclusive output (with 0 dB gain and bypassed FX).
    #[serde(default)]
    pub direct_mode: bool,
}

impl CableConfig {
    /// Normalizes a user-entered cable name to start with `"Faderust "` and
    /// strips parentheses so Windows endpoint parsing stays unambiguous.
    pub fn normalize_name(raw: &str, index: usize) -> String {
        let cleaned: String = raw
            .chars()
            .filter(|&c| c != '(' && c != ')')
            .collect::<String>()
            .trim()
            .to_string();
        if cleaned.is_empty() {
            return faderust_usbcable::device::product_name(index);
        }
        if cleaned.len() >= 9 && cleaned[..9].eq_ignore_ascii_case("faderust ") {
            let suffix = cleaned[9..].trim();
            if suffix.is_empty() {
                faderust_usbcable::device::product_name(index)
            } else {
                format!("Faderust {suffix}")
            }
        } else if cleaned.eq_ignore_ascii_case("faderust") {
            faderust_usbcable::device::product_name(index)
        } else {
            format!("Faderust {cleaned}")
        }
    }

    pub fn effective_buffer_ms(&self) -> (u16, u16) {
        let target = match self.profile {
            CableProfile::LowLatency => 4,
            CableProfile::Balanced => 10,
            CableProfile::HiRes => 20,
            CableProfile::Custom => self.buffer_ms.unwrap_or(10).clamp(2, 100),
        };
        let max = match self.profile {
            CableProfile::LowLatency => 16,
            CableProfile::Balanced => 40,
            CableProfile::HiRes => 60,
            CableProfile::Custom => (target.saturating_mul(3)).clamp(12, 200),
        };
        (target, max)
    }

    pub fn effective_resampler(&self) -> ResamplerQuality {
        match self.profile {
            CableProfile::LowLatency => ResamplerQuality::Fast,
            CableProfile::Balanced => ResamplerQuality::Standard,
            CableProfile::HiRes => ResamplerQuality::HqSinc,
            CableProfile::Custom => self.resampler.unwrap_or(ResamplerQuality::Standard),
        }
    }

    pub fn to_spec(&self, index: usize) -> faderust_usbcable::device::CableSpec {
        let name = Self::normalize_name(&self.name, index);
        let (target_ms, max_ms) = self.effective_buffer_ms();
        faderust_usbcable::device::CableSpec::new(name, index, target_ms, max_ms)
    }

    /// Four starter presets for fresh virtual cable setups.
    pub fn starter_presets() -> Vec<Self> {
        vec![
            Self {
                name: "Faderust Game".into(),
                profile: CableProfile::LowLatency,
                buffer_ms: None,
                resampler: None,
                direct_mode: false,
            },
            Self {
                name: "Faderust Music".into(),
                profile: CableProfile::HiRes,
                buffer_ms: None,
                resampler: None,
                direct_mode: true,
            },
            Self {
                name: "Faderust Media".into(),
                profile: CableProfile::Balanced,
                buffer_ms: None,
                resampler: None,
                direct_mode: false,
            },
            Self {
                name: "Faderust Voice".into(),
                profile: CableProfile::Balanced,
                buffer_ms: None,
                resampler: None,
                direct_mode: false,
            },
        ]
    }
}

impl Config {
    /// Returns the active list of virtual cable configurations.
    /// - If `self.cables` is populated, returns a normalized copy (1..=MAX_CABLES).
    /// - Otherwise, if legacy `usb_cables > 1` or `usb_cable` is already on,
    ///   synthesizes legacy numbered cables so existing installs keep working.
    /// - Otherwise returns the 4 starter presets (Game, Music, Media, Voice).
    pub fn resolved_cables(&self) -> Vec<CableConfig> {
        let max = faderust_usbcable::device::MAX_CABLES;
        if !self.cables.is_empty() {
            return self
                .cables
                .iter()
                .take(max)
                .enumerate()
                .map(|(i, c)| {
                    let mut c = c.clone();
                    c.name = CableConfig::normalize_name(&c.name, i);
                    c
                })
                .collect();
        }
        if self.usb_cable || self.usb_cables > 1 {
            let count = (self.usb_cables as usize).clamp(1, max);
            return (0..count)
                .map(|i| CableConfig {
                    name: faderust_usbcable::device::product_name(i),
                    profile: CableProfile::Balanced,
                    buffer_ms: None,
                    resampler: None,
                    direct_mode: false,
                })
                .collect();
        }
        CableConfig::starter_presets()
    }

    /// Converts [`Self::resolved_cables`] into USB/IP [`CableSpec`] descriptors.
    pub fn cable_specs(&self) -> Vec<faderust_usbcable::device::CableSpec> {
        self.resolved_cables()
            .iter()
            .enumerate()
            .map(|(i, c)| c.to_spec(i))
            .collect()
    }

    /// Finds the configured cable matching an audio device name (e.g.
    /// `"Microphone (Faderust Music)"`).
    pub fn cable_for_device(&self, device_name: &str) -> Option<CableConfig> {
        let tag = crate::names::own_cable(device_name)?;
        self.resolved_cables()
            .into_iter()
            .find(|c| c.name.eq_ignore_ascii_case(&tag))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub inputs: Vec<InputEntry>,
    #[serde(default)]
    pub outputs: Vec<OutputEntry>,
    /// `gains[input][output]`.
    #[serde(default)]
    pub gains: Vec<Vec<Gain>>,
    #[serde(default)]
    pub presets: Vec<Preset>,
    /// Runs Faderust's own USB cable, see [`crate::cable`].
    #[serde(default)]
    pub usb_cable: bool,
    /// Legacy count of USB cables (1 to 8; 0 counts as 1). Retained for
    /// backwards compatibility with older config files.
    #[serde(default)]
    pub usb_cables: u8,
    /// Configured virtual cables with custom names, latency/resampler profiles,
    /// and optional Direct/Auto-Rate bit-perfect mode.
    #[serde(default)]
    pub cables: Vec<CableConfig>,
    /// Sounds of the soundboard, see [`faderust_engine::soundboard`].
    #[serde(default)]
    pub sounds: Vec<Sound>,
    /// Default directory for recordings (empty = ask every time / default).
    #[serde(default)]
    pub record_dir: String,
    /// File format used for new output & multitrack recordings.
    #[serde(default)]
    pub record_format: RecordFormat,
    /// Use full 256-tap Sinc resampling for same-rate drift correction.
    #[serde(default)]
    pub hq_drift: bool,
    /// Automatic per-app routing rules targeting `group:<id>` strips.
    #[serde(default)]
    pub routing_rules: Vec<RoutingRule>,
    /// Auto-park matched apps onto a quiet Faderust Cable to avoid double audio.
    #[serde(default = "default_true")]
    pub auto_park_routed: bool,
    /// Currently active scene/preset name, if any.
    #[serde(default)]
    pub active_scene: Option<String>,
    /// Scene to return to when an auto-switched trigger exits.
    #[serde(default)]
    pub default_scene: Option<String>,
    /// Automatically switch scenes based on `Preset::auto_triggers`.
    #[serde(default)]
    pub auto_switch_scenes: bool,
    /// Enable the ultra-lightweight LAN Mobile Web Remote (PWA + WebSocket on port 47812).
    #[serde(default)]
    pub mobile_remote: bool,
}

/// One button of the soundboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub name: String,
    /// Path of the WAV or MP3 file.
    pub path: String,
}

/// Resizes `gains` to `inputs` × `outputs` (new pairs at 0 dB) and clamps.
fn fit_gains(gains: &mut Vec<Vec<Gain>>, inputs: usize, outputs: usize) {
    gains.resize_with(inputs, Vec::new);
    for row in gains {
        row.resize_with(outputs, Gain::default);
        for g in row {
            if !g.db.is_finite() {
                g.db = -120.0;
            }
            g.db = g.db.clamp(-120.0, 24.0);
        }
    }
}

fn default_buffer_ms() -> u32 {
    60
}

fn default_release_secs() -> u32 {
    30
}

/// Buffers below this underrun constantly; above it latency gets silly.
pub const BUFFER_RANGE: std::ops::RangeInclusive<u32> = 10..=500;

impl Config {
    /// Sizes the gain matrices to the device lists and clamps values.
    pub fn normalized(mut self) -> Self {
        let (inputs, outputs) = (self.inputs.len(), self.outputs.len());
        fit_gains(&mut self.gains, inputs, outputs);
        for p in &mut self.presets {
            fit_gains(&mut p.gains, inputs, outputs);
        }
        let n = self.inputs.len();
        for (index, i) in self.inputs.iter_mut().enumerate() {
            i.fx = FxSettings::from(i.fx).sanitized().into();
            i.duck = DuckSettings::from(i.duck).sanitized().into();
            // A trigger that no longer exists, or the input itself, is off.
            i.duck.trigger = i.duck.trigger.filter(|t| *t < n && *t != index);
        }
        for o in &mut self.outputs {
            o.buffer_ms = o
                .buffer_ms
                .clamp(*BUFFER_RANGE.start(), *BUFFER_RANGE.end());
            o.release_secs = o.release_secs.min(3600);
            o.fx = OutputFxSettings::from(o.fx).sanitized().into();
        }
        self
    }

    /// Fixes the ducking triggers after input `removed` was taken out.
    pub fn duck_after_remove(&mut self, removed: usize) {
        for i in &mut self.inputs {
            i.duck.trigger = match i.duck.trigger {
                Some(t) if t == removed => None,
                Some(t) if t > removed => Some(t - 1),
                t => t,
            };
        }
    }

    /// Fixes the ducking triggers after inputs `a` and `b` swapped places.
    pub fn duck_after_swap(&mut self, a: usize, b: usize) {
        for i in &mut self.inputs {
            i.duck.trigger = match i.duck.trigger {
                Some(t) if t == a => Some(b),
                Some(t) if t == b => Some(a),
                t => t,
            };
        }
    }

    /// Stores the current faders as preset `name`, replacing one of that name.
    pub fn save_preset(&mut self, name: &str) {
        self.save_scene(name, true, Vec::new());
    }

    /// Stores the current mixer state as a named scene profile.
    pub fn save_scene(&mut self, name: &str, include_fx: bool, auto_triggers: Vec<SceneTrigger>) {
        let preset = Preset {
            name: name.to_string(),
            gains: self.gains.clone(),
            input_mutes: self.inputs.iter().map(|i| i.muted).collect(),
            output_masters: self.outputs.iter().map(|o| o.master).collect(),
            include_fx,
            input_fx: if include_fx {
                self.inputs.iter().map(|i| i.fx).collect()
            } else {
                Vec::new()
            },
            output_fx: if include_fx {
                self.outputs.iter().map(|o| o.fx).collect()
            } else {
                Vec::new()
            },
            auto_triggers,
        };
        match self.presets.iter_mut().find(|p| p.name == name) {
            Some(p) => *p = preset,
            None => self.presets.push(preset),
        }
        self.active_scene = Some(name.to_string());
    }

    /// Sets the faders (and mutes, masters, optional FX) from scene/preset `name`.
    /// Returns false if there is no scene with that name.
    pub fn load_preset(&mut self, name: &str) -> bool {
        let Some(p) = self.presets.iter().find(|p| p.name == name).cloned() else {
            return false;
        };
        self.gains = p.gains;
        fit_gains(&mut self.gains, self.inputs.len(), self.outputs.len());
        for (i, muted) in p.input_mutes.iter().enumerate() {
            if let Some(input) = self.inputs.get_mut(i) {
                input.muted = *muted;
            }
        }
        for (o, master) in p.output_masters.iter().enumerate() {
            if let Some(output) = self.outputs.get_mut(o) {
                output.master = *master;
            }
        }
        if p.include_fx {
            for (i, fx) in p.input_fx.iter().enumerate() {
                if let Some(input) = self.inputs.get_mut(i) {
                    input.fx = FxSettings::from(*fx).sanitized().into();
                }
            }
            for (o, fx) in p.output_fx.iter().enumerate() {
                if let Some(output) = self.outputs.get_mut(o) {
                    output.fx = OutputFxSettings::from(*fx).sanitized().into();
                }
            }
        }
        self.active_scene = Some(name.to_string());
        true
    }

    /// Adds a finished preset (from an import), replacing one of that name.
    pub fn put_preset(&mut self, preset: Preset) {
        match self.presets.iter_mut().find(|p| p.name == preset.name) {
            Some(p) => *p = preset,
            None => self.presets.push(preset),
        }
    }

    pub fn delete_preset(&mut self, name: &str) {
        self.presets.retain(|p| p.name != name);
        if self.active_scene.as_deref() == Some(name) {
            self.active_scene = None;
        }
        if self.default_scene.as_deref() == Some(name) {
            self.default_scene = None;
        }
    }

    pub fn load(path: &Path) -> io::Result<Option<Self>> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str::<Config>(&text)
                .map(|c| Some(c.normalized()))
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes atomically, so a crash never leaves half a file.
    /// Vor dem Überschreiben wird die vorhandene Config neben der Originaldatei
    /// als `config.toml.bak` gesichert (Issue #91), damit ein Konfigurations-
    /// Bruch rückgängig gemacht werden kann.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        // Bestehende Config vor dem Überschreiben sichern.
        if path.exists() {
            let bak = path.with_extension("toml.bak");
            fs::copy(path, &bak)?;
        }
        fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Config {
        Config {
            inputs: vec![InputEntry {
                label: "Mikro".into(),
                device: "USB".into(),
                fx: Fx::default(),
                duck: Duck::default(),
                muted: false,
            }],
            outputs: vec![
                OutputEntry {
                    label: "PS5".into(),
                    device: "USB Sound".into(),
                    buffer_ms: 30,
                    master: Default::default(),
                    release_secs: 30,
                    fx: OutputFx::default(),
                    exclusive: false,
                },
                OutputEntry {
                    label: "Kopfhörer".into(),
                    device: "Buds".into(),
                    buffer_ms: 80,
                    master: Default::default(),
                    release_secs: 30,
                    fx: OutputFx::default(),
                    exclusive: false,
                },
            ],
            gains: vec![],
            presets: vec![],
            usb_cable: false,
            usb_cables: 1,
            cables: Vec::new(),
            sounds: Vec::new(),
            record_dir: String::new(),
            record_format: RecordFormat::default(),
            hq_drift: false,
            routing_rules: Vec::new(),
            auto_park_routed: true,
            active_scene: None,
            default_scene: None,
            auto_switch_scenes: false,
            mobile_remote: false,
        }
        .normalized()
    }

    #[test]
    fn normalizes_gain_matrix() {
        let mut c = sample();
        assert_eq!(c.gains, vec![vec![Gain::default(); 2]]);
        c.gains[0][1].db = f32::NAN;
        c.outputs[0].buffer_ms = 1;
        c.inputs.push(c.inputs[0].clone());
        let c = c.normalized();
        assert_eq!(c.gains.len(), 2);
        assert_eq!(c.gains[0][1].db, -120.0);
        assert_eq!(c.outputs[0].buffer_ms, 10);
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = std::env::temp_dir().join(format!("faderust-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = sample();
        c.gains[0][0] = Gain {
            db: -6.5,
            muted: true,
        };
        c.inputs[0].fx.gate = true;
        c.inputs[0].fx.low_cut_hz = 80.0;
        c.inputs[0].fx.comp = true;
        c.inputs[0].fx.comp_threshold_db = -18.0;
        c.inputs[0].fx.comp_ratio = 6.0;
        c.inputs[0].fx.limiter = true;
        c.inputs[0].fx.limiter_ceiling_db = -0.5;
        c.inputs[0].fx.reverb = true;
        c.inputs[0].fx.reverb_room = 0.7;
        c.inputs[0].fx.pan = -0.25;
        c.outputs[0].fx.eq_enabled = true;
        c.outputs[0].fx.eq[2].gain_db = 3.5;
        c.outputs[0].fx.limiter = true;
        c.outputs[0].fx.delay_ms = 42.0;
        c.record_dir = "C:\\Recordings".into();
        c.record_format = RecordFormat::AiffI24;
        c.save_preset("Abend");
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), Some(c));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_creates_backup_of_previous_config() {
        let dir = std::env::temp_dir().join(format!("faderust-test-bak-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = sample();
        c.save(&path).unwrap();
        // Erste Speicherung: noch nichts zu sichern, also kein Backup.
        assert!(!path.with_extension("toml.bak").exists());

        c.gains[0][0] = Gain {
            db: -6.5,
            muted: true,
        };
        c.save(&path).unwrap();
        // Zweite Speicherung: altes config.toml muss als .bak daneben liegen.
        let bak = path.with_extension("toml.bak");
        assert!(bak.exists());
        let back: Config = Config::load(&bak).unwrap().unwrap();
        assert_eq!(back.gains[0][0], Gain::default());
        // Aktuelle Datei hat den neuen Wert.
        let current = Config::load(&path).unwrap().unwrap();
        assert_eq!(current.gains[0][0].db, -6.5);
        assert!(current.gains[0][0].muted);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_program_keeps_its_fader_routing_and_effects_while_closed() {
        // A program is an input like any other: its strip lives in the file,
        // so a restarted Discord comes back with what it had.
        let dir = std::env::temp_dir().join(format!("faderust-test3-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut c = sample();
        c.inputs.push(InputEntry {
            label: "Discord".into(),
            device: "app:discord.exe".into(),
            fx: Fx {
                denoise: true,
                ..Fx::default()
            },
            duck: Duck::default(),
            muted: true,
        });
        let c = c.normalized();
        let row = c.inputs.len() - 1;
        let mut c = c;
        c.gains[row][0] = Gain {
            db: -9.0,
            muted: false,
        };
        c.gains[row][1] = Gain {
            db: 0.0,
            muted: true,
        };
        c.save(&path).unwrap();

        let back = Config::load(&path).unwrap().unwrap();
        assert_eq!(back.inputs[row].device, "app:discord.exe");
        assert!(back.inputs[row].muted && back.inputs[row].fx.denoise);
        assert_eq!(back.gains[row][0].db, -9.0);
        assert!(back.gains[row][1].muted);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_file_is_none_and_garbage_is_error() {
        let dir = std::env::temp_dir().join(format!("faderust-test2-{}", std::process::id()));
        let path = dir.join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), None);
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "inputs = 5").unwrap();
        assert!(Config::load(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn presets_save_load_and_follow_device_lists() {
        let mut c = sample();
        c.gains[0][1].db = -10.0;
        c.save_preset("Zocken");
        c.gains[0][1].db = 0.0;
        c.save_preset("Zocken");
        assert_eq!(c.presets.len(), 1);
        c.gains[0][1].db = 3.0;
        assert!(c.load_preset("Zocken"));
        assert_eq!(c.gains[0][1].db, 0.0);
        assert!(!c.load_preset("Nix"));

        // A new output gets 0 dB in the preset too.
        c.outputs.push(c.outputs[0].clone());
        let mut c = c.normalized();
        assert_eq!(c.presets[0].gains[0].len(), 3);
        c.delete_preset("Zocken");
        assert!(c.presets.is_empty());
    }

    #[test]
    fn fills_defaults() {
        let c: Config = toml::from_str("[[outputs]]\nlabel = \"A\"\ndevice = \"x\"\n").unwrap();
        assert_eq!(c.outputs[0].buffer_ms, 60);
        assert_eq!(c.outputs[0].release_secs, 30);
        assert_eq!(c.outputs[0].master, Gain::default());
        assert!(c.inputs.is_empty());
        let c: Config =
            toml::from_str("[[inputs]]\nlabel = \"A\"\ndevice = \"x\"\n[inputs.fx]\ngate = true\n")
                .unwrap();
        assert!(c.inputs[0].fx.gate);
        assert_eq!(c.inputs[0].fx.gate_db, -45.0);
        // Files from before the noise suppression have none.
        assert!(!c.inputs[0].fx.denoise);
        // 0.3.8 had a per-output setting; old files still load.
        let c: Config =
            toml::from_str("[[outputs]]\nlabel = \"A\"\ndevice = \"x\"\nreleaseAfterS = 45\n")
                .unwrap();
        assert_eq!(c.outputs[0].device, "x");
        assert_eq!(c.outputs[0].release_secs, 45);
    }

    #[test]
    fn duck_survives_save_and_drops_dead_triggers() {
        let mut c = sample();
        c.inputs.push(c.inputs[0].clone());
        c.inputs.push(c.inputs[0].clone());
        c.inputs[0].duck.trigger = Some(1);
        c.inputs[1].duck.trigger = Some(1); // itself
        c.inputs[2].duck.trigger = Some(7); // gone
        let c = c.normalized();
        assert_eq!(c.inputs[0].duck.trigger, Some(1));
        assert_eq!(c.inputs[1].duck.trigger, None);
        assert_eq!(c.inputs[2].duck.trigger, None);
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.inputs[0].duck, c.inputs[0].duck);
    }

    #[test]
    fn duck_follows_removed_and_swapped_inputs() {
        let mut c = sample();
        for _ in 0..2 {
            c.inputs.push(c.inputs[0].clone());
        }
        c.inputs[0].duck.trigger = Some(2);
        c.inputs[1].duck.trigger = Some(1);
        c.duck_after_swap(1, 2);
        assert_eq!(c.inputs[0].duck.trigger, Some(1));
        assert_eq!(c.inputs[1].duck.trigger, Some(2));
        c.duck_after_remove(1);
        assert_eq!(c.inputs[0].duck.trigger, None);
        assert_eq!(c.inputs[1].duck.trigger, Some(1));
    }

    #[test]
    fn routing_rules_and_scenes_round_trip_and_load_legacy() {
        // Legacy preset TOML without scene fields loads cleanly.
        let legacy: Config = toml::from_str(
            "[[inputs]]\nlabel = \"Mic\"\ndevice = \"x\"\n[[presets]]\nname = \"Old\"\ngains = [[{ db = -3.0, muted = false }]]\n",
        )
        .unwrap();
        assert!(legacy.routing_rules.is_empty());
        assert!(legacy.auto_park_routed);
        assert!(!legacy.auto_switch_scenes);
        assert_eq!(legacy.presets[0].name, "Old");
        assert!(!legacy.presets[0].include_fx);
        assert!(legacy.presets[0].auto_triggers.is_empty());

        let mut c = sample();
        c.routing_rules.push(RoutingRule {
            id: "r1".into(),
            enabled: true,
            matcher: RuleMatch::Exe("discord.exe".into()),
            target_group: "group:voice".into(),
        });
        c.routing_rules.push(RoutingRule {
            id: "r2".into(),
            enabled: true,
            matcher: RuleMatch::ActiveGame,
            target_group: "group:game".into(),
        });
        c.save_scene("Gaming", true, vec![SceneTrigger::ActiveGame]);
        c.auto_switch_scenes = true;
        c.default_scene = Some("Gaming".into());

        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.routing_rules, c.routing_rules);
        assert_eq!(back.active_scene.as_deref(), Some("Gaming"));
        assert_eq!(back.default_scene.as_deref(), Some("Gaming"));
        assert!(back.auto_switch_scenes);
        assert!(back.presets[0].include_fx);
        assert_eq!(back.presets[0].auto_triggers, vec![SceneTrigger::ActiveGame]);
    }
}
