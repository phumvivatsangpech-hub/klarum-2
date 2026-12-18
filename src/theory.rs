#![allow(dead_code)]
//! Music theory engine, written from MECHANICS.md (chords, spelling, inversions,
//! reverse lookup, scales, harmonization).
//! (Ported from the Piano Companion rebuild, the user's own theory app; kept in step with it.)

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAJOR: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
pub const CIRCLE: [i32; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];
pub const CIRCLE_MINOR: [i32; 12] = [9, 4, 11, 6, 1, 8, 3, 10, 5, 0, 7, 2];
pub const INTERVAL_NAMES: [&str; 25] = [
    "U", "m2", "M2", "m3", "M3", "P4", "TT", "P5", "m6", "M6", "m7", "M7", "P8", "m9", "M9", "m10",
    "M10", "P11", "TT8", "P12", "m13", "M13", "m14", "M14", "P15",
];
const ROMAN: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];

// ---------------------------------------------------------------- notes

/// A spelled note: letter index (C=0 .. B=6, may go past 6 for higher octaves
/// inside a chord or scale) and accidental (-2..=2).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Note {
    pub letter: i32,
    pub acc: i32,
}

impl Note {
    pub const fn new(letter: i32, acc: i32) -> Self {
        Note { letter, acc }
    }
    pub fn pc(&self) -> i32 {
        (MAJOR[self.letter.rem_euclid(7) as usize] + self.acc).rem_euclid(12)
    }
    /// The original's note value: letter + accidental, raised by 12 only when below 0
    /// (so Cb = 11 but B# = 12). Used by the lookup rankings.
    pub fn value(&self) -> i32 {
        let v = MAJOR[self.letter.rem_euclid(7) as usize] + self.acc;
        if v < 0 {
            v + 12
        } else {
            v
        }
    }
    pub fn base(&self) -> Note {
        Note::new(self.letter.rem_euclid(7), self.acc)
    }
}

pub const C: Note = Note::new(0, 0);

pub const ROOTS21: [Note; 21] = [
    Note::new(0, -1), Note::new(0, 0), Note::new(0, 1),
    Note::new(1, -1), Note::new(1, 0), Note::new(1, 1),
    Note::new(2, -1), Note::new(2, 0), Note::new(2, 1),
    Note::new(3, -1), Note::new(3, 0), Note::new(3, 1),
    Note::new(4, -1), Note::new(4, 0), Note::new(4, 1),
    Note::new(5, -1), Note::new(5, 0), Note::new(5, 1),
    Note::new(6, -1), Note::new(6, 0), Note::new(6, 1),
];

pub const ROOTS17: [Note; 17] = [
    Note::new(0, 0), Note::new(0, 1), Note::new(1, -1), Note::new(1, 0), Note::new(1, 1),
    Note::new(2, -1), Note::new(2, 0), Note::new(3, 0), Note::new(3, 1), Note::new(4, -1),
    Note::new(4, 0), Note::new(4, 1), Note::new(5, -1), Note::new(5, 0), Note::new(5, 1),
    Note::new(6, -1), Note::new(6, 0),
];

/// One spelling per pitch class: sharps or flats for the black keys.
pub fn note_for_pc(pc: i32, sharp: bool) -> Note {
    let pc = pc.rem_euclid(12);
    if let Some(i) = MAJOR.iter().position(|&m| m == pc) {
        return Note::new(i as i32, 0);
    }
    if sharp {
        let i = MAJOR.iter().position(|&m| m == pc - 1).unwrap();
        Note::new(i as i32, 1)
    } else {
        let i = MAJOR.iter().position(|&m| m == pc + 1).unwrap();
        Note::new(i as i32, -1)
    }
}

/// The major scale of a root, spelled (letters relative: root.letter + i).
pub fn major_of(root: Note) -> [Note; 7] {
    let mut out = [C; 7];
    for i in 0..7 {
        let letter = root.letter.rem_euclid(7) + i as i32;
        let target = root.pc() + MAJOR[i];
        let natural = MAJOR[letter.rem_euclid(7) as usize];
        let mut acc = (target - natural).rem_euclid(12);
        if acc > 6 {
            acc -= 12;
        }
        out[i] = Note::new(letter, acc);
    }
    out
}

// ---------------------------------------------------------------- notation

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Notation {
    English,
    Italian,
    Russian,
    Japanese,
    German,
    French,
    Korean,
    Chinese,
    Numbers,
}

impl Notation {
    pub const ALL: [Notation; 9] = [
        Notation::English, Notation::Italian, Notation::Russian, Notation::Japanese,
        Notation::German, Notation::French, Notation::Korean, Notation::Chinese, Notation::Numbers,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            Notation::English => "English (C D E)",
            Notation::Italian => "Italian (Do Re Mi)",
            Notation::Russian => "Russian (До Ре Ми)",
            Notation::Japanese => "Japanese (ハ ニ ホ)",
            Notation::German => "German (C D E ... H)",
            Notation::French => "French (Do Ré Mi)",
            Notation::Korean => "Korean (도 레 미)",
            Notation::Chinese => "Chinese (一 二 三)",
            Notation::Numbers => "Numbers (1 2 3)",
        }
    }
}

/// Whether ♯ ♭ glyphs are available (a symbol font was loaded).
pub static FANCY_ACCIDENTALS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn acc_str(acc: i32) -> &'static str {
    let fancy = FANCY_ACCIDENTALS.load(std::sync::atomic::Ordering::Relaxed);
    match (acc, fancy) {
        (2, true) => "𝄪",
        (2, false) => "x",
        (1, true) => "♯",
        (1, false) => "#",
        (-1, true) => "♭",
        (-1, false) => "b",
        (-2, true) => "𝄫",
        (-2, false) => "bb",
        _ => "",
    }
}

pub fn acc_symbol(acc: i32) -> &'static str {
    acc_str(acc)
}

pub fn note_name(n: Note, notation: Notation) -> String {
    let l = n.letter.rem_euclid(7) as usize;
    let a = n.acc;
    match notation {
        Notation::English => format!("{}{}", ["C", "D", "E", "F", "G", "A", "B"][l], acc_str(a)),
        Notation::Italian => format!("{}{}", ["Do", "Re", "Mi", "Fa", "Sol", "La", "Si"][l], acc_str(a)),
        Notation::French => format!("{}{}", ["Do", "Ré", "Mi", "Fa", "Sol", "La", "Si"][l], acc_str(a)),
        Notation::Russian => format!("{}{}", ["До", "Ре", "Ми", "Фа", "Соль", "Ля", "Си"][l], acc_str(a)),
        Notation::Korean => format!("{}{}", ["도", "레", "미", "파", "솔", "라", "시"][l], acc_str(a)),
        Notation::Chinese => format!("{}{}", ["一", "二", "三", "四", "五", "六", "七"][l], acc_str(a)),
        Notation::Numbers => format!("{}{}", acc_str(a), l + 1),
        Notation::Japanese => {
            let base = ["ハ", "ニ", "ホ", "ヘ", "ト", "イ", "ロ"][l];
            let pre = match a {
                2 => "重嬰",
                1 => "嬰",
                -1 => "変",
                -2 => "重変",
                _ => "",
            };
            format!("{pre}{base}")
        }
        Notation::German => {
            let naturals = ["C", "D", "E", "F", "G", "A", "H"];
            let flats = ["Ces", "Des", "Es", "Fes", "Ges", "As", "B"];
            let sharps = ["Cis", "Dis", "Eis", "Fis", "Gis", "Ais", "His"];
            match a {
                0 => naturals[l].to_string(),
                1 => sharps[l].to_string(),
                2 => format!("{}is", sharps[l]),
                -1 => flats[l].to_string(),
                -2 => {
                    if l == 6 {
                        "Heses".to_string()
                    } else {
                        format!("{}es", flats[l])
                    }
                }
                _ => naturals[l].to_string(),
            }
        }
    }
}

pub fn interval_name(semis: i32) -> String {
    if semis >= 0 && (semis as usize) < INTERVAL_NAMES.len() {
        INTERVAL_NAMES[semis as usize].to_string()
    } else {
        format!("{semis}")
    }
}

// ---------------------------------------------------------------- chords

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Common,
    Basic,
    Ninths,
    Elevenths,
    Thirteenths,
}

impl Group {
    pub fn label(&self) -> &'static str {
        match self {
            Group::Common => "Common chords in the key",
            Group::Basic => "Common Chords",
            Group::Ninths => "Ninths",
            Group::Elevenths => "Elevenths",
            Group::Thirteenths => "Thirteenths",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChordType {
    pub id: u32,
    pub short: String,
    pub name: String,
    pub formula: Vec<i32>,
    /// accidental hint per formula index
    pub hints: Vec<(usize, i32)>,
    /// spelled degrees relative to the root (degree index, accidental)
    pub degrees: Vec<(i32, i32)>,
    pub group: Group,
    /// relative (common) chords: circle-of-fifths offset and major/minor
    pub rel: Option<(i32, bool)>,
}

impl ChordType {
    pub fn max_inversion(&self) -> usize {
        self.formula.len().saturating_sub(1)
    }
    pub fn is_relative(&self) -> bool {
        self.rel.is_some()
    }
    /// Display symbol after the root (the major triad is written "M", as in "CM").
    pub fn symbol(&self) -> &str {
        if self.id == 10 {
            "M"
        } else {
            &self.short
        }
    }
    fn hint(&self, i: usize) -> i32 {
        self.hints.iter().find(|h| h.0 == i).map(|h| h.1).unwrap_or(0)
    }
    pub fn is_minor_like(&self) -> bool {
        self.deg_acc(2) == Some(-1)
    }
    pub fn deg_acc(&self, deg: i32) -> Option<i32> {
        self.degrees.iter().find(|d| d.0 == deg).map(|d| d.1)
    }
    /// Major, minor, augmented or diminished third + fifth (MECHANICS: n.D()).
    pub fn has_triad_base(&self) -> bool {
        matches!((self.deg_acc(2), self.deg_acc(4)), (Some(0), Some(0)) | (Some(-1), Some(0)) | (Some(0), Some(1)) | (Some(-1), Some(-1)))
    }
    pub fn is_triad(&self) -> bool {
        self.degrees.len() == 3 && self.has_triad_base()
    }
    pub fn is_seventh(&self) -> bool {
        self.degrees.len() == 4 && self.deg_acc(6).is_some() && self.has_triad_base()
    }
}

/// Remove the "<sup>" markup used in the original names.
fn clean(s: &str) -> String {
    s.replace("<sup>o</sup>", "°")
        .replace("<sup>", "")
        .replace("</sup>", "")
}

fn index_of_major(v: i32) -> i32 {
    MAJOR.iter().position(|&m| m == v).map(|p| p as i32).unwrap_or(-1)
}

fn degree_with_acc(v: i32, acc: i32) -> i32 {
    if acc == 0 {
        return -1;
    }
    let base = v - acc;
    if !(0..12).contains(&base) {
        return -1;
    }
    index_of_major(base)
}

/// Spell one formula note relative to the root (MECHANICS: chord spelling).
fn spell_rel(formula: &[i32], hints: &[(usize, i32)], i: usize) -> (i32, i32) {
    let mut v = formula[i];
    let mut oct = 0;
    if v > 11 {
        oct = v / 12;
        v %= 12;
    }
    let d = index_of_major(v);
    if d > -1 {
        return (oct * 7 + d, 0);
    }
    let h = hints.iter().find(|h| h.0 == i).map(|h| h.1).unwrap_or(0);
    let d = degree_with_acc(v, h);
    if d > -1 {
        return (oct * 7 + d, h);
    }
    let d = degree_with_acc(v, 1);
    (oct * 7 + d.max(0), 1)
}

const F_M5: u32 = 1;
const F_P5: u32 = 2;
const F_SUS2: u32 = 4;
const F_SUS4: u32 = 8;
const F_7: u32 = 16;
const F_M9: u32 = 32;
const F_P9: u32 = 64;

struct Builder {
    list: Vec<ChordType>,
}

impl Builder {
    fn make(id: u32, short: &str, name: &str, formula: &[i32], hints: &[(usize, i32)], group: Group, rel: Option<(i32, bool)>) -> ChordType {
        let mut c = ChordType {
            id,
            short: short.to_string(),
            name: name.to_string(),
            formula: formula.to_vec(),
            hints: hints.to_vec(),
            degrees: vec![],
            group,
            rel,
        };
        c.degrees = (0..c.formula.len()).map(|i| spell_rel(&c.formula, &c.hints, i)).collect();
        c
    }
    fn g(&mut self, id: u32, short: &str, name: &str, formula: &[i32], hints: &[(usize, i32)], group: Group) {
        self.f(id, 0, short, name, formula, hints, group);
    }
    fn rel(&mut self, id: u32, short: &str, name: &str, formula: &[i32], hints: &[(usize, i32)], off: i32, major: bool) {
        let c = Self::make(id, short, name, formula, hints, Group::Common, Some((off, major)));
        self.list.push(c);
    }
    #[allow(clippy::too_many_arguments)]
    fn f(&mut self, id: u32, flags: u32, short: &str, name: &str, formula: &[i32], hints: &[(usize, i32)], group: Group) {
        let base = Self::make(id, short, name, formula, hints, group, None);
        self.list.push(base.clone());
        if flags == 0 {
            return;
        }
        let mut next = id * 100;
        let mut push = |b: &mut Builder, mut c: ChordType| {
            c.id = next;
            next += 1;
            c.degrees = (0..c.formula.len()).map(|i| spell_rel(&c.formula, &c.hints, i)).collect();
            b.list.push(c);
        };
        if flags & F_SUS2 != 0 {
            let mut c = base.clone();
            c.formula[1] = 2;
            c.name = format!("{} sus2", c.name);
            c.short = format!("{}sus2", c.short);
            push(self, c);
        }
        if flags & F_SUS4 != 0 {
            let mut c = base.clone();
            c.formula[1] = 5;
            c.name = format!("{} sus4", c.name);
            c.short = format!("{}sus4", c.short);
            push(self, c);
        }
        if flags & F_M5 != 0 {
            let mut c = base.clone();
            c.formula[2] -= 1;
            c.name = format!("{} -5{}", c.name, if id == 20 { ", ø" } else { "" });
            c.short = format!("{}-5", c.short);
            c.hints.push((2, -1));
            push(self, c);
        }
        if flags & F_P5 != 0 {
            let mut c = base.clone();
            c.formula[2] += 1;
            c.name = format!("{} +5", c.name);
            c.short = format!("{}+5", c.short);
            c.hints.push((2, 1));
            push(self, c);
        }
        if flags & F_7 != 0 {
            let mut c = base.clone();
            c.formula[3] = 10;
            c.name = format!("{} 7", c.name);
            c.short = format!("{}7", c.short);
            if let Some(p) = c.hints.iter().position(|h| h.0 == 3) {
                c.hints.remove(p);
            }
            c.hints.push((3, -1));
            push(self, c);
        }
        if flags & F_M9 != 0 {
            let mut c = base.clone();
            c.formula[4] -= 1;
            c.name = format!("{} -9", c.name);
            c.short = format!("{}-9", c.short);
            c.hints.push((4, -1));
            push(self, c);
        }
        if flags & F_P9 != 0 {
            let mut c = base.clone();
            c.formula[4] += 1;
            c.name = format!("{} +9", c.name);
            c.short = format!("{}+9", c.short);
            c.hints.push((4, 1));
            push(self, c);
        }
    }
}

const B: i32 = -1; // flat hint
const S: i32 = 1; // sharp hint

pub fn build_chords(show9: bool, show11: bool, show13: bool) -> Vec<ChordType> {
    use Group::*;
    let mut b = Builder { list: vec![] };
    b.rel(1, "I", "Tonic", &[0, 4, 7], &[], 0, true);
    b.rel(2, "IV", "Sub-Dominant", &[0, 4, 7], &[], -1, true);
    b.rel(3, "V", "Dominant", &[0, 4, 7], &[], 1, true);
    b.rel(4, "V7", "Dominant 7th", &[0, 4, 7, 10], &[(3, B)], 1, true);
    b.rel(5, "VIm", "Tonic", &[0, 3, 7], &[(1, B)], 0, false);
    b.rel(6, "IIm", "Sub-Dominant", &[0, 3, 7], &[(1, B)], -1, false);
    b.rel(7, "III", "Mediant", &[0, 3, 7], &[(1, B)], 1, false);
    b.rel(8, "III7", "Mediant 7th", &[0, 3, 7, 10], &[(1, B), (3, B)], 1, false);
    b.rel(9, "VII°7", "Leading tone 7th", &[0, 3, 6, 10], &[(1, B), (2, B), (3, B)], 5, true);

    b.g(10, "M", "Major", &[0, 4, 7], &[], Basic);
    b.g(11, "m", "Minor", &[0, 3, 7], &[(1, B)], Basic);
    b.g(12, &clean("<sup>o</sup>"), "Diminished", &[0, 3, 6], &[(1, B), (2, B)], Basic);
    b.g(13, "+", "Augmented", &[0, 4, 8], &[(2, S)], Basic);
    b.g(14, "sus2", "Suspended 2nd", &[0, 2, 7], &[], Basic);
    b.g(15, "sus4", "Suspended 4th", &[0, 5, 7], &[], Basic);
    b.g(16, "-5", "Flat Fifth", &[0, 4, 6], &[(2, B)], Basic);
    b.g(100, "5", "Fifth", &[0, 7], &[], Basic);
    b.g(17, "6", "Sixth", &[0, 4, 7, 9], &[], Basic);
    b.g(18, "m6", "Minor 6th", &[0, 3, 7, 9], &[(1, B)], Basic);
    b.f(19, F_SUS2 | F_SUS4 | F_M5 | F_P5, "7", "Seventh", &[0, 4, 7, 10], &[(3, B)], Basic);
    b.f(20, F_M5 | F_P5, "m7", "Minor 7th", &[0, 3, 7, 10], &[(1, B), (3, B)], Basic);
    // Diminished 7th is given by explicit degrees: 1, b3, b5, bb7
    {
        let mut c = Builder::make(21, "°7", "Diminished 7th, -5", &[0, 3, 6, 9], &[], Basic, None);
        c.degrees = vec![(0, 0), (2, -1), (4, -1), (6, -2)];
        b.list.push(c);
    }
    b.f(22, F_SUS2 | F_SUS4 | F_M5 | F_P5, "M7", "Major 7th, Δ7", &[0, 4, 7, 11], &[], Basic);
    b.f(23, F_M5 | F_P5, "m,M7", "Minor, Major 7th", &[0, 3, 7, 11], &[(1, B)], Basic);
    b.g(24, "7/6", "Seven-Six", &[0, 4, 7, 9, 10], &[(4, B)], Basic);
    b.g(104, "add9", "Added 9th", &[0, 4, 7, 14], &[], Basic);
    b.g(105, "madd9", "Minor Added 9th", &[0, 3, 7, 14], &[(1, B)], Basic);
    if show9 {
        b.f(25, F_SUS4 | F_M5 | F_P5 | F_7, "9", "Ninth", &[0, 4, 7, 10, 14], &[(3, B)], Ninths);
        b.g(101, "M9", "Major Ninth", &[0, 4, 7, 11, 14], &[], Ninths);
        b.f(26, F_M5 | F_P5 | F_7, "m9", "Minor Ninth", &[0, 3, 7, 10, 14], &[(1, B), (3, B)], Ninths);
        b.f(27, F_SUS4 | F_M5 | F_P5 | F_7, "-9", "Flat Ninth", &[0, 4, 7, 10, 13], &[(3, B), (4, B)], Ninths);
        b.f(28, F_M5 | F_P5 | F_7, "m-9", "Minor, Flat 9th", &[0, 3, 7, 10, 13], &[(1, B), (3, B), (4, B)], Ninths);
        b.f(29, F_SUS4 | F_M5 | F_P5 | F_7, "9+", "Augmented Ninth", &[0, 4, 7, 10, 15], &[(3, B), (4, S)], Ninths);
        b.g(30, "9/6", "Nine-Six", &[0, 4, 7, 9, 14], &[], Ninths);
        b.g(31, "m9/6", "Minor Nine-Six", &[0, 3, 7, 9, 14], &[(1, B)], Ninths);
    }
    b.g(106, "add11", "Added 11th", &[0, 4, 7, 17], &[], Basic);
    b.g(107, "madd11", "Minor Added 11th", &[0, 3, 7, 17], &[(1, B)], Basic);
    if show11 {
        b.f(32, F_M5 | F_P5 | F_7 | F_M9 | F_P9, "11", "Eleventh", &[0, 4, 7, 10, 14, 17], &[(3, B)], Elevenths);
        b.g(102, "M11", "Major 11th", &[0, 4, 7, 11, 14, 17], &[], Elevenths);
        b.f(33, F_M5 | F_P5 | F_7 | F_M9, "m11", "Minor Eleventh", &[0, 3, 7, 10, 14, 17], &[(1, B), (3, B)], Elevenths);
        b.f(34, F_P5 | F_7 | F_M9 | F_P9, "11+", "Augmented 11th", &[0, 4, 7, 10, 14, 18], &[(3, B), (5, S)], Elevenths);
        b.f(35, F_P5 | F_7 | F_M9, "m11+", "Minor Augm. 11th", &[0, 3, 7, 10, 14, 18], &[(1, B), (3, B), (5, S)], Elevenths);
    }
    b.g(108, "add13", "Added 13th", &[0, 4, 7, 21], &[], Basic);
    b.g(109, "madd13", "Minor Added 13th", &[0, 3, 7, 21], &[(1, B)], Basic);
    if show13 {
        b.f(36, F_M5 | F_P5 | F_7 | F_M9 | F_P9, "13", "Thirteenth", &[0, 4, 7, 10, 14, 17, 21], &[(3, B)], Thirteenths);
        b.g(103, "M13", "Major 13th", &[0, 4, 7, 11, 14, 17, 21], &[], Thirteenths);
        b.f(37, F_M5 | F_P5 | F_7 | F_M9, "m13", "Minor Thirteenth", &[0, 3, 7, 10, 14, 17, 21], &[(1, B), (3, B)], Thirteenths);
        b.f(38, F_P5 | F_7 | F_M9 | F_P9, "13#11", "13th Augm. 11th", &[0, 4, 7, 10, 14, 18, 21], &[(3, B), (5, S)], Thirteenths);
        b.f(39, F_M5 | F_7 | F_M9, "m13#11", "Min. 13th Augm. 11th", &[0, 3, 7, 10, 14, 18, 21], &[(1, B), (3, B), (5, S)], Thirteenths);
    }
    for c in b.list.iter_mut() {
        c.short = clean(&c.short);
        c.name = clean(&c.name);
        let _ = c.hint(0);
    }
    b.list
}

/// A chord chosen by the user: root, type id and inversion.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ChordRef {
    pub root: Note,
    pub id: u32,
    pub inv: usize,
}

#[derive(Clone, Debug)]
pub struct ChordInst {
    pub cref: ChordRef,
    /// the root actually used (relative chords move it)
    pub root: Note,
    /// semitones from C of the first octave (after inversion and normalising)
    pub values: Vec<i32>,
    /// spelled notes in the same order as values
    pub notes: Vec<Note>,
    /// degrees in the same order (degree index, accidental)
    pub degrees: Vec<(i32, i32)>,
}

// ---------------------------------------------------------------- scales

#[derive(Clone, Debug)]
pub struct ScaleType {
    pub id: u32,
    pub name: String,
    pub desc: bool,
    pub degrees: Vec<i32>,
    pub accs: Vec<i32>,
}

impl ScaleType {
    pub fn note_count(&self) -> usize {
        self.degrees.len()
    }
}

pub fn load_scales(text: &str) -> Vec<ScaleType> {
    let mut out = vec![];
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() < 5 {
            continue;
        }
        let id: u32 = parts[0].parse().unwrap_or(0);
        let name = parts[1].to_string();
        let desc = parts[2] == "desc";
        let mut degrees: Vec<i32> = parts[3].split(',').filter_map(|s| s.parse().ok()).collect();
        let mut accs = vec![0; degrees.len()];
        for a in parts[4].split(',').filter(|s| !s.is_empty()) {
            let mut it = a.split(':');
            let idx: usize = it.next().and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
            let acc = match it.next().unwrap_or("") {
                "#" => 1,
                "b" => -1,
                "bb" => -2,
                "x" => 2,
                _ => 0,
            };
            if idx < accs.len() {
                accs[idx] = acc;
            }
        }
        if (name == "Raga Suha Kanada" || name == "Maqam Nahawand") && degrees.len() > 3 && degrees[3] == 0 {
            degrees[3] = 3;
        }
        out.push(ScaleType { id, name, desc, degrees, accs });
    }
    out
}

pub const MAJOR_SCALE_ID: u32 = 268;
/// Popular scale ids (rank 80 in lookups).
pub const POPULAR_SCALES: [u32; 26] = [3, 104, 110, 112, 115, 172, 207, 209, 210, 243, 260, 268, 388, 389, 434, 445, 457, 458, 467, 468, 478, 491, 498, 960, 966, 1012];
/// Favourite scales before the user changes them (used by the relative-scales list).
pub const DEFAULT_FAVOURITE_SCALES: [u32; 10] = [268, 172, 445, 388, 389, 68, 69, 468, 478, 467];

/// Number of spelled notes of a scale with `n` degrees: the closing octave is added from 4 degrees up.
pub fn notes_len(n: usize) -> usize {
    if n < 4 {
        n
    } else {
        n + 1
    }
}

// ---------------------------------------------------------------- engine

pub struct Theory {
    pub chords: Vec<ChordType>,
    pub scales: Vec<ScaleType>,
    by_id: HashMap<u32, usize>,
    candidates: Vec<Candidate>,
    key_scores: HashMap<Note, i32>,
}

struct Candidate {
    cref: ChordRef,
    values: Vec<i32>,
    len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeFilter {
    All,
    Major,
    Minor,
    Diminished,
    Augmented,
    Sevenths,
    Ninths,
    Elevenths,
    Thirteenths,
}

impl TypeFilter {
    pub const ALL: [TypeFilter; 9] = [
        TypeFilter::All, TypeFilter::Major, TypeFilter::Minor, TypeFilter::Diminished,
        TypeFilter::Augmented, TypeFilter::Sevenths, TypeFilter::Ninths, TypeFilter::Elevenths,
        TypeFilter::Thirteenths,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            TypeFilter::All => "All types",
            TypeFilter::Major => "Major",
            TypeFilter::Minor => "Minor",
            TypeFilter::Diminished => "Diminished",
            TypeFilter::Augmented => "Augmented",
            TypeFilter::Sevenths => "Sevenths",
            TypeFilter::Ninths => "Ninths",
            TypeFilter::Elevenths => "Elevenths",
            TypeFilter::Thirteenths => "Thirteenths",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Suggestion {
    pub label: String,
    pub cref: ChordRef,
}

#[derive(Clone, Debug, Default)]
pub struct Harmony {
    pub triads: Vec<Suggestion>,
    pub sevenths: Vec<Suggestion>,
    pub secondary_dominants: Vec<Suggestion>,
    pub secondary_leading: Vec<Suggestion>,
    pub other: Vec<Suggestion>,
}

impl Theory {
    pub fn new(scales_text: &str, show9: bool, show11: bool, show13: bool) -> Self {
        let scales = load_scales(scales_text);
        let mut t = Theory {
            chords: vec![],
            scales,
            by_id: HashMap::new(),
            candidates: vec![],
            key_scores: HashMap::new(),
        };
        for r in ROOTS21 {
            let maj = major_of(r);
            let sharps: i32 = maj.iter().filter(|n| n.acc > 0).map(|n| n.acc).sum();
            let flats: i32 = maj.iter().filter(|n| n.acc < 0).map(|n| -n.acc).sum();
            let score = if sharps > 0 { sharps } else { flats };
            t.key_scores.insert(r, score);
        }
        t.set_chord_options(show9, show11, show13);
        t
    }

    pub fn set_chord_options(&mut self, show9: bool, show11: bool, show13: bool) {
        self.chords = build_chords(show9, show11, show13);
        self.by_id = self.chords.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        // candidates for the reverse lookup: chord type × inversion × 21 roots
        let mut cands = vec![];
        for c in self.chords.iter().filter(|c| c.id > 9) {
            for inv in 0..7usize {
                if c.max_inversion() >= inv {
                    for r in ROOTS21 {
                        let inst = self.instance(ChordRef { root: r, id: c.id, inv }).unwrap();
                        cands.push(Candidate { cref: inst.cref, values: inst.values, len: c.formula.len() });
                    }
                }
            }
        }
        self.candidates = cands;
    }

    pub fn chord(&self, id: u32) -> Option<&ChordType> {
        self.by_id.get(&id).map(|&i| &self.chords[i])
    }

    pub fn key_score(&self, n: Note) -> i32 {
        *self.key_scores.get(&n.base()).unwrap_or(&0)
    }

    /// Root used by a relative (common) chord: moved around the circle of fifths.
    pub fn relative_root(&self, c: &ChordType, key: Note) -> Note {
        let Some((off, major)) = c.rel else { return key };
        let mut r = key.base();
        if off > 0 {
            for _ in 0..off {
                r = major_of(r)[4].base();
            }
        } else {
            for _ in 0..(-off) {
                r = major_of(r)[3].base();
            }
        }
        if !major {
            r = major_of(r)[5].base();
        }
        r
    }

    pub fn instance(&self, cref: ChordRef) -> Option<ChordInst> {
        let c = self.chord(cref.id)?;
        let root = self.relative_root(c, cref.root);
        let base = root.pc();
        let mut values: Vec<i32> = c.formula.iter().map(|f| base + f).collect();
        let mut degrees = c.degrees.clone();
        let inv = cref.inv.min(c.max_inversion());
        for _ in 0..inv {
            let v = values.remove(0) + 12;
            let d = degrees.remove(0);
            let idx = values.iter().position(|&x| x >= v).unwrap_or(values.len());
            values.insert(idx, v);
            degrees.insert(idx, (d.0 + 7, d.1));
        }
        let min = *values.iter().min().unwrap_or(&0);
        let shift = (min / 12) * 12;
        for v in values.iter_mut() {
            *v -= shift;
        }
        let maj = major_of(root);
        let notes = degrees
            .iter()
            .map(|&(d, a)| {
                let p = maj[(d % 7) as usize];
                Note::new((d / 7) * 7 + p.letter, p.acc + a)
            })
            .collect();
        Some(ChordInst { cref: ChordRef { root: cref.root, id: cref.id, inv }, root, values, notes, degrees })
    }

    pub fn chord_name(&self, cref: &ChordRef, notation: Notation) -> String {
        let Some(c) = self.chord(cref.id) else { return "?".into() };
        if c.is_relative() {
            let inst = self.instance(*cref).unwrap();
            return format!("{} ({}{})", c.short, note_name(inst.root, notation), if c.rel.unwrap().1 { "" } else { "m" });
        }
        let mut s = format!("{}{}", note_name(cref.root, notation), c.symbol());
        if cref.inv > 0 {
            if let Some(inst) = self.instance(*cref) {
                s = format!("{}/{}", s, note_name(inst.notes[0], notation));
            }
        }
        s
    }

    /// Reverse lookup: notes (semitones, any octave) → matching chords, best first.
    pub fn reverse(&self, input: &[i32], exact_count: bool, without_inversions: bool, root: Option<Note>, filter: TypeFilter) -> Vec<ChordRef> {
        if input.is_empty() {
            return vec![];
        }
        let mut sorted = input.to_vec();
        sorted.sort();
        sorted.dedup();
        let norm = normalize_input(&sorted);
        let mut low = norm.clone();
        low.sort();
        let mut found: Vec<(i32, usize)> = vec![];
        for (i, cand) in self.candidates.iter().enumerate() {
            if let Some(r) = root {
                if cand.cref.root != r {
                    continue;
                }
            }
            if without_inversions && cand.cref.inv > 0 {
                continue;
            }
            if exact_count && cand.len != norm.len() {
                continue;
            }
            if filter != TypeFilter::All && !self.passes_filter(filter, cand) {
                continue;
            }
            if !norm.iter().all(|v| cand.values.contains(v)) {
                continue;
            }
            found.push((self.score(cand, &low), i));
        }
        found.sort_by_key(|f| f.0); // stable, keeps list order on ties
        found.into_iter().map(|(_, i)| self.candidates[i].cref).collect()
    }

    fn passes_filter(&self, f: TypeFilter, cand: &Candidate) -> bool {
        let Some(c) = self.chord(cand.cref.id) else { return false };
        match f {
            TypeFilter::All => true,
            TypeFilter::Major => c.len3() && c.deg_acc(2) == Some(0) && c.deg_acc(4) == Some(0),
            TypeFilter::Minor => c.len3() && c.deg_acc(2) == Some(-1) && c.deg_acc(4) == Some(0),
            TypeFilter::Diminished => c.deg_acc(2) == Some(-1) && c.deg_acc(4) == Some(-1),
            TypeFilter::Augmented => c.deg_acc(2) == Some(0) && c.deg_acc(4) == Some(1),
            TypeFilter::Sevenths => c.formula.len() == 4 || c.deg_acc(6).is_some(),
            TypeFilter::Ninths => c.group == Group::Ninths,
            TypeFilter::Elevenths => c.group == Group::Elevenths,
            TypeFilter::Thirteenths => c.group == Group::Thirteenths,
        }
    }

    fn score(&self, cand: &Candidate, input: &[i32]) -> i32 {
        let mut s = match cand.cref.id {
            10 => 10,
            11 => 20,
            12 => 30,
            13 => 40,
            19 => 50,
            22 => 60,
            20 => 70,
            _ => return 1000,
        };
        if cand.cref.inv > 0 {
            s += 10;
        }
        if s < 100 && input[0] == cand.cref.root.value() {
            s -= 15;
        }
        if input.len() == cand.len {
            s -= 50;
        }
        s + self.key_score(cand.cref.root) + input.len() as i32 * 20
    }

    // ----- scales

    pub fn scale(&self, id: u32) -> Option<&ScaleType> {
        self.scales.iter().find(|s| s.id == id)
    }

    /// Spelled scale notes, including the closing octave note.
    pub fn scale_notes(&self, s: &ScaleType, root: Note) -> Vec<Note> {
        let maj = major_of(root.base());
        let mut out: Vec<Note> = s
            .degrees
            .iter()
            .zip(s.accs.iter())
            .map(|(&d, &a)| {
                let p = maj[(d % 7) as usize];
                Note::new(p.letter + 7 * (d / 7), p.acc + a)
            })
            .collect();
        if s.desc {
            out.push(maj[0]);
        } else {
            out.push(Note::new(maj[0].letter + 7, maj[0].acc));
        }
        out
    }

    /// Playable semitone values going up (or down) from the root, with the octave.
    pub fn scale_values(&self, s: &ScaleType, root: Note) -> Vec<i32> {
        let notes = self.scale_notes(s, root);
        let mut v: Vec<i32> = vec![0; notes.len()];
        for i in 0..notes.len() {
            v[i] = notes[i].pc() + if s.desc { 12 } else { 0 };
            if i > 0 {
                if s.desc {
                    if v[i - 1] < v[i] {
                        v[i] -= 12;
                    }
                } else if v[i - 1] > v[i] {
                    v[i] += 12;
                }
            }
        }
        v
    }

    pub fn scale_pcs(&self, s: &ScaleType, root: Note) -> Vec<i32> {
        let mut pcs: Vec<i32> = self.scale_notes(s, root).iter().map(|n| n.pc()).collect();
        pcs.pop();
        pcs
    }

    /// Rank of a scale for a set of input keys (MECHANICS: scale lookup ranking).
    /// Lower is better. `input_min` is the lowest input key.
    pub fn scale_rank(&self, input_min: i32, input_len: usize, s: &ScaleType, root: Note) -> i32 {
        let mut r = match s.id {
            268 => 10,
            3 => 20,
            260 => 30,
            434 => 40,
            110 => 50,
            498 => 60,
            243 => 70,
            id if POPULAR_SCALES.contains(&id) => 80,
            _ => 1000,
        };
        if r < 100 && input_min == root.value() {
            r -= 100;
        }
        if input_len + 1 == notes_len(s.note_count()) {
            r -= 50;
        }
        r + self.key_score(root)
    }

    /// Scales on any of the 21 roots that contain every input key, best first, at most 100.
    pub fn find_scales(&self, input: &[i32], root_filter: Option<Note>) -> Vec<(Note, u32)> {
        if input.is_empty() {
            return vec![];
        }
        let mut sorted = input.to_vec();
        sorted.sort();
        let mut out: Vec<(i32, Note, u32)> = vec![];
        for s in self.scales.iter() {
            for root in ROOTS21 {
                if root_filter.is_some_and(|f| f.base() != root) {
                    continue;
                }
                let sp = self.scale_pcs(s, root);
                if sorted.iter().all(|p| sp.contains(&p.rem_euclid(12))) {
                    out.push((self.scale_rank(sorted[0], sorted.len(), s, root), root, s.id));
                }
            }
        }
        out.sort_by_key(|x| x.0);
        out.truncate(100);
        out.into_iter().map(|(_, r, id)| (r, id)).collect()
    }

    /// Similar scales among the favourites: same length, sharing all but at most one note
    /// (counting the closing octave), with the share in percent (MECHANICS: relative scales).
    pub fn similar_scales(&self, s: &ScaleType, root: Note, favourites: &[u32]) -> Vec<(Note, u32, i32)> {
        let mut cur = self.scale_values(s, root);
        let len = notes_len(s.note_count());
        cur.truncate(len);
        let mut sorted = cur.clone();
        sorted.sort();
        let share = |other: &[i32]| -> i32 {
            let m = other.iter().filter(|v| cur.iter().any(|c| c.rem_euclid(12) == v.rem_euclid(12))).count();
            ((m as f32 / len as f32) * 100.0).round() as i32
        };
        let mut out: Vec<(i32, Note, u32, i32)> = vec![];
        for o in self.scales.iter().filter(|o| favourites.contains(&o.id)) {
            if notes_len(o.note_count()) != len {
                continue;
            }
            for r in ROOTS21 {
                let mut ov = self.scale_values(o, r);
                ov.truncate(len);
                let m = sorted.iter().filter(|v| ov.iter().any(|x| x.rem_euclid(12) == v.rem_euclid(12))).count();
                if m + 1 < len {
                    continue;
                }
                out.push((self.scale_rank(sorted[0], sorted.len(), o, r), r, o.id, share(&ov)));
            }
        }
        out.sort_by_key(|x| x.0);
        out.truncate(100);
        out.retain(|x| !(x.2 == s.id && x.1 == root.base()));
        out.sort_by_key(|x| -x.3);
        out.into_iter().map(|(_, r, id, p)| (r, id, p)).collect()
    }

    /// Every chord type whose notes all belong to the scale, on each scale note.
    pub fn chords_in_scale(&self, s: &ScaleType, root: Note) -> Vec<(usize, ChordRef)> {
        let notes = self.scale_notes(s, root);
        let pcs = self.scale_pcs(s, root);
        let mut out = vec![];
        let mut seen_roots = vec![];
        for (i, n) in notes.iter().enumerate().take(notes.len() - 1) {
            let r = n.base();
            if seen_roots.contains(&r) {
                continue;
            }
            seen_roots.push(r);
            for c in self.chords.iter().filter(|c| c.id > 9) {
                let ok = c.formula.iter().all(|f| pcs.contains(&(r.pc() + f).rem_euclid(12)));
                if ok {
                    out.push((i, ChordRef { root: r, id: c.id, inv: 0 }));
                }
            }
        }
        out
    }

    /// Roman numeral label of a chord relative to a tonic.
    pub fn roman(&self, tonic: Note, cref: &ChordRef) -> String {
        let Some(c) = self.chord(cref.id) else { return String::new() };
        let dist = (cref.root.letter - tonic.letter).rem_euclid(7);
        let expected = (tonic.pc() + MAJOR[dist as usize]).rem_euclid(12);
        let mut diff = (cref.root.pc() - expected).rem_euclid(12);
        if diff > 6 {
            diff -= 12;
        }
        let prefix = match diff {
            d if d < 0 => "b",
            d if d > 0 => "#",
            _ => "",
        };
        let minor = c.deg_acc(2) == Some(-1);
        let mut numeral = ROMAN[dist as usize].to_string();
        let mut suffix = c.short.clone();
        if minor {
            numeral = numeral.to_lowercase();
            suffix = suffix.replacen('m', "", 1);
        } else {
            suffix = suffix.replacen('M', "", 1);
        }
        format!("{prefix}{numeral}{suffix}")
    }

    /// Chord suggestions in a key (MECHANICS: harmonization).
    pub fn harmonize(&self, s: &ScaleType, root: Note) -> Harmony {
        let mut h = Harmony::default();
        let all = self.chords_in_scale(s, root);
        let notes = self.scale_notes(s, root);
        let n = s.note_count();
        let mut used = vec![false; all.len()];
        for (k, (_, cr)) in all.iter().enumerate() {
            let c = self.chord(cr.id).unwrap();
            if c.is_triad() {
                h.triads.push(Suggestion { label: self.roman(root, cr), cref: *cr });
                used[k] = true;
            } else if c.is_seventh() {
                h.sevenths.push(Suggestion { label: self.roman(root, cr), cref: *cr });
                used[k] = true;
            }
        }
        // first triad / seventh found on each degree decides the case of "V/x"
        let first_on = |deg: usize, sevenths: bool| -> Option<&ChordRef> {
            let ids: &[u32] = if sevenths { &[22, 20, 2000, 19, 1902] } else { &[10, 11, 12, 13] };
            all.iter().find(|(i, cr)| *i == deg && ids.contains(&cr.id)).map(|(_, cr)| cr)
        };
        if n >= 5 {
            let fifth = notes[4.min(n - 1)].base();
            let dom_scale = self.scale_notes(s, fifth);
            for deg in 1..n {
                for &sev in &[false, true] {
                    let Some(target) = first_on(deg, sev) else { continue };
                    let tc = self.chord(target.id).unwrap();
                    if tc.deg_acc(4) == Some(-1) {
                        continue; // no dominant of a diminished chord
                    }
                    let r = dom_scale[deg].base();
                    let id = if sev { 19 } else { 10 };
                    let mut num = ROMAN[(target.root.letter - root.letter).rem_euclid(7) as usize].to_string();
                    if tc.is_minor_like() {
                        num = num.to_lowercase();
                    }
                    let label = if sev { format!("V7/{num}") } else { format!("V/{num}") };
                    h.secondary_dominants.push(Suggestion { label, cref: ChordRef { root: r, id, inv: 0 } });
                }
            }
        }
        if n >= 6 {
            let below = note_for_pc(root.pc() - 1, root.acc > 0);
            let lt_scale = self.scale_notes(s, below);
            for deg in 1..n {
                for &sev in &[false, true] {
                    let Some(target) = first_on(deg, sev) else { continue };
                    let tc = self.chord(target.id).unwrap();
                    if tc.deg_acc(4) == Some(-1) {
                        continue;
                    }
                    let r = lt_scale[deg].base();
                    let id = if sev { 2000 } else { 12 };
                    let mut num = ROMAN[(target.root.letter - root.letter).rem_euclid(7) as usize].to_string();
                    if tc.is_minor_like() {
                        num = num.to_lowercase();
                    }
                    let label = if sev { format!("viiø7/{num}") } else { format!("vii°/{num}") };
                    h.secondary_leading.push(Suggestion { label, cref: ChordRef { root: r, id, inv: 0 } });
                }
            }
        }
        for (k, (_, cr)) in all.iter().enumerate() {
            if !used[k] {
                h.other.push(Suggestion { label: self.roman(root, cr), cref: *cr });
            }
        }
        h
    }
}

impl ChordType {
    fn len3(&self) -> bool {
        self.formula.len() == 3
    }
}

/// Remove duplicated pitch classes from the ends and move the lowest note into the first octave.
pub fn normalize_input(sorted: &[i32]) -> Vec<i32> {
    let mut list: Vec<i32> = sorted.to_vec();
    if list.is_empty() {
        return list;
    }
    loop {
        let mut counts: HashMap<i32, usize> = HashMap::new();
        for v in &list {
            *counts.entry(v.rem_euclid(12)).or_default() += 1;
        }
        let dups: Vec<i32> = counts.iter().filter(|(_, &c)| c > 1).map(|(&k, _)| k).collect();
        if dups.is_empty() {
            break;
        }
        let min = *list.iter().min().unwrap();
        let max = *list.iter().max().unwrap();
        let min_dup = dups.contains(&min.rem_euclid(12));
        let max_dup = dups.contains(&max.rem_euclid(12));
        if min_dup && max_dup {
            let mut without_min = list.clone();
            without_min.retain(|&v| v != min);
            let mut without_max = list.clone();
            without_max.retain(|&v| v != max);
            let span = |l: &Vec<i32>| l.iter().max().unwrap() - l.iter().min().unwrap();
            list = if span(&without_min) < span(&without_max) { without_min } else { without_max };
        } else if min_dup {
            list.retain(|&v| v != min);
        } else if max_dup {
            list.retain(|&v| v != max);
        } else {
            break;
        }
    }
    let min = *list.iter().min().unwrap();
    let shift = (min / 12) * 12;
    list.iter().map(|v| v - shift).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t() -> Theory {
        Theory::new(include_str!("../data/scales.txt"), true, true, true)
    }
    #[test]
    fn c_major_chord() {
        let th = t();
        let i = th.instance(ChordRef { root: C, id: 10, inv: 0 }).unwrap();
        assert_eq!(i.values, vec![0, 4, 7]);
        let i = th.instance(ChordRef { root: C, id: 10, inv: 1 }).unwrap();
        assert_eq!(i.values, vec![4, 7, 12]);
        let names: Vec<String> = i.notes.iter().map(|n| note_name(*n, Notation::English)).collect();
        assert_eq!(names, vec!["E", "G", "C"]);
    }
    #[test]
    fn spelling() {
        let th = t();
        let eb = Note::new(2, -1);
        let i = th.instance(ChordRef { root: eb, id: 20, inv: 0 }).unwrap();
        let names: Vec<String> = i.notes.iter().map(|n| note_name(*n, Notation::English)).collect();
        assert_eq!(names, vec!["Eb", "Gb", "Bb", "Db"]);
        let i = th.instance(ChordRef { root: C, id: 21, inv: 0 }).unwrap();
        let names: Vec<String> = i.notes.iter().map(|n| note_name(*n, Notation::English)).collect();
        assert_eq!(names, vec!["C", "Eb", "Gb", "Bbb"]);
    }
    #[test]
    fn reverse_c_major() {
        let th = t();
        let r = th.reverse(&[60, 64, 67], false, false, None, TypeFilter::All);
        assert_eq!(r[0], ChordRef { root: C, id: 10, inv: 0 });
        let r = th.reverse(&[64, 67, 72], false, false, None, TypeFilter::All);
        assert_eq!(r[0], ChordRef { root: C, id: 10, inv: 1 });
    }
    #[test]
    fn scales() {
        let th = t();
        assert_eq!(th.scales.len(), 1027);
        let maj = th.scale(MAJOR_SCALE_ID).unwrap();
        assert_eq!(th.scale_values(maj, Note::new(5, 0)), vec![9, 11, 13, 14, 16, 18, 20, 21]);
        let h = th.harmonize(maj, C);
        let labels: Vec<&str> = h.triads.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, vec!["I", "ii", "iii", "IV", "V", "vi", "vii°"]);
    }
    #[test]
    fn scale_lookup_order() {
        // C E G B, lowest C: the order seen in the original's scale lookup
        let th = t();
        let r = th.find_scales(&[0, 4, 7, 11], None);
        let names: Vec<String> = r.iter().take(8).map(|(n, id)| format!("{} {}", note_name(*n, Notation::English), th.scale(*id).unwrap().name)).collect();
        assert_eq!(names, vec!["C Major", "C Lydian", "C Ionian", "G Major", "B# Major", "A Aeolian", "E Aeolian", "Fb Aeolian"]);
        let maj = th.scale(MAJOR_SCALE_ID).unwrap();
        let sim = th.similar_scales(maj, C, &DEFAULT_FAVOURITE_SCALES);
        // the original's "Relative" list for C Major (reference picture 21)
        let sim_names: Vec<String> = sim.iter().take(9).map(|(n, id, p)| format!("{} {} ({}%)", note_name(*n, Notation::English), th.scale(*id).unwrap().name, p)).collect();
        assert_eq!(
            sim_names,
            vec![
                "B# Major (100%)",
                "A Melodic Minor ▼ (100%)",
                "A Natural Minor (100%)",
                "C Melodic Minor ▲ (88%)",
                "F Major (88%)",
                "G Major (88%)",
                "E# Major (88%)",
                "D Melodic Minor ▼ (88%)",
                "D Natural Minor (88%)"
            ]
        );
    }
    #[test]
    fn relative() {
        let th = t();
        let c = th.chord(6).unwrap();
        assert_eq!(th.relative_root(c, C), Note::new(1, 0));
        let c = th.chord(9).unwrap();
        assert_eq!(th.relative_root(c, C), Note::new(6, 0));
    }
}
