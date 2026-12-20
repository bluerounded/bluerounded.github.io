# Partitura Studio — MuseScore to Video (Rust / WASM)

A 100% client-side web studio that converts MuseScore (`.mscz` / `.mscx`) files into crisp scrolling sheet-music videos with SoundFont2 multi-instrument audio — powered by **Rust**, **WebAssembly**, and **WebCodecs**.

## Features
- **Client-Side Parsing (Rust/WASM)**: Loads `.mscz` ZIP archives and raw `.mscx` XML (MuseScore 3 & 4), extracting parts, grand staves, clefs, key/time signatures, tempo maps, ties, tuplets, dynamics, and percussion.
- **Scrolling Sheet-Music Renderer (`tiny-skia` + `fontdue`)**: Smooth scrolling playback with sticky left margin (braces, instrument names, active clef & key sig), vector clefs/accidentals/beams/flags/rests/ties, and glowing active-note highlighting.
- **Multi-Instrument Audio (`rustysynth`)**: Pure-Rust SoundFont2 synthesizer with bundled **TimGM6mb.sf2** (General MIDI, GPL-2) plus custom `.sf2` upload, per-part GM program selection, mute, and mix levels.
- **Configurable Video Export**: Choose orientation (`16:9`, `9:16`, `1:1`, `4:3`, `Custom`), resolution (`720p`, `1080p`, `1440p`, `4K`), frame rate (`24 / 30 / 60 fps`), quality, and 4 engraving themes (`Concert Ivory`, `Studio Crisp`, `Midnight Score`, `Classic Sepia`).
- **MP4 / WebM Encoding**: Faster-than-real-time WebCodecs encoding (`H.264 + AAC/Opus` MP4 via `mp4-muxer`), with automatic `VP9/VP8 + Opus` WebM and `MediaRecorder` fallbacks.

## Local Development

```bash
# Prerequisites: Node.js 20+, Rust with wasm32-unknown-unknown target
rustup target add wasm32-unknown-unknown
npm install
npm run samples   # optional: regenerate public/samples/*.mscz
npm run build:wasm
npm run dev
```

## Tests & Production Build

```bash
cargo test --manifest-path crates/score-engine/Cargo.toml
npm run build
```

## License Note
The bundled `public/soundfonts/TimGM6mb.sf2` SoundFont is licensed under GPL-2 (see `public/soundfonts/LICENSE-TimGM6mb.txt`).