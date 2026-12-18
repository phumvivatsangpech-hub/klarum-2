# Klarum 2 on Android

## The ready-made APK
**`dist/Klarum2.apk`** (inside the app folder) is ready to install on a 64-bit Android phone (Android 8.0 or newer).
1. Copy it to the phone (USB cable, Google Drive, LINE/Telegram to yourself...).
2. Open it on the phone in the Files app. Allow *Install unknown apps* for that app when Android asks.
3. Tap **Install**, then open **WaveCraft**. It runs in landscape.

It's signed with a private test key, so Android may warn that it comes from an unknown developer. That's expected.

To build the APK again after changes, run `powershell -ExecutionPolicy Bypass -File build-apk.ps1`.
This needs no Android Studio, only the Android SDK and NDK plus any Java 17+ JDK. It writes a new `dist/Klarum2.apk`.

## Building with Android Studio instead (optional)

### What you need (once)
1. **Android Studio** (it includes Java 17, Gradle and the Android SDK).
   In Android Studio: *Settings → Android SDK → SDK Tools* tick **NDK (Side by side)** and **Android SDK Platform-Tools**.
2. **Rust** with the Android target: `rustup target add aarch64-linux-android` (the build script does this for you).

### Build
Run in PowerShell inside this folder:

```
powershell -ExecutionPolicy Bypass -File build-android.ps1
```

This compiles the synth engine for 64-bit ARM phones and copies it into `android/app/src/main/jniLibs/arm64-v8a/`.
If Gradle and Java are on your PATH it also builds `app-release.apk`. Otherwise open the `android` folder in Android
Studio, wait for it to sync, plug in your phone (USB debugging on) and press **Run**.

### Install from Android Studio
- From Android Studio: press **Run**.
- Or with adb: `adb install -r android/app/build/outputs/apk/release/app-release.apk`.
- Requires Android 8.0 (API 26) or newer, 64-bit phone. The app runs in landscape.

## Bluetooth MIDI keyboard
1. Turn the keyboard on and put it in Bluetooth pairing mode.
2. Open WaveCraft. Allow the *Nearby devices* (Bluetooth) permission when asked.
3. Go to the **PLAY** or **GLOBAL** tab and press **Bluetooth MIDI** (GLOBAL: **Find Bluetooth MIDI keyboard**). The app scans for 10 seconds for
   Bluetooth-LE MIDI devices and connects to the first one it finds.
4. The MIDI status line shows the connected device. Play – notes, velocity, pitch bend, mod wheel and sustain pedal work.
5. USB MIDI keyboards (via an OTG adapter) are picked up automatically; press **Rescan** if not.

Tips: use headphones or a USB audio interface for lowest latency; lower the voice count in GLOBAL if the sound crackles on older phones.

## Your presets and wavetables
Saved presets (`Presets/*.json`) and imported wavetables (`Wavetables/*.wav`) live in the app's files folder
(`Android/data/com.wavecraft.synth/files/`). Copy WAV wavetables there over USB, then press **Rescan wavetable folder** in GLOBAL.

## Loading presets from the original synth on the phone

- **LOAD** in the top bar opens the phone's file picker; pick one or more `.SerumPreset` files (from Downloads, Drive, a USB stick...). They're copied into the app, appear in the preset menu under **Imported > Loaded**, and the first one opens right away.
- **LIBRARY** in the top bar opens the preset library page. **Choose library folder...** opens WaveCraft's own folder browser. The first time, it asks you to allow access to files (switch on *Allow access to manage all files* for WaveCraft). Then tap through to your library folder and press **Use this folder** (or type the folder's path on the library page); presets are read straight from there, with the wavetables in its `Tables` folder. (The phone's own folder picker refuses Download and the main storage on newer phones, so it's only offered as a backup.) (Presets loaded on their own use a built-in wavetable when theirs isn't on the phone.)

Presets are converted when picked: a close match, not exact.


If the picker doesn't open, the message line at the bottom says why.





## Recording and export
- The bar under the top bar records and plays: **REC** (press again to stop), **PLAY**, **STOP**, **BPM** (or **TAP** the beat),
  **CLICK** (metronome), **COUNT-IN** (one bar before recording), **LOOP** (with the number of bars) and **OVERDUB** (adds to the selected take).
- Each recording ("take") is made of **layers**. Every layer keeps the preset it was recorded with. To add a layer with a
  different sound: pick the take, choose another preset, switch on **OVERDUB** and press **REC**; the earlier layers play
  along with their own sounds. On the FILES page each layer can be muted, its volume set, its sound loaded or replaced, or deleted.
  Takes are kept in `Recordings/` in the app's files folder.
- The **FILES** page lists the takes: play, rename, duplicate, delete, quantize (1/4 to 1/32, with strength), and export to
  **WAV**, **MP3**, **FLAC** (all layers mixed) or **MIDI** (one track and channel per layer). Exported files go to `Exports/` and, on the phone, also to **Download/Klarum 2**
  (visible in the Files app). **Share** sends a file to LINE, Drive, e-mail and other apps.
- The app's internal package name stays `com.wavecraft.synth`, so installing over the old version keeps your presets and recordings.

## Studio (multitrack) and piano roll

The **STUDIO** tab holds projects with as many tracks as you like:

- **Instrument tracks** each keep their own synth sound and MIDI clips. Selecting a track puts
  its sound on the synth; changes you make on the OSC/FX pages go back into that track.
- **Audio tracks** hold microphone recordings and imported files (WAV, MP3, FLAC, OGG,
  M4A/AAC). On a phone, *Import audio* opens the file picker; the first microphone recording
  asks for permission (press REC again after allowing it). *Mic delay* moves recordings earlier
  to make up for the phone's input delay.
- Arm a track with **R**, then press **REC** in the bar at the top: a new clip is recorded on that
  track at the playhead, while the other tracks play. With *LOOP REGION* on, instrument
  recordings loop over the region (drag in the lower half of the bar ruler to set it).
- **MIXER** has volume, pan, mute/solo, a meter per track and the master. The three slots on
  each strip are where effects plug-ins will go later.
- **FILES › TO STUDIO** sends all layers of a take to the project (one track each); *To studio*
  beside a layer sends only that one. A take is copied, so the take itself stays as it was.
- **EXPORT** mixes the project to WAV/MP3/FLAC, or writes a MIDI file with one track per
  instrument track. Muted tracks are left out.
- **PIANO ROLL** (double-click a clip, or *Edit notes*): DRAW adds notes (drag to set the length,
  right-click deletes), SELECT drags a box. Drag notes to move them, drag their right end to
  resize. Quantize, transpose, duplicate and set velocity on the selected notes (or all). The
  lane at the bottom shows velocity, pitch bend or the mod wheel; draw in it to change them.
  Shortcuts on a computer: Delete, Ctrl+A, Ctrl+D, arrows (Shift = octave), Ctrl+Z / Ctrl+Y,
  Space to play.

Projects are saved by themselves a moment after each change, in `Projects/<name>/` (with their
audio in `Audio/`).

## Mixer effects

Every track in the MIXER has up to 8 effect slots. Tap **+ FX** to add one:
- **Klarum FX:** Reverb, Delay, Chorus, Flanger, Phaser, EQ, Compressor, Distortion, Filter, Hyper/Dimension, Bode, Utility.
- **Mixing tools:** Param EQ (4 bands + low cut), Limiter, Noise Gate, De-esser.
- **BlobTune:** Auto-Tune.

Using the slots:
- Tap an effect's name to open its controls under the mixer. There you can also move it earlier or later in the chain, reset it, or remove it.
- The dot next to each slot turns that effect on and off.

Each track also has two **sends**, **Rev** and **Dly**, that feed the **RET REVERB** and **RET DELAY** strips. On a phone, a shared reverb on a return uses much less CPU than a reverb on every track. The **MASTER** strip has its own slots too (for example a Limiter last).

The project export runs the same effects, so the file sounds like what you heard.

### Auto-Tune (BlobTune)
Auto-Tune pulls a voice to the notes of a key while it plays:
- **Key = Project key** uses the key of the progression on the CHORDS page.
- **Speed 0** gives the hard robot effect. Higher values sound more natural.
- **Humanize** lets vibrato through.

The recording itself is never changed: Auto-Tune works when the track plays, so you can change or remove it later. It delays the sound by about 25 ms while playing; the export makes up for this.

## Sending a clip to BlobTune

The BlobTune app edits a recorded voice note by note (pitch, timing, vibrato, formant). Klarum and BlobTune pass the audio through the folder **Download/BlobTune**. Klarum needs file access for this; it asks the first time.

1. In ARRANGE, select an audio clip and tap **To BlobTune**. Klarum saves the part of the recording that the clip plays to `Download/BlobTune/<project> - <clip>.wav` and opens BlobTune.
2. In BlobTune, open that file (Download, then BlobTune), edit it, and **Export** it as WAV. On a phone, BlobTune saves the export into the same folder.
3. Back in Klarum, tap **From BlobTune** to see that folder's audio files, newest first:
   - **Replace selected clip**: the clip plays the BlobTune version, in the same place. Undo brings back the old version.
   - **Add at playhead**: puts the file on the selected audio track, or on a new track.

The original recording stays in the project either way.

## Changing a MIDI track's sound

Each SYNTH track header in ARRANGE has a **SOUND** row:
- **< >** steps through the presets.
- Tapping the name opens the full preset menu.

The notes stay the same; only the sound changes, and you hear it at once, even while the project is playing. To fine-tune the track's sound, select the track: the synth pages (OSC, FX...) then edit that track's sound.
