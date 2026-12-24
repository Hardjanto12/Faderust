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
