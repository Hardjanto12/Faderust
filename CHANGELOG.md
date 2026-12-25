# Changelog

All notable changes on this fork are recorded here (append-only).

## [Unreleased] — branch `feat/dsp-and-recorder`

### Changed (Smart GPU Mode: Full GPU When Focused, 0% GPU When Unfocused or in Tray)
- **`crates/gui/Cargo.toml`**: Restored default `wgpu` GPU backend in `iced` so fader glides (`11 ms` / ~90 FPS), knob rotations, and meters remain silky smooth when the window is open and focused.
- **`crates/gui/src/shell.rs`**, **`dialogs.rs`**, **`main.rs`**: Added multi-window focus tracking (`focused_win`, `Message::Focused`, `is_render_active()`, `sync_active_render()`) and optional Settings toggle **`Keep meters live when unfocused (5 FPS)`** (`prefs.unfocused_live_meters`, default `false`).
  - **Focused:** Full GPU rendering (`11/33/66 ms`), live 20 Hz snapshots, and `PollApps`.
  - **Unfocused (default):** Frozen idle (`0%` GPU draw calls, `Host::visible() = false`, `PollApps` paused, `500 ms` tray tick).
  - **Unfocused (toggle ON):** Slow `200 ms` (`5 FPS`) live meters for secondary monitors.
  - **Tray (hidden):** `window::close` releases GPU swapchain/surface, clears `sound_cache`, calls `shell::trim_working_set()`, and stays at `0%` GPU / near-0% CPU.

### Optimized (Stage 1: Low RAM & Background CPU Footprint)
- **`Cargo.toml`**, **`crates/gui/Cargo.toml`**: Added `[profile.release]` (`opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`) and switched `iced` from default `wgpu` GPU backend to software 2D `tiny-skia` (`default-features = false`, `features = ["tiny-skia", "canvas", "tokio", "image", "fira-sans"]`) to eliminate DX12/Vulkan device, shader cache, and swapchain memory overhead.
- **`crates/gui/src/shell.rs`**, **`main.rs`**: Switched `App::hide()` to destroy-on-hide (`window::close`), close any open dialog, evict `sound_cache`, and call Win32 `SetProcessWorkingSetSize` via `shell::trim_working_set()`; `App::show()` reopens the main window using saved `prefs.win` bounds. Slowed hidden `Frame` timer to `500 ms` with early-exit skipping meter/glide/sparkline work and paused `PollApps` while hidden.
- **`crates/engine/src/fx.rs`**, **`output_fx.rs`**: Made heavy DSP buffers lazy (`Option<[Denoiser; 2]>`, `Option<Echo>`, `Option<Reverb>`, `Option<SyncDelay>`), allocating only when enabled and freeing when disabled without affecting audio quality or steady-state real-time safety.

### Added (Inline COMP / LIM Mini-Controls on Desk Output Strips)
- **`crates/gui/src/widgets.rs`**: Added `compact: bool` (11-LED ring, crisp readout scaling for `40–44 px` mini knobs) and `on_reset: Option<Message>` (right-click or double-click reset) to `Knob` / `KnobState`.
- **`crates/gui/src/main.rs`**: Added `Edit::OutLimiterReset(usize)` and `App::master_dynamics(o)` placing inline `COMP` and `LIM` mini rotary knobs directly below the `A1` chip and above the output fader on Desk output strips (responsive `44 px` full / `40 px` slim / hidden in Mini mode, synced with `Dialog::OutFx`).
- **`crates/gui/src/dialogs.rs`**: Updated existing `Knob` literals (`ctl`, `out_fx` COMP & LIMIT) to pass `compact: false` and wired right-click / double-click `on_reset` on Output FX dynamics knobs.

### Added (Per-App Auto-Routing Rules & Scene Profiles)
- **`crates/engine/src/apps.rs`**, **`apps/wasapi.rs`**, **`apps/capture.rs`**: Added `path: Option<String>` to `AppAudio`/`Session` (populated from existing `QueryFullProcessImageNameW` call) and exported `Source` helpers for reuse by group capture.
- **`crates/engine/src/apps/active_game.rs`**: Added lightweight Win32 active game detector using `GetForegroundWindow`, fullscreen/borderless monitor bounds, common game library folder markers, an exclusion list, and Alt-Tab sticky tracking (with unit tests).
- **`crates/engine/src/apps/group.rs`**, **`backend/cpal.rs`**, **`engine.rs`**: Added virtual `group:<id>` multi-app WASAPI process loopback capture (`GroupCapture`) with hot-updatable target PIDs (`update_targets_from_apps`), simultaneous 10 ms 48 kHz stereo mixing, bounded staging queues, and `SleepGuard`. Wired `GROUP_PREFIX` into `CpalBackend` and virtual-device handling into `Engine::maintain_at`.
- **`crates/core/src/config.rs`**: Added `RuleMatch` (`Exe`, `Pattern`, `ActiveGame`), `RoutingRule`, `SceneTrigger` (`Exe`, `ActiveGame`), extended `Preset` with backwards-compatible `input_mutes`, `output_masters`, `include_fx`, `input_fx`, `output_fx`, and `auto_triggers`, and added `routing_rules`, `auto_park_routed` (default `true`), `active_scene`, `default_scene`, and `auto_switch_scenes` to `Config`. Added legacy & round-trip TOML tests.
- **`crates/core/src/router.rs`**: Added pure, cross-platform rule and scene trigger evaluator (wildcard glob matching, explicit `app:<exe>` exclusion, priority, fallback to `default_scene`, and idempotent `apply_starter_setup` for Voice/Music/Game) with unit tests.
- **`crates/core/src/audio.rs`**, **`state.rs`**, **`remote.rs`**: Added `Command::ApplyScene`, `RouterRuntime` (updates group targets, auto-parks newly matched PIDs once onto a quiet Faderust Cable, and runs 2 s debounced scene auto-switching with notices/OSD), `UiDevice::routed_apps`, `UiState::active_scene`, and state helpers (`save_scene`, `save_routing_rules`, `quick_setup_auto_routing`, `set_scene_auto_switch`).
- **`crates/gui/src/dialogs.rs`**, **`main.rs`**: Upgraded `Apps` dialog with `Running Apps` | `Auto-Routing Rules` tab, 1-click **Quick Setup (Voice / Music / Game)**, rule list with toggles/badges/remove, `+ Add Rule` form, and `Auto-park matched apps` toggle. Upgraded `Presets` dialog into `Scenes & Presets` with `ACTIVE`/`FX`/`AUTO:` badges, `Include Input & Output FX` (default ON), per-scene trigger selector, and global auto-switch + fallback scene controls. Added live routed-app subtitles on `group:*` strips in Desk and Matrix views.

### Fixed (Secondary Dialog Window Drag in OpenCode TUI)
- **`crates/gui/src/main.rs`**: Fixed `titlebar(true)` in OpenCode mode dispatching `Message::Drag` (main window) instead of `Message::DialogDrag` (secondary window), which prevented dragging Settings, FX, Presets, and other dialog windows. Also made the `FADERUST` titlebar label draggable and aligned `oc_link` border radius to `0.0`.

### Fixed (Output FX Dialog Slop, Recording Overflow & OpenCode TUI Consistency)
- **`crates/core/src/config.rs`**: Added `RecordFormat::short_label()` (`WAV 32F`, `WAV 24`, `WAV 16`, `AIFF 16`, `AIFF 24`) so format selector buttons fit cleanly on one row while status text retains full labels.
- **`crates/gui/src/widgets.rs`**: Added `Knob::active` so bypassed controls (`LIMIT` off at `0.0 dB`, `COMP` at `0.0`) render unlit LED rings and muted pointers. Under `is_opencode()`, disabled soft LED halo glow and drop shadow and switched knob readout to `MONO`.
- **`crates/gui/src/style.rs`**: Unified OpenCode TUI control geometry to `0px` border radius across buttons, pickers, inputs, and checkboxes, and raised OpenCode interactive control border contrast to meet WCAG 1.4.11 (`>= 3:1` against card/panel surfaces).
- **`crates/gui/src/dialogs.rs`**: Fixed `RECORDING` format button overflow/clipping using `short_label()` with equal `FillPortion(1)` columns. Rebuilt `Dynamics` card as two balanced centered columns (`COMP` + `Reset` | divider | `LIMIT` + `Active`) with concise copy and `MONO` buttons in OpenCode themes.

### Added (Voicemeeter-Style Output Comp & Limit Knobs + Reset EQ Buttons)
- **`crates/engine/src/output_fx.rs`**: Added Voicemeeter-style one-knob output compressor (`comp_amount`, `0.0..=10.0`, default `0.0`) reusing `fx::Compressor` with automatic speech-friendly curve (`threshold = -3.6 * amt dB`, `ratio = 1 + 0.5 * amt`, `attack = 8 ms`, `release = 160 ms`, `makeup = 1.4 * amt dB`). Added `one_knob_comp_boosts_quiet_speech_and_tames_peaks` unit test.
- **`crates/core/src/config.rs`**: Added `comp_amount` (`compAmount`) to `OutputFx` with neutral default `0.0` for backward-compatible TOML configs.
- **`crates/gui/src/main.rs`**, **`dialogs.rs`**: Added rotary **`COMP`** (`0.0..=10.0`) and **`LIMIT`** (`-12.0..=0.0 dB`, auto-enables limiter below `0.0 dB`) knobs in the Output FX dialog (`Dynamics (Comp & Limit)` card), plus **`Reset EQ`** buttons for both input 3-band EQ (`Edit::EqReset`) and output 6-band EQ (`Edit::OutEqReset`).

### Added (Stage 2: Audio Quality, WASAPI Exclusive & Zero-Glitch Reconnect)
- **`crates/engine/src/fx.rs`**: Upgraded `Biquad` coefficients and TDF-II state to `f64` with denormal flushing (`< 1e-30`) for high-precision low-frequency/high-Q EQ; added `biquad_f64_low_freq_high_q_is_stable_and_flushes_denormals` test.
- **`crates/engine/src/lane.rs`**, **`engine.rs`**: Added optional `hq_drift` flag (default `false`) to `LaneSpec` / `EngineConfig` to use 256-tap Sinc resampling for same-rate drift correction; added `hq_drift_keeps_the_top_octave_flat` test.
- **`crates/engine/src/apps/power.rs`**, **`apps.rs`**, **`apps/capture.rs`**: Extracted shared Windows suspend/resume notification hook (`PowerRegisterSuspendResumeNotification`) with `SleepGuard`, `going_to_sleep()`, and `resume_epoch()`.
- **`crates/engine/src/backend/hotplug.rs`**: Added debounced `IMMNotificationClient` endpoint watcher to trigger `Engine::maintain()` promptly on USB/audio hot-plug.
- **`crates/engine/src/node.rs`**: Added ~5 ms linear micro fade-in on `OutputNode` stream open/reconnect to prevent clicks/pops.
- **`crates/engine/src/backend/wasapi_exclusive.rs`**, **`backend.rs`**, **`backend/cpal.rs`**: Added event-driven Windows WASAPI Exclusive output stream (`F32` / `I24In32` / `I32` / `I24Packed` / `I16` negotiation, buffer alignment retry, MMCSS `"Pro Audio"` boost, `SleepGuard` + fade-out on suspend/stop, strict fatal error reporting) and `OutputMode` enum. Added PCM encoding/clamping unit test.
- **`crates/engine/src/engine.rs`**: Added `OutputConfig::exclusive`, `SlotState::exclusive_active`, `EngineEvent::ExclusiveFallback`, Option A auto-fallback to Shared Mode when Exclusive fails to open, and unit test `exclusive_output_falls_back_to_shared_and_retries_on_reconnect`.
- **`crates/core/src/config.rs`**, **`audio.rs`**, **`state.rs`**, **`remote.rs`**, **`crates/engine/examples/mixer.rs`**: Persisted `outputs[].exclusive` and `hqDrift` (both default `false`), wired `hotplug` watcher and `power::resume_epoch()` into `audio::run()`, added `AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED` diagnostic message, and exposed `exclusive` / `exclusive_active` in `UiDevice`.
- **`crates/gui/src/main.rs`**, **`dialogs.rs`**: Added per-output `Exclusive (WASAPI)` checkbox, global `Audio Quality` card with `HQ Drift Resampling (256-tap Sinc)` checkbox, and `EXCL` / `EXCL→Shared` status prefix on output strip notes (`[EXCL]` / `[EXCL->shared]` in OpenCode themes). Updated dialog `card()` and `hint()` helpers to follow `is_opencode()` (`0px` sharp border radius and `MONO` typography).

### Fixed (Legacy German Test Assertions in `faderust-core`)
- **`crates/core/src/audio.rs`**, **`selftest.rs`**, **`state.rs`**: Updated 7 unit test assertions from German strings to English (`"headset microphone"` / `"Windows Audio"`, `"Buffer"` / `"Feedback"` / `"Configuration"` / `"Remote control"` / `"Devices"`, `"Configuration not saved"`, `"The audio engine is not running"`). All **236** workspace tests now pass.

### Fixed (Remaining Untranslated German GUI Labels)
- **`crates/gui/src/main.rs`**: Replaced raw Matrix labels `"Programm"`/`"Gerät"` with `"Program"`/`"Device"`.
- **`crates/gui/src/dialogs.rs`**: Replaced raw German labels `"Stärke"` → `"Strength"`, `"Auslöser"` → `"Trigger"`, and the Faderust Cable notice text with English.

### Fixed (Recording File Dialog Blocking UI)
- **`crates/gui/src/main.rs`**: Moved `files::record_save_path` (`ToggleRecord`, `ToggleInputRecord`) and `files::record_folder_path` (`ToggleMultitrack`) off the UI thread into `self.jobs.push(blocking(...))` matching `ExportPreset`/`ImportPreset`/`AddSounds`, preventing frozen UI redraws and Windows Save dialog dark-mode repaint glitches.

### Added (OpenCode TUI & Cream Themes)
- **`DESIGN.md`**: Added `opencode.ai` design system reference via `npx getdesign@latest add opencode.ai`.
- **`design/`**: Added Figcraft mockups (`faderust-options.figcraft`, `faderust-opencode-options.figcraft`) and exported PNG previews (Options A through E).
- **`crates/gui/src/style.rs`**: Added `"opencode"` (Dark TUI: `#201d1d` bg, `#262323` panel, `#302c2c` elevated, `#fdfcfc` text, `#9a9898` muted, `#0056b3` AA-safe accent, `#30d158` signal, `#ff9f0a` amber, `#ff3b30` danger) and `"opencode-light"` (Cream Manpage: `#f8f7f7` bg, `#fdfcfc` panel, `#f1eeee` elevated, `#201d1d` ink/well, `#646262` muted) themes.
- **`crates/gui/src/main.rs`**, **`dialogs.rs`**, **`i18n.rs`**: Wired `"opencode"` and `"opencode-light"` into `App::mode()`, flat antislop fader defaults in `App::parts()` (`square_cap = true`, `glow = false`, `one_color = true`, `segments = false`, `zero_mark = true`), sharp `0px` strip/section container radii via `style::card_radius()`, the Settings Design picker (`OpenCode TUI` / `OpenCode Cream`), and `i18n::TABLE`.
- **`crates/gui/src/fader.rs`**, **`style.rs`**: Added `is_opencode()` geometry overrides: flat `0px` recessed fader slot, solid `0px` fill bar (`#007aff` on dark, ink on light), crisp flat rectangular cap (`2px` radius, no gradient or drop shadow), and flat `4px` hairline-bordered buttons with zero shadow in `key_style()`.
- **`crates/gui/src/main.rs`**: Added `is_opencode()` layout parity with `design/option-d-opencode-tui-dark.png`: monospaced ASCII header menu (`[desk] matrix presets windows settings mini`) on both main and dialog windows, responsive narrow-window labels (`oc_compact` header, compact routing chips `[1]`/`[x]A1`, compact strip buttons `[ ]`/`fx`, and hidden shortcut hints below `860px` width), monospaced input/output strip buttons (`[ ] mute` / `[x] mute`, `[-] fx` / `[+] fx`, `rec` / `● REC`), dB/MUTED readout above input controls, and bottom status/keybinding command bar.

### Changed (English-Only UI)
- **`crates/engine/src/lang.rs`**: Forced English-only (`is_english()` always returns `true`, `tr()` always returns the English string); gated `pick()` under `#[cfg(test)]`.
- **`crates/gui/src/dialogs.rs`**: Made Settings → Audio `INPUTS` and `OUTPUTS` rows responsive by stacking the full-width device dropdown cleanly beneath the name/action row so long Windows audio device names no longer wrap or clip; made the Settings sidebar width adapt below `820px` (`136px` vs `164px`).
- **`crates/gui/src/main.rs`**, **`shell.rs`**: Replaced remaining hardcoded German strings (`Eingang N` → `Input N`, `Ausgang N` → `Output N`, tray menu `Anzeigen`/`Beenden` → `Show`/`Quit`).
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
