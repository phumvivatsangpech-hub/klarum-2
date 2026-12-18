# WaveCraft – how the sound engine works

WaveCraft is an original synth whose controls, ranges and defaults follow a commercial wavetable synth plugin.
These numbers come from studying that plugin's parameter table. No code, presets or wavetables were copied.
Every value is also listed in `mechanics.json`. A value marked *estimated* could not be found in the plugin's code,
so WaveCraft uses a reasonable choice of its own.

## Where the numbers come from
| What | Address in the studied binary | Evidence |
|---|---|---|
| Parameter table (343 entries × 0x50 bytes: name, min, max, default, skew) | table `0x1817d5c80`, filled by `sub_1804e8670` | ev_04d05e4a… |
| Envelope parameter entries | `0x1817d6770` (inside the same table) | ev_04d05e4a… |
| Mode / type names (oscillator, warp, filter, FX, mod sources) | string tables | finding fnd_1 |

## Core formula
Every knob stores a normalised position `n` from 0 to 1. The real value is:

```
value = min + (max - min) * n^skew
```

`skew` = 1 is linear. Higher skew gives finer control at the low end. Examples: envelope times 5, LFO rate 4, master 3, detune 2.
Frequencies (cutoff, EQ) use an exponential map: `f = min * (max/min)^n`.

## Global
- Master: knob 0.7, range 0..0.854, skew 3. Output gain = 0.854·n³·**2** (the ×2 headroom is *estimated*). Output is clipped at ±1.5.
- Voices: 8 (1–32). Pitch bend: ±2 semitones (up to ±24). Portamento: 0–8 s, skew 5.
- Velocity → amp 30 % (*estimated*). Unison pitch range 2 semitones (*estimated*).

## Oscillators (A, B, C + Sub + Noise)
- Level 0.75, pan 0. Unison 1–16 voices. Detune 0.25 (skew 2), blend 75 %. Start phase 180°, random phase 100 %.
- Detune modes: Linear, Super, Exp, Inv, Random. Stacks: octave and fifth stacks, center 12/24.
  The exact spread curve of each mode is *estimated*.
- Wavetables: frames of 2048 samples with band-limited copies for each octave. The frame position is interpolated.
- Warp modes (two slots): Sync, Bend±, PWM, Asym±, Flip, Mirror, Remap, Quantize, Odd/Even, LP/HP, FM/AM/RM from another oscillator.
- Sub: Sine, Rounded, Triangle, Saw, Square, Pulse; octave −1; level 0.75 (*estimated*).

## Filters (2, serial or parallel)
- Default type "MG Low 12". Cutoff about 420 Hz (8–22050 Hz, exponential); resonance 10 %.
- Families: low/high/band/peak/notch 6–24 dB, ladders, comb, flange, phase, formant, morph.
- The circuit models are *estimated*: state-variable filters plus ladder approximations with tanh drive.

## Envelopes (4)
- Attack 0.5 ms, Hold 0, Decay 1 s, Sustain 100 %, Release 15 ms. Each time is 0–32 s, skew 5.
- Envelope 1 is the amp envelope. Envelopes 2–4 default to sustain 0.
- Curve of each stage is −1..1. Defaults are 0 for attack and −0.2 for decay and release (*estimated*). Curve formula: `y = x^(2^(2.5·curve))` (*estimated*).

## LFOs (10), Macros (8), Matrix (32 slots)
- LFO rate 0–100 Hz, skew 4. Free default 6.25 Hz (*estimated*). Tempo sync default 1/4 bar.
- Default LFO shape: a 0→1→0 hump (*estimated*). Shapes can be drawn freely; each segment has its own curve.
- Modes: Trigger, Envelope (one shot), Free (shared phase). Rise, delay and smooth are in seconds.
- Matrix route: `source × amount` (bipolar or unipolar) is added to the target's normalised position, then clamped to 0..1.

## Effects (re-orderable rack)
Hyper/Dimension, Distortion, Flanger, Phaser, Chorus, Delay, Compressor, Reverb (Plate/Hall/Vintage/Abyss/Space), EQ, Filter, Frequency Shifter, Utility.
- Chorus: mix 50 %, delay 5 ms, depth 26 ms, feedback 9.5 %.
- Delay: mix 30 %, feedback 50 %, filter 849 Hz. Synced time map: 0.643 = 1/4, 0.5 = 1/8 dotted, 0.43 = 1/8, 0.215 = 1/16 (*estimated*).
- Reverb: mix 20 %, pre-delay 30.6 ms, low cut 80 Hz.
- Compressor: attack and release 90.1 ms; threshold −30 dB (*estimated*).
- EQ: bands at 210 Hz and 2050 Hz.
- All effect algorithms are generic textbook designs (*estimated*, see unknown unk_265e72fd4dcd9a67).

## Not copied
The plugin's factory presets and wavetables are vendor content, so WaveCraft doesn't include them.
It ships 32 original presets and built-in wavetables of its own. You can load your own wavetables as WAV files
(2048 samples per frame) through the GLOBAL tab.
