//! Plays notes through every factory preset (the crash the person saw happened on the first key press).
use std::sync::Arc;
use wavecraft::dsp::engine::{Engine, Ev};
use wavecraft::dsp::wavetable::Bank;

#[test]
fn every_preset_plays_notes_without_failing() {
    let bank = Arc::new(Bank::new(None));
    let mut l = vec![0.0f32; 256];
    let mut r = vec![0.0f32; 256];
    for p in wavecraft::presets::factory() {
        let mut e = Engine::new(48000.0, bank.clone());
        e.set_patch(p.clone());
        for (i, n) in [60u8, 64, 67, 72, 48, 60].iter().enumerate() {
            e.handle(Ev::NoteOn(*n, 0.8));
            for _ in 0..8 {
                e.render(&mut l, &mut r);
            }
            if i % 2 == 1 {
                e.handle(Ev::NoteOff(*n));
            }
        }
        e.handle(Ev::Bend(0.5));
        e.handle(Ev::Cc(1, 0.7));
        for _ in 0..40 {
            e.render(&mut l, &mut r);
        }
        e.handle(Ev::AllOff);
        e.render(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()), "preset {} gave bad samples", p.name);
    }
}
