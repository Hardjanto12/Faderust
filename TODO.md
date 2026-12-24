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

## Open / Next Steps
- [ ] Add UI setting to pick a persistent default `record_dir` folder (currently asks every time unless set in `config.toml`)
- [ ] Optional: per-output EQ presets (Flat, Bass Boost, Voice, Late Night)
- [ ] Optional: MP3 export (requires an external/pure-Rust MP3 encoder crate)
- [ ] Run manual Windows audio smoke test (FX live adjustment + WAV recording playback)
- [ ] Open PR and merge `feat/dsp-and-recorder` into `main` on `Hardjanto12/Faderust`
