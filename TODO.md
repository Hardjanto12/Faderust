# TODO

## Completed
- [x] Engine DSP: Compressor, Limiter, Stereo Reverb, Pan (`crates/engine/src/fx.rs`)
- [x] Output Bus DSP: 6-band parametric EQ, Limiter, Sync Delay (`crates/engine/src/output_fx.rs`)
- [x] Integrated stereo WAV recorder (`crates/engine/src/recorder.rs`)
- [x] TOML config persistence for input FX, output FX, and `recordDir` (`crates/core/src/config.rs`)
- [x] Core commands & UI state snapshots for output FX and recording (`crates/core/src/audio.rs`)
- [x] GUI controls: extended input FX dialog, new output FX dialog, output strip `FX` / `REC` buttons (`crates/gui/src/`)
- [x] Multitrack per-input recording (post-FX) and extra export formats (WAV 32f/24/16, AIFF 16/24)
- [x] English-only UI (`lang.rs`, `i18n.rs`, `dialogs.rs`, `main.rs`, `files.rs`, `audio.rs`)
- [x] Stage 2 Audio Quality: `Biquad` `f64`, optional HQ Drift Resampling (256-tap Sinc, default OFF), Windows WASAPI Exclusive output with Option A Shared Mode fallback, and hardened zero-glitch hot-plug / sleep-wake reconnect
- [x] Per-App Auto-Routing Rules (`group:<id>` multi-app capture, exe/pattern/active-game matchers, auto-park to 1 quiet cable) & Scene Profiles (`Include FX` default ON, auto-switch triggers with fallback to `default_scene`)
- [x] Inline `COMP` / `LIM` mini rotary controls on Desk output strips with right-click/double-click reset (`crates/gui/src/widgets.rs`, `main.rs`, `dialogs.rs`)
- [x] Stage 1 RAM & Background CPU Optimization: destroy-on-hide + `trim_working_set()`, idle polling pause, lazy DSP buffers, and `[profile.release]` LTO/strip
- [x] Smart GPU Mode: `wgpu` GPU acceleration when focused + `0%` GPU idle freeze when unfocused or in tray, with optional `Keep meters live when unfocused (5 FPS)` toggle in Settings

## Open / Next Steps
- [ ] Manual Windows hardware verification for Auto-Routing & Scenes (Quick Setup Voice/Music/Game, concurrent multi-app mixing, Alt-Tab sticky game tracking, auto-switch & fallback)
- [ ] Manual Windows hardware verification for Stage 2: Exclusive toggle on USB DAC, fallback warning when device is locked/Bluetooth, USB unplug/replug, and Sleep/Wake recovery
- [ ] Add UI setting to pick a persistent default `record_dir` folder (currently asks every time unless set in `config.toml`)
- [ ] Optional: per-output EQ presets (Flat, Bass Boost, Voice, Late Night)
- [ ] Optional: MP3 export (requires an external/pure-Rust MP3 encoder crate)
- [ ] Run manual Windows audio smoke test (FX live adjustment + WAV recording playback)
- [ ] Open PR and merge `feat/dsp-and-recorder` into `main` on `Hardjanto12/Faderust`
