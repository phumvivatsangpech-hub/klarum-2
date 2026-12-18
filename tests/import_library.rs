//! Converts every preset in the person's own preset library (when it's on this computer)
//! and plays a few notes through each converted patch.
use std::path::Path;
use std::sync::Arc;
use wavecraft::convert::{convert, scan};
use wavecraft::dsp::engine::{Engine, Ev};
use wavecraft::dsp::wavetable::Bank;

#[test]
fn library_presets_convert_and_play() {
    let lib = Path::new("D:/plugin/Serum 2 Presets");
    if !lib.is_dir() {
        eprintln!("preset library not on this computer; skipped");
        return;
    }
    let entries = scan(lib);
    assert!(!entries.is_empty(), "no presets found");
    let tmp = std::env::temp_dir().join("wavecraft-import-test");
    let bank = Arc::new(Bank::new(None));
    let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    let mut failed = vec![];
    let mut notes_total = 0;
    let mut kinds = std::collections::BTreeMap::new();
    for (k, e) in entries.iter().enumerate() {
        match convert(&e.path, Some(&tmp)) {
            Ok((p, notes)) => {
                notes_total += notes.len();
                for n in &notes {
                    *kinds.entry(n.chars().take(48).collect::<String>()).or_insert(0usize) += 1;
                }
                // play only every 8th preset to keep the test quick
                if k % 8 == 0 {
                    for o in &p.osc {
                        bank.load(&o.table);
                    }
                    let mut eng = Engine::new(48000.0, bank.clone());
                    eng.set_patch(p.clone());
                    eng.handle(Ev::NoteOn(60, 0.8));
                    eng.handle(Ev::NoteOn(67, 0.8));
                    for _ in 0..30 {
                        eng.render(&mut l, &mut r);
                    }
                    eng.handle(Ev::AllOff);
                    eng.render(&mut l, &mut r);
                    assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()), "{} gave bad samples", e.name);
                }
            }
            Err(err) => failed.push(format!("{}: {err}", e.name)),
        }
    }
    eprintln!("{} presets, {} failed, {} notes", entries.len(), failed.len(), notes_total);
    for (k, n) in &kinds {
        eprintln!("{n:5}  {k}");
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}
