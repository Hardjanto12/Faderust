# Changelog

All notable changes on this fork are recorded here (append-only).

## [Unreleased] — branch `feat/dsp-and-recorder`

### Changed (English-Only UI)
- **`crates/engine/src/lang.rs`**: Forced English-only (`is_english()` always returns `true`, `tr()` always returns the English string); gated `pick()` under `#[cfg(test)]`.
- **`crates/gui/src/i18n.rs`**: `tr()` always translates legacy German source keys via `TABLE`.
- **`crates/gui/src/dialogs.rs`**: Translated all new Input FX, Output FX, and Recorder UI strings to English, removed the German/English language switcher row, fixed squished **OUTPUTS** device dropdowns with a two-row layout per output, and removed the unused `lang_now` warning.
- **`crates/gui/src/main.rs`**, **`crates/gui/src/files.rs`**, **`crates/core/src/audio.rs`**, **`crates/core/src/names.rs`**: Replaced remaining German labels (`RELEASE`, `HIDE_AFTER`, `(Wiedergabe)`, `(Aufnahme)`), tooltips, file picker titles, and recording notices with English.

### Added (Recorder Enhancements: Multitrack & Export Formats)
- **`crates/engine/src/recorder.rs`**, **`lib.rs`**:
  - Added `RecordFormat`: `WavF32` (32-bit float WAV), `WavI24` (24-bit PCM WAV), `WavI16` (16-bit PCM WAV), `AiffI16` (16-bit PCM AIFF), and `AiffI24` (24-bit PCM AIFF).
  - Implemented a streaming big-endian stereo AIFF writer (`AiffWriter`) with IEEE 754 80-bit extended sample rate encoding (no external C dependencies).
  - Added `Recorder::start_with_format(path, sample_rate, format)` (keeping `start()` defaulting to `WavF32`).
  - Added unit test verifying 16/24-bit PCM WAV, 16/24-bit PCM AIFF headers/sizes, and 48 kHz 80-bit float encoding.
- **`crates/engine/src/node.rs`**, **`engine.rs`**:
  - Added `InputNode::with_recorder(recorder)` tapping post-FX, post-duck stereo audio without locking or allocating.
  - Added `in_recorders: Vec<Recorder>` and `Engine::input_recorder(input)`.
- **`crates/core/src/config.rs`**, **`audio.rs`**:
  - Added serde-enabled `RecordFormat` enum and `record_format` field on `Config` (defaults to `WavF32`).
  - Added `Command::StartInputRecording`, `StopInputRecording`, `StartMultitrackRecording`, `StopMultitrackRecording`, and `SetRecordFormat`; updated `StartRecording` to carry `RecordFormat`.
  - Exposed `recording` and `rec_frames` on input `UiDevice` snapshots as well.
- **`crates/gui/src/files.rs`**, **`main.rs`**, **`dialogs.rs`**:
  - Replaced `wav_save_path` with format-aware `record_save_path` and added `record_folder_path` for multitrack sessions.
  - Added format selector (WAV 32f/24/16, AIFF 16/24) and **Multitrack** Start/Stop button in `Dialog::OutFx`.
  - Added per-input **Spur aufnehmen** / **Spur stoppen** button in `Dialog::Fx`.

### Added (Config, Core & GUI wiring)
- **`crates/core/src/config.rs`**:
  - Extended `Fx` (and `From` conversions) with compressor (`comp`, `comp_threshold_db`, `comp_ratio`, `comp_attack_ms`, `comp_release_ms`, `comp_makeup_db`), limiter (`limiter`, `limiter_ceiling_db`), reverb (`reverb`, `reverb_room`, `reverb_damp`, `reverb_mix`), and stereo `pan`.
  - Added `EqBand` and `OutputFx` structs with `From` conversions to `faderust_engine::{EqBand, OutputFxSettings}`.
  - Added `fx: OutputFx` on `OutputEntry` and `record_dir: String` on `Config`, sanitized in `Config::normalized()`.
  - Extended TOML round-trip test coverage.
- **`crates/core/src/audio.rs`**:
  - Applied saved `OutputFx` settings when building the engine.
  - Added `Command::SetOutputFx`, `Command::StartRecording`, and `Command::StopRecording`.
  - Added `out_fx`, `recording`, and `rec_frames` to `UiDevice` snapshots for outputs.
- **`crates/core/src/remote.rs`**, **`crates/core/src/state.rs`**:
  - Updated `Config` and `OutputEntry` literals with default `fx` and `record_dir`.
- **`crates/gui/src/files.rs`**:
  - Added `wav_save_path(label, default_dir)` native save dialog for 32-bit float stereo WAV recordings.
- **`crates/gui/src/main.rs`**:
  - Extended GUI `Fx` state and `Edit` enum with compressor, limiter, reverb, pan, and output FX variants.
  - Added `Dialog::OutFx(usize)`, `App::out_fx`, `Out::recording`, `Out::rec_frames`, and `Message::ToggleRecord(usize)`.
  - Added `FX` and `REC` / `STOP` buttons to output strips in Desk view.
- **`crates/gui/src/dialogs.rs`**:
  - Extended input `fx` dialog with Kompressor, Limiter, Reverb, and Panorama cards (scrollable layout).
  - Added `out_fx` dialog with 6-band parametric EQ, Limiter, Sync-Delay, and Aufnahme (Record/Stop) controls.

### Added (Engine DSP & Recorder — commit `e869c47`)
- **`crates/engine/src/fx.rs`**: Added real-time-safe `Compressor`, `Limiter`, Freeverb-style stereo `Reverb`, and equal-power `apply_pan`.
- **`crates/engine/src/output_fx.rs`**: Added per-output 6-band parametric EQ, brickwall limiter, and 0–500 ms sync delay.
- **`crates/engine/src/recorder.rs`**: Added lock-free `rtrb` + background writer thread stereo 32-bit float WAV `Recorder`.
- **`crates/engine/src/lib.rs`**, **`node.rs`**, **`engine.rs`**: Wired `OutputFx` and `Recorder` onto `OutputNode` and `Engine`.
