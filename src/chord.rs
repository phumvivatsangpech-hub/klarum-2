//! Names the chord being held, for the chord readout. The work is done by the chord engine in
//! [`crate::theory`] (from the Piano Companion rebuild): every chord type × inversion × root is
//! matched against the held notes and ranked the same way that app ranks them; the best one
//! is shown, with the notes spelled for that chord (E♭, not D#, in E♭ minor).
use crate::theory::{self, Notation, Theory};
use std::sync::OnceLock;

pub const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

#[derive(Clone, Debug, PartialEq)]
pub struct Chord {
    /// Chord symbol, e.g. "CM", "Am7", "CM/E"; for one note its name and octave ("C#4").
    pub name: String,
    /// Full name of the chord type, e.g. "Minor 7th" (empty for one note).
    pub full: String,
    /// The notes held, lowest first, spelled for the chord, e.g. "C3 E3 G3".
    pub notes: String,
    /// Root pitch class 0..11.
    pub root: Option<u8>,
    /// The next best names (other ways to read the same notes).
    pub others: Vec<String>,
}

/// The chord and scale engine (built once). 9ths, 11ths and 13ths on, as the piano app starts.
pub fn engine() -> &'static Theory {
    static T: OnceLock<Theory> = OnceLock::new();
    T.get_or_init(|| Theory::new(include_str!("../data/scales.txt"), true, true, true))
}

pub fn note_name(n: u8) -> String {
    format!("{}{}", NOTE_NAMES[(n % 12) as usize], n as i32 / 12 - 1)
}

/// Name the chord made by the held MIDI notes. None when nothing is held.
pub fn detect(held: &[u8]) -> Option<Chord> {
    let mut keys: Vec<u8> = held.to_vec();
    keys.sort_unstable();
    keys.dedup();
    let first = *keys.first()?;
    if keys.len() == 1 {
        return Some(Chord { name: note_name(first), full: String::new(), notes: note_name(first), root: Some(first % 12), others: vec![] });
    }
    let th = engine();
    let input: Vec<i32> = keys.iter().map(|k| *k as i32).collect();
    let res = th.reverse(&input, false, false, None, theory::TypeFilter::All);
    let names = |n: &theory::Note| theory::note_name(*n, Notation::English);
    let Some(best) = res.first() else {
        // nothing in the dictionary holds all of these notes: just list them
        let notes = keys.iter().map(|k| note_name(*k)).collect::<Vec<_>>().join(" ");
        return Some(Chord { name: "?".into(), full: String::new(), notes, root: None, others: vec![] });
    };
    let name = th.chord_name(best, Notation::English);
    let full = th.chord(best.id).map(|c| c.name.clone()).unwrap_or_default();
    // spell each held key the way the chord spells its pitch class
    let spelled = th.instance(*best).map(|i| i.notes).unwrap_or_default();
    let notes = keys
        .iter()
        .map(|k| {
            let pc = (*k % 12) as i32;
            match spelled.iter().find(|n| n.pc() == pc) {
                Some(n) => {
                    // B# and Cb sit in the next or previous octave's letter
                    let oct = (*k as i32 - n.acc) / 12 - 1;
                    format!("{}{}", names(n), oct)
                }
                None => note_name(*k),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    // other readings with the same number of notes (not bigger chords that merely contain
    // these notes, nor the same chord spelled another way, like B#M for CM)
    let count = {
        let mut pcs: Vec<u8> = keys.iter().map(|k| k % 12).collect();
        pcs.sort_unstable();
        pcs.dedup();
        pcs.len()
    };
    let mut seen = vec![(best.root.pc(), best.id)];
    let mut others = vec![];
    for c in res.iter().skip(1) {
        let Some(ct) = th.chord(c.id) else { continue };
        if ct.formula.len() != count || seen.contains(&(c.root.pc(), c.id)) {
            continue;
        }
        seen.push((c.root.pc(), c.id));
        others.push(th.chord_name(c, Notation::English));
        if others.len() == 3 {
            break;
        }
    }
    Some(Chord { name, full, notes, root: Some(best.root.pc() as u8), others })
}

#[cfg(test)]
mod tests {
    use super::detect;
    fn n(v: &[u8]) -> String {
        detect(v).unwrap().name
    }
    #[test]
    fn common_chords() {
        assert_eq!(n(&[60, 64, 67]), "CM");
        assert_eq!(n(&[57, 60, 64]), "Am");
        assert_eq!(n(&[64, 67, 72]), "CM/E");
        assert_eq!(n(&[55, 59, 62, 65]), "G7");
        assert_eq!(n(&[62, 65, 69, 72]), "Dm7");
        assert_eq!(n(&[60, 67]), "C5");
        assert_eq!(n(&[61]), "C#4");
        assert_eq!(detect(&[63, 66, 70]).unwrap().notes, "Eb4 Gb4 Bb4");
        assert!(detect(&[]).is_none());
    }
}
