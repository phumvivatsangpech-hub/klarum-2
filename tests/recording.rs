//! Recording, quantize and export formats.
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;
use wavecraft::dsp::engine::Ev;
use wavecraft::dsp::wavetable::Bank;
use wavecraft::export::{self, Format, Options, WavBits};
use wavecraft::record::{self, Grid, Layer, Take, TimedEv, PPQ};

fn ev(tick: u32, ev: Ev) -> TimedEv {
    TimedEv { tick, ev }
}

/// Two bars at 120 BPM: C4, E4, G4 a little off the grid.
fn sample_take() -> Take {
    let mut t = Take { name: "Test".into(), bpm: 120.0, length: 2 * record::ticks_per_bar(), ..Default::default() };
    let events = vec![
        ev(30, Ev::NoteOn(60, 0.8)),
        ev(PPQ - 50, Ev::NoteOff(60)),
        ev(PPQ + 70, Ev::NoteOn(64, 0.5)),
        ev(2 * PPQ, Ev::NoteOff(64)),
        ev(2 * PPQ, Ev::Cc(1, 0.5)),
        ev(3 * PPQ - 20, Ev::NoteOn(67, 1.0)),
        ev(3 * PPQ + 10, Ev::Bend(0.25)),
        ev(4 * PPQ, Ev::NoteOff(67)),
    ];
    t.layers = vec![Layer::new(wavecraft::presets::factory()[0].clone(), events)];
    t
}

fn play(t: &Take) -> Vec<TimedEv> {
    t.playable_events(&t.layers[0].events)
}

#[test]
fn ticks_and_samples_round_trip() {
    for &bpm in &[60.0f32, 120.0, 137.5, 200.0] {
        for &sr in &[44100.0f32, 48000.0] {
            for t in [0u32, 1, 479, 960, 12345, 1_000_000] {
                let s = record::ticks_to_samples(t, bpm, sr);
                assert_eq!(record::samples_to_ticks(s, bpm, sr), t, "bpm {bpm} sr {sr} tick {t}");
            }
        }
    }
    // one quarter at 120 BPM is half a second
    assert_eq!(record::ticks_to_samples(PPQ, 120.0, 48000.0), 24000);
}

#[test]
fn quantize_moves_notes_to_the_grid_and_keeps_their_length() {
    let mut t = sample_take();
    t.quantize = Some(Grid::Quarter);
    let p = play(&t);
    let ons: Vec<u32> = p.iter().filter(|e| matches!(e.ev, Ev::NoteOn(..))).map(|e| e.tick).collect();
    assert_eq!(ons, vec![0, PPQ, 3 * PPQ]);
    // C4 was 30..910 long (880 ticks): it now ends at 880
    let off60 = p.iter().find(|e| e.ev == Ev::NoteOff(60)).unwrap().tick;
    assert_eq!(off60, PPQ - 50 - 30);
    // controllers stay where they were
    assert!(p.iter().any(|e| e.tick == 2 * PPQ && e.ev == Ev::Cc(1, 0.5)));
    // half strength moves half way
    t.q_strength = 0.5;
    let p = play(&t);
    let on64 = p.iter().find(|e| e.ev == Ev::NoteOn(64, 0.5)).unwrap().tick;
    assert_eq!(on64, PPQ + 35);
    // sorted
    assert!(p.windows(2).all(|w| w[0].tick <= w[1].tick));
}

#[test]
fn hanging_notes_are_closed_at_the_end() {
    let mut t = sample_take();
    t.layers[0].events.push(ev(5 * PPQ, Ev::NoteOn(72, 0.7)));
    let p = play(&t);
    let last = p.iter().rev().find(|e| e.ev == Ev::NoteOff(72)).expect("note 72 closed");
    assert_eq!(last.tick, t.length - 1);
}

#[test]
fn loops_wrap_and_repeat() {
    let mut t = sample_take();
    t.loop_bars = Some(2);
    t.quantize = Some(Grid::Quarter);
    t.layers[0].events.push(ev(t.length - 10, Ev::NoteOn(70, 0.6))); // quantizes onto the loop end -> start
    t.layers[0].events.push(ev(t.length - 5, Ev::NoteOff(70)));
    let p = play(&t);
    assert!(p.iter().all(|e| e.tick < t.length));
    let (rep, len) = t.repeated_events(&t.layers[0].events, 3);
    assert_eq!(len, 3 * t.length);
    assert_eq!(rep.len(), 3 * p.len());
}

#[test]
fn midi_file_reads_back() {
    let t = sample_take();
    let bytes = export::midi(&t, 1);
    let smf = midly::Smf::parse(&bytes).expect("valid MIDI file");
    assert_eq!(smf.header.timing, midly::Timing::Metrical(midly::num::u15::new(PPQ as u16)));
    // tempo track + one track per layer
    assert_eq!(smf.tracks.len(), 2);
    let mut tempo = None;
    for e in &smf.tracks[0] {
        if let midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(us)) = e.kind {
            tempo = Some(us.as_int());
        }
    }
    let mut tick = 0u32;
    let mut notes = vec![];
    for e in &smf.tracks[1] {
        tick += e.delta.as_int();
        match e.kind {
            midly::TrackEventKind::Midi { message: midly::MidiMessage::NoteOn { key, vel }, .. } => {
                notes.push((tick, key.as_int(), vel.as_int()))
            }
            _ => {}
        }
    }
    assert_eq!(tempo, Some(500_000));
    assert_eq!(notes, vec![(30, 60, 102), (PPQ + 70, 64, 64), (3 * PPQ - 20, 67, 127)]);
}

#[test]
fn audio_formats_have_valid_headers() {
    let bank = Arc::new(Bank::new(None));
    let t = sample_take();
    let p = AtomicU32::new(0);
    let c = AtomicBool::new(false);
    let (l, r) = export::render(&t, &bank, 44100, 1, &p, &c).unwrap();
    // at least the two bars (4 s), at most two bars + the longest tail
    assert!(l.len() >= 4 * 44100, "{}", l.len());
    assert!(l.len() as f32 <= (4.0 + export::MAX_TAIL_SECONDS) * 44100.0 + 64.0);
    assert!(l.iter().any(|x| x.abs() > 0.01), "the take made no sound");
    assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()));

    let w = export::wav(&l, &r, 44100, WavBits::I24);
    assert_eq!(&w[0..4], b"RIFF");
    assert_eq!(&w[8..16], b"WAVEfmt ");
    assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, l.len() * 6);
    assert_eq!(w.len(), 44 + l.len() * 6);

    let f = export::flac(&l, &r, 44100, 16).unwrap();
    assert_eq!(&f[0..4], b"fLaC");
    assert!(f.len() < l.len() * 4, "FLAC should be smaller than 16-bit PCM");

    let m = export::mp3(&l, &r, 44100, 192).unwrap();
    let sync = m.windows(2).position(|w| w[0] == 0xFF && w[1] & 0xE0 == 0xE0);
    assert!(sync.is_some(), "no MP3 frame found");
    assert!(m.len() > 10_000);
}

#[test]
fn rendering_is_repeatable() {
    let bank = Arc::new(Bank::new(None));
    let t = sample_take();
    let c = AtomicBool::new(false);
    let a = export::render(&t, &bank, 44100, 1, &AtomicU32::new(0), &c).unwrap();
    let b = export::render(&t, &bank, 44100, 1, &AtomicU32::new(0), &c).unwrap();
    assert_eq!(a.0.len(), b.0.len());
    assert!(a.0 == b.0 && a.1 == b.1, "two renders of the same take differ");
}

#[test]
fn takes_save_load_rename_delete() {
    let root = std::env::temp_dir().join(format!("wavecraft-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut t = sample_take();
    t.name = "My: take?".into();
    let p = record::save(&root, &mut t).unwrap();
    assert!(p.exists());
    let list = record::list(&root);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].layers, t.layers);
    assert_eq!(list[0].name, "My: take?");
    let mut t2 = list[0].clone();
    record::rename(&root, &mut t2, "Renamed").unwrap();
    assert!(!p.exists());
    assert_eq!(record::list(&root)[0].name, "Renamed");
    assert_eq!(record::next_name(&record::list(&root)), "Take 1");
    record::delete(&t2).unwrap();

    // a take saved before layers existed opens as one layer
    let old = format!(
        r#"{{"name":"Old","bpm":100.0,"length":3840,"patch":{},"events":[{{"tick":0,"ev":{{"NoteOn":[60,0.5]}}}}]}}"#,
        serde_json::to_string(&wavecraft::presets::factory()[1]).unwrap()
    );
    let op = record::dir(&root).join("Old.wctake.json");
    std::fs::write(&op, old).unwrap();
    let o = record::load(&op).unwrap();
    assert_eq!(o.layers.len(), 1);
    assert_eq!(o.layers[0].patch.name, wavecraft::presets::factory()[1].name);
    assert_eq!(o.layers[0].events.len(), 1);
    std::fs::remove_file(&op).unwrap();
    assert!(record::list(&root).is_empty());

    // a whole export job
    let bank = Arc::new(Bank::new(None));
    let opt = Options { format: Format::Midi, ..Default::default() };
    let job = export::Job::start(t2.clone(), bank, opt, root.clone());
    let res = loop {
        if let Some(r) = job.take_result() {
            break r;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let path = res.unwrap();
    assert_eq!(path.extension().unwrap(), "mid");
    assert_eq!(export::list(&root).len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

// ------------------------------------------------------------ transport (audio thread)

use wavecraft::dsp::engine::Engine;
use wavecraft::transport::{run_transport, LayerPlay, Range, TState, Transport};

fn block(t: &mut Transport, e: &mut Engine, inputs: Vec<Ev>, n: usize) -> Vec<f32> {
    let mut l = vec![0.0; n];
    let mut r = vec![0.0; n];
    run_transport(t, e, inputs, &mut l, &mut r, 48000.0);
    l
}

#[test]
fn count_in_then_records_with_sample_positions() {
    let bank = Arc::new(Bank::new(None));
    let mut e = Engine::new(48000.0, bank);
    let mut t = Transport::default();
    let bar = record::ticks_to_samples(record::ticks_per_bar(), 120.0, 48000.0); // 96000
    t.start_record(48000.0, 120.0, vec![], Range { start: 0, looped: None, end: 0 }, bar, true);
    assert_eq!(t.state, TState::CountIn);
    // the count-in clicks
    let first = block(&mut t, &mut e, vec![], 256);
    assert!(first.iter().any(|x| x.abs() > 0.05), "no metronome click");
    let mut left = bar - 256;
    while left > 0 {
        let n = left.min(256) as usize;
        block(&mut t, &mut e, vec![], n);
        left -= n as u64;
    }
    assert_eq!(t.state, TState::Recording);
    assert_eq!(t.pos, 0);
    block(&mut t, &mut e, vec![], 1000);
    block(&mut t, &mut e, vec![Ev::NoteOn(60, 0.9)], 500);
    block(&mut t, &mut e, vec![Ev::NoteOn(62, 0.9)], 500);
    let (_, rec) = t.stop();
    let rec = rec.unwrap();
    assert_eq!(rec.stop_pos, 2000);
    // both held notes were closed at the stop position
    assert_eq!(
        rec.events,
        vec![(1000, Ev::NoteOn(60, 0.9)), (1500, Ev::NoteOn(62, 0.9)), (2000, Ev::NoteOff(60)), (2000, Ev::NoteOff(62))]
    );
    assert_eq!(t.state, TState::Stopped);
}

#[test]
fn loop_overdub_layers_passes() {
    let bank = Arc::new(Bank::new(None));
    let mut e = Engine::new(48000.0, bank.clone());
    let mut t = Transport::default();
    let base = LayerPlay::new(Engine::new(48000.0, bank.clone()), vec![(100u64, Ev::NoteOn(48, 0.8)), (900, Ev::NoteOff(48))], 1.0);
    t.start_record(48000.0, 120.0, vec![base], Range { start: 0, looped: Some((0, 1000)), end: 0 }, 0, false);
    block(&mut t, &mut e, vec![], 300);
    block(&mut t, &mut e, vec![Ev::NoteOn(60, 0.7)], 400); // at 300, still held at the loop end
    block(&mut t, &mut e, vec![], 300); // reaches 1000 -> wraps
    assert_eq!(t.passes, 1);
    assert_eq!(t.pos, 0);
    // the first pass is now played back with the live sound: new note + its note-off at the loop end
    assert!(t.play.contains(&(300, Ev::NoteOn(60, 0.7))));
    assert!(t.play.contains(&(999, Ev::NoteOff(60))));
    block(&mut t, &mut e, vec![Ev::NoteOff(60)], 50);
    block(&mut t, &mut e, vec![Ev::NoteOn(64, 0.6)], 100);
    block(&mut t, &mut e, vec![Ev::NoteOff(64)], 10);
    let (_, rec) = t.stop();
    let rec = rec.unwrap();
    // only what was played is returned (not the base take)
    assert_eq!(
        rec.events,
        vec![
            (0, Ev::NoteOff(60)),
            (50, Ev::NoteOn(64, 0.6)),
            (150, Ev::NoteOff(64)),
            (300, Ev::NoteOn(60, 0.7)),
            (999, Ev::NoteOff(60)),
        ]
    );
}

#[test]
fn playback_is_sample_accurate_and_stops_at_the_end() {
    let bank = Arc::new(Bank::new(None));
    let patch = wavecraft::presets::factory()[0].clone();
    for o in &patch.osc {
        bank.load(&o.table);
    }
    let mut le = Engine::new(48000.0, bank.clone());
    le.set_patch(patch);
    let layer = LayerPlay::new(le, vec![(1234, Ev::NoteOn(60, 1.0)), (4000, Ev::NoteOff(60))], 1.0);
    // the live engine (what the keyboard plays) has a silent sound: all sound comes from the layer
    let mut e = Engine::new(48000.0, bank);
    let mut t = Transport::default();
    t.start_play(48000.0, 120.0, vec![layer], Range { start: 0, looped: None, end: 5000 }, false);
    let a = block(&mut t, &mut e, vec![], 1024);
    assert!(a.iter().all(|x| *x == 0.0), "sound before the first note");
    let b = block(&mut t, &mut e, vec![], 1024);
    let pre = b[..1234 - 1024].iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(pre < 1e-6, "sound before the note: {pre} {:?}", &b[..8]);
    let c = block(&mut t, &mut e, vec![], 1024);
    let d = block(&mut t, &mut e, vec![], 1024);
    let peak = b[1234 - 1024..].iter().chain(&c).chain(&d).fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > 1e-3, "the note did not start ({peak})");
    for _ in 0..2 {
        block(&mut t, &mut e, vec![], 1024);
    }
    assert_eq!(t.state, TState::Stopped);
    // a note played on the keyboard while stopped is not recorded anywhere
    block(&mut t, &mut e, vec![Ev::NoteOn(70, 1.0)], 64);
    assert!(t.rec.is_empty());
}

#[test]
fn every_layer_keeps_its_own_sound() {
    let bank = Arc::new(Bank::new(None));
    let presets = wavecraft::presets::factory();
    let mut t = sample_take();
    let first = t.layers[0].events.clone();
    t.layers.push(Layer::new(presets[5].clone(), first));
    assert_ne!(t.layers[0].patch.name, t.layers[1].patch.name);
    let c = AtomicBool::new(false);
    let both = export::render(&t, &bank, 44100, 1, &AtomicU32::new(0), &c).unwrap();
    let mut a = t.clone();
    a.layers[1].mute = true;
    let only_first = export::render(&a, &bank, 44100, 1, &AtomicU32::new(0), &c).unwrap();
    let mut b = t.clone();
    b.layers[0].mute = true;
    let only_second = export::render(&b, &bank, 44100, 1, &AtomicU32::new(0), &c).unwrap();
    // the mix is the sum of the layers rendered on their own
    let n = 4 * 44100;
    for i in (0..n).step_by(97) {
        let s = only_first.0.get(i).unwrap_or(&0.0) + only_second.0.get(i).unwrap_or(&0.0);
        assert!((both.0[i] - s).abs() < 1e-4, "sample {i}");
    }
    assert!(only_first.0[..n] != only_second.0[..n], "the two layers sound the same");
    // MIDI: one track per layer, each on its own channel
    let bytes = export::midi(&t, 1);
    let smf = midly::Smf::parse(&bytes).unwrap();
    assert_eq!(smf.tracks.len(), 3);
    let chan = |k: usize| {
        smf.tracks[k].iter().find_map(|e| match e.kind {
            midly::TrackEventKind::Midi { channel, .. } => Some(channel.as_int()),
            _ => None,
        })
    };
    assert_eq!((chan(1), chan(2)), (Some(0), Some(1)));
}
