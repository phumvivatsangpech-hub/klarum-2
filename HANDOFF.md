# HANDOFF — Klarum 2

For a Claude session picking up this project. Read this first, then `ANDROID.md`.

## The user

- Writes in **Thai**. Reply in Thai, and ask questions in Thai.
- **Do not run `cargo test`.** The user tests themselves. `cargo check`, `cargo build` and screenshots are fine.
- Keep the user's personal details (email, name) out of code, commits and anything sent to outside services.
- Never ship or commit Serum presets or wavetables. Tests and examples only *point* at a local folder (`D:/plugin/Serum 2 Presets`); the files themselves stay off the repo.
- In the UI say **"BlobTune"** or **"Auto-Tune"**. Never say "Melodyne".
- Ask before deleting the user's files.

## What it is

Klarum 2 is a wavetable synth with a mini-DAW ("Studio"), written in Rust with egui (eframe 0.31). It runs on Windows desktop and on Android.

- Crate name: `wavecraft`. Binary: `wavecraft-synth`. Android package: `com.wavecraft.synth`. These old names stay on purpose so installed APKs keep upgrading.
- Repo: https://github.com/phumvivatsangpech-hub/klarum-2 (this folder only).
- On the user's PC the project lives in `d:\Download\serum clone\app`. The parent folder holds Serum research files. **Never commit or push the parent folder.**

## Build

Drive C is nearly full, so point the temp folder at drive D before every build:

```bash
export TMP='D:\klarum-tmp' TEMP='D:\klarum-tmp'      # bash
cargo build --release                                # -> target/release/wavecraft-synth.exe
```

```powershell
$env:TMP='D:\klarum-tmp'; $env:TEMP='D:\klarum-tmp'
powershell -ExecutionPolicy Bypass -File build-apk.ps1   # -> dist/Klarum2.apk
```

- The APK needs the Android SDK and NDK r27c. Their paths are in `.cargo/config.toml`; change them on another machine.
- `build-apk.ps1` creates `android/wavecraft-debug.keystore` if it is missing. The keystore is git-ignored. A new keystore means an APK that can't install over the old one, so the user has to uninstall first.
- `target/`, `dist/`, `jniLibs/` and the Gradle build folders are git-ignored.

## Screenshots (how to check UI work without the user)

```bash
APPDATA='D:\klarum-tmp\demo' WAVECRAFT_TAB=studio WAVECRAFT_STUDIO=mixer \
  ./target/release/wavecraft-synth.exe --screenshot "D:/klarum-tmp/shots/x.png"
```

| Variable | Values |
|---|---|
| `WAVECRAFT_TAB` | osc, fx, matrix, global, arp, play, files, chords, studio |
| `WAVECRAFT_STUDIO` | arrange, mixer, mixfx, piano, blobtune, blobback |
| `WAVECRAFT_DEMO=1` | demo patch with an FX rack and 3 mod routes, so the FX and MATRIX pages aren't empty |

- `APPDATA` points the app at a demo data folder. `D:\klarum-tmp\demo` holds a demo project; `D:\klarum-tmp\demo-files` holds takes for the FILES page. If these folders are missing, make new demo data there. Never use the user's real data.
- The screenshot window is 1240 x 800 logical px. The UI is designed at width 1240 (`DESIGN_WIDTH`) and scaled to fit the screen.
- A rare panic, `chunk size must be non-zero`, comes from `egui_glow` when the window has zero size. Run it again.

## Code map (`src/`)

| File | What |
|---|---|
| `dsp/` | engine, filter, fx, wavetable, modsrc, `mixfx.rs` (mixer FX: EQ, limiter, gate, de-esser), `autotune.rs` (live Auto-Tune insert) |
| `patch.rs`, `presets.rs`, `import.rs`, `convert.rs`, `packs.rs` | synth patch model, presets, preset import |
| `project.rs`, `transport.rs`, `export.rs` | Studio project model, playback (track FX chains, sends/returns, master FX), WAV export |
| `record.rs`, `capture.rs`, `audiofile.rs` | takes (MIDI recordings with layers), mic capture, audio files |
| `theory.rs`, `chord.rs`, `progression.rs` | chord detection, scales, progressions |
| `ui.rs` | app shell, top bar, OSC/FX/MATRIX/GLOBAL/ARP/PLAY pages, shared widgets (`knob_core`, `tog`, `panel`, `form_row`…) |
| `ui/theme.rs` | design tokens and widgets: `btn`/`button` with `Kind`, `led_toggle`, `led_button`, `segmented`, `readout`, `meter`, `power` |
| `ui/osc_page.rs` | OSC page |
| `ui/studio.rs` | Studio: toolbar, arrange, mixer and FX panel, undo/redo |
| `ui/pianoroll.rs` | piano roll (touch, pinch, velocity/bend/mod lanes) |
| `ui/files.rs` | transport bar and FILES page |
| `ui/chords.rs` | CHORDS page, plus the file link from Plachord |
| `ui/blobtune.rs` | file link to the BlobTune app |
| `ui/extras.rs` | chord read-outs, view settings |

Child modules of `ui` use `use super::*`, so they can reach private items in `ui.rs`. `theme.rs` is glob-imported into `ui.rs`.

## Design system

Graphite, flat, hardware-like. The original spec is the user's local mockup folder `D:\klarum-tmp\mockup\DESIGN.md`; the constants in `ui.rs` and `ui/theme.rs` are the source of truth.

- **Background and panels:** background `#121314`, top bar `#0d0e0f`, panels `#17181a` / `#1b1c1f` with stroke `#2b2d31`.
- **Buttons and text:** buttons `#2a2b30` with edge `#393b40`. Text `#dddbd5`, dim text `#8e8d88`.
- **Accent colours:**
  - **Amber `#e3a33b`** only for "selected" or "needs action".
  - **Red `#d8432e`** only for record and danger.
  - **Green `#6fae4e`** for LEDs and meters.
  - Light `#d8d6cf` for segments that are on, and for the primary light buttons.
- Use monospace for values.
- **egui pitfalls:**
  - `from_rgba_unmultiplied` with low alpha renders far too bright. Use solid colours or `from_rgba_premultiplied`.
  - The default fonts lack ▼ ← → ●. Use text, ▶ ■, or painted shapes.
  - No bold font is loaded.

## BlobTune link

BlobTune is the user's own pitch editor: `D:\Craft Anything\melodyne\app`, package `com.blobtune.editor`, egui 0.38. It replaced Klarum's old TUNE page, which the user rejected.

- **Shared folder:** `Download/BlobTune`; on desktop `%USERPROFILE%\Downloads\BlobTune`.
- **Klarum → BlobTune:** Klarum writes the file's path into `.open-in-blobtune`. BlobTune polls about once a second, opens the file and deletes the hand-off file.
- **BlobTune → Klarum:** BlobTune writes `.back-to-klarum` as `{file, source}` JSON, then launches `com.wavecraft.synth/.MainActivity`. Klarum polls every 50 frames and offers "Replace the original clip" or "Add at playhead".
- **Records:** `.klarum-sent.json` lists the files Klarum sent. `.klarum-links.json` maps each sent file to its project, track id, start and clip.

## Related apps

- **Plachord**, the user's chord-theory app: `D:\Craft Anything\piano-companion-v7-0-1016-premium\app`. It exports progressions that the CHORDS page imports ("FROM PLACHORD").

## State as of 2026-12-25

- **Done:**
  - Mixer FX: 8 insert slots, sends/returns, master FX, live Auto-Tune.
  - BlobTune link both ways.
  - Per-track SOUND picker.
  - New UI on every page: OSC, FX, MATRIX, GLOBAL, ARP, PLAY, FILES, CHORDS, and Studio's arrange, mixer and piano roll.
  - Desktop build and APK both pass.
- **The user has not tested the new UI yet.** Expect feedback from them.
- **Open question for the user:** keep or remove the Auto-Tune mixer effect, now that BlobTune exists?
- **Known gaps:**
  - The piano roll hides the project toolbar, so export is reached from Arrange.
  - The OSC page's bottom row (envelopes, LFOs, macros) is only restyled through the shared widgets.
  - Old `osc_panel`, `sub_panel` and `noise_panel` in `ui.rs` are dead code and give warnings.
