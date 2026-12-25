# Architecture — Faderust (Fork)

## Workspace Crates
- `crates/engine` (`faderust-engine`): Real-time audio mixer engine (`Engine`, `InputNode`, `OutputNode`, `Matrix`), lock-free DSP chains, virtual/network audio, and WAV recorder.
- `crates/core` (`faderust-core`): Configuration (`config.rs`), audio thread controller (`audio.rs`), `AppState`, Stream Deck remote (`remote.rs`), USB cable management (`cable.rs`), and self-test.
- `crates/gui` (`faderust`): Windows desktop UI built with `iced` (Desk view, Matrix view, Effects dialogs, Settings, Soundboard, Presets).
- `crates/send`: Companion sender for VBAN-style encrypted network audio.

## Signal Flow (DSP & Recorder)
```text
Input device / App / Net
  -> InputFxChain (crates/engine/src/fx.rs)
       RNNoise denoise -> Low-cut -> 3-band EQ -> Gate -> Echo
       -> Compressor -> Limiter -> Stereo Reverb -> Equal-power Pan
  -> Ducking
  -> Optional per-input Recorder::push_stereo (multitrack, post-FX)
  -> Routing Matrix
  -> OutputNode (crates/engine/src/node.rs)
       -> OutputFxChain (crates/engine/src/output_fx.rs)
            6-band Parametric EQ (low-shelf, 4x peaking, high-shelf)
            -> Brickwall Limiter -> Sync Delay (0..500 ms)
       -> Output Metering
       -> Recorder::push_stereo (crates/engine/src/recorder.rs)
            Lock-free rtrb ring buffer (4 s) -> background thread
            Formats: WAV (32-bit float / 24-bit PCM / 16-bit PCM), AIFF (16-bit / 24-bit PCM)
```

## Control & Persistence Flow
- **Settings**: `FxSettings` / `OutputFxSettings` live in atomics inside `InputFx` / `OutputFx` with a version counter; audio callbacks reload without locking or allocating.
- **Config (`crates/core/src/config.rs`)**: TOML persistence with `#[serde(rename_all = "camelCase", default)]` so older config files load with neutral defaults. Atomic writes with `.bak` backup.
  - `inputs[].fx`: includes compressor, limiter, reverb, and pan fields.
  - `outputs[].fx`: `OutputFx` (6-band EQ, limiter, sync delay).
  - `recordDir`: optional default folder for WAV recordings.
- **Core Commands (`crates/core/src/audio.rs`)**:
  - `Command::SetFx(input, Fx)`
  - `Command::SetOutputFx(output, OutputFx)`
  - `Command::StartRecording(output, PathBuf)`
  - `Command::StopRecording(output)`
  - Snapshots (`UiState` / `UiDevice`) expose `outFx`, `recording`, and `recFrames` per output bus.
- **GUI (`crates/gui/src/`)**:
  - `Dialog::Fx(input)`: existing cards + Kompressor, Limiter, Reverb, Panorama (scrollable).
  - `Dialog::OutFx(output)`: 6-band parametric EQ, Limiter, Sync-Delay, and Aufnahme (Record/Stop).
  - Desk output strips: `FX` and `REC` / `STOP` buttons (native Windows save dialog via `files::wav_save_path`).

## Audio Quality, Exclusive Mode & Reconnect (Stage 2)
- **Biquad `f64` (`crates/engine/src/fx.rs`)**: All input/output EQ filters use `f64` coefficients and transposed direct form II state with denormal flushing (`< 1e-30`).
- **HQ Drift Resampling (`crates/engine/src/lane.rs`)**: Optional `hq_drift` flag (`false` by default in `Config`) switches same-rate drift correction from Septic polynomial to 256-tap `Sinc` (`Blackman2`, oversampling 256, `Cubic`).
- **WASAPI Exclusive Output (`crates/engine/src/backend/wasapi_exclusive.rs`)**:
  - Event-driven native `IAudioClient` / `IAudioRenderClient` with automatic format negotiation (`F32` → `I24In32` → `I32` → `I24Packed` → `I16`), `AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED` alignment retry, MMCSS `"Pro Audio"` thread boost, and ~5 ms fade-out on stop/suspend.
  - **Auto-fallback (Option A)** in `Engine::connect_output`: if Exclusive mode fails to open, the slot automatically falls back to Shared Mode with an `ExclusiveFallback` warning notice (`SlotState::exclusive_active == false`) and retries Exclusive on the next hotplug, wake, release/reopen, or reconfigure.
- **Zero-Glitch Reconnect**:
  - Shared Windows suspend/resume hook (`crates/engine/src/apps/power.rs`) with `SleepGuard` and `resume_epoch()` so both process loopback captures and Exclusive outputs close before sleep and rebuild immediately on wake.
  - Debounced `IMMNotificationClient` hot-plug watcher (`crates/engine/src/backend/hotplug.rs`) triggers `Engine::maintain()` ~250 ms after device changes.
  - ~5 ms micro fade-in in `OutputNode` on stream open/reconnect prevents clicks/pops.

## Per-App Auto-Routing Rules & Scene Profiles
- **Active Game Detector (`crates/engine/src/apps/active_game.rs`)**: Lightweight Win32 detector combining `GetForegroundWindow`, monitor fullscreen/borderless bounds, common game install paths (`\steamapps\common\`, `\Riot Games\`, `\Epic Games\`, etc.), an exclusion list (browsers, chat, OBS, shells), and Alt-Tab sticky tracking while the process keeps an audio session.
- **Multi-App Group Capture (`crates/engine/src/apps/group.rs`)**: Virtual `group:<id>` inputs (e.g. `group:voice`, `group:music`, `group:game`) mix multiple WASAPI process loopback streams simultaneously at 48 kHz stereo `f32` in 10 ms ticks with bounded per-source staging buffers and hot-updatable target PIDs via `GroupCapture` registry (`update_targets_from_apps`). Idles cheaply when no apps match.
- **Rule & Scene Evaluator (`crates/core/src/router.rs`)**: Pure, cross-platform evaluator supporting `RuleMatch::{Exe, Pattern, ActiveGame}` (with explicit `app:<exe>` exclusion to avoid double-capture), `SceneTrigger::{Exe, ActiveGame}`, fallback to `default_scene`, and idempotent 1-click starter setup (`Voice` / `Music` / `Game`).
- **Config & Persistence (`crates/core/src/config.rs`)**: Backwards-compatible `#[serde(default)]` additions: `routing_rules`, `auto_park_routed` (default `true`), `active_scene`, `default_scene`, `auto_switch_scenes`, and extended `Preset` fields (`input_mutes`, `output_masters`, `include_fx`, `input_fx`, `output_fx`, `auto_triggers`).
- **Engine Thread Integration (`crates/core/src/audio.rs`)**: `RouterRuntime` ticks on `maintain`, pushes group targets, auto-parks newly matched PIDs once onto a single quiet Faderust Cable, and applies debounced (2 s) scene auto-switching via `Command::ApplyScene`. `UiDevice::routed_apps` and `UiState::active_scene` feed the Desk and dialogs.
