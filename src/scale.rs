//! Keys and scales: their names, the notes they hold, and moving steps
//! along them. The project's scale and a voice's tuning share them.

use crate::engine::{MAX_CHORD, Step};

/// The scales there are: their names and the semitones above the key they
/// hold.
pub const SCALES: [(&str, &[u8]); 8] = [
    ("major", &[0, 2, 4, 5, 7, 9, 11]),
    ("minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("harmonic", &[0, 2, 3, 5, 7, 8, 11]),
    ("dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("pentatonic", &[0, 2, 4, 7, 9]),
    ("minor-pentatonic", &[0, 3, 5, 7, 10]),
    ("chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
];
/// Which of [`SCALES`] holds every note.
pub const CHROMATIC: u8 = SCALES.len() as u8 - 1;
const KEYS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// The key and scale `words` name, a key in semitones above C (`m` after it
/// for its minor scale; alone, its major one) and which of [`SCALES`]:
/// `F# dorian`, `Am`, `Bb` or `chromatic`.
pub fn named<'a>(words: impl Iterator<Item = &'a str>) -> Result<(u8, u8), String> {
    let (mut key, mut scale) = (None, None);
    for word in words {
        if let Some(i) = SCALES.iter().position(|s| s.0.eq_ignore_ascii_case(word)) {
            if scale.replace(i as u8).is_some() {
                return Err("give one scale".into());
            }
        } else if let Some((k, minor)) = key_named(word) {
            if key.replace(k).is_some() {
                return Err("give one key".into());
            }
            if minor && scale.replace(1).is_some() {
                return Err("give one scale".into());
            }
        } else {
            let names: Vec<&str> = SCALES.iter().map(|s| s.0).collect();
            return Err(format!("{word} is no key (C, F#m, Bb) or scale ({})", names.join(", ")));
        }
    }
    match (key, scale) {
        (Some(k), s) => Ok((k, s.unwrap_or(0))),
        (None, Some(CHROMATIC)) => Ok((0, CHROMATIC)),
        (None, Some(_)) => Err("give the scale's key, as in A minor".into()),
        (None, None) => Err("give a key and a scale (A minor), or chromatic".into()),
    }
}

/// The name of a key and scale as [`named`] reads it back.
pub fn name(key: u8, scale: u8) -> String {
    let name = SCALES[usize::from(scale.min(CHROMATIC))].0;
    if scale >= CHROMATIC { name.into() } else { format!("{} {name}", KEYS[usize::from(key % 12)]) }
}

/// The key `word` names, in semitones above C, and whether it is a minor.
fn key_named(word: &str) -> Option<(u8, bool)> {
    let mut chars = word.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let natural = KEYS.iter().position(|k| k.len() == 1 && k.starts_with(letter))? as i8;
    let rest = chars.as_str();
    let (sharp, rest) = match rest.as_bytes().first() {
        Some(b'#') => (1, &rest[1..]),
        Some(b'b') => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let minor = match rest {
        "" => false,
        "m" => true,
        _ => return None,
    };
    Some(((natural + sharp).rem_euclid(12) as u8, minor))
}

/// A key and a scale that leaves notes out: never the chromatic one, which
/// is no scale to keep to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale {
    key: u8,
    scale: u8,
}

impl Scale {
    /// The scale `scale` of [`SCALES`] on `key`, in semitones above C;
    /// `None` for the chromatic one or none there is.
    pub fn new(key: u8, scale: u8) -> Option<Scale> {
        (key < 12 && scale < CHROMATIC).then_some(Scale { key, scale })
    }

    /// Reads a scale as [`named`] does; `off` and `chromatic` are none.
    pub fn parse(text: &str) -> Result<Option<Scale>, String> {
        if text.trim().eq_ignore_ascii_case("off") {
            return Ok(None);
        }
        named(text.split_whitespace()).map(|(key, scale)| Scale::new(key, scale))
    }

    /// Its name, which [`Scale::parse`] reads back: `A minor`.
    pub fn name(self) -> String {
        name(self.key, self.scale)
    }

    /// Whether `note`, a MIDI note, is one of its notes in some octave.
    pub fn contains(self, note: u8) -> bool {
        let above = (note % 12 + 12 - self.key) % 12;
        SCALES[usize::from(self.scale)].1.contains(&above)
    }

    /// How many notes of `step` lie outside it.
    pub fn outside(self, step: &Step) -> usize {
        step.notes().filter(|&n| !self.contains(n)).count()
    }

    /// Its next note above `note`, or below, within MIDI's.
    fn next(self, note: u8, up: bool) -> Option<u8> {
        if up { (note + 1..128).find(|&n| self.contains(n)) } else { (0..note).rev().find(|&n| self.contains(n)) }
    }

    /// `step` with each of its notes moved to the next note of the scale. A
    /// chord keeps all its notes: one that would land on another, as only
    /// one from outside the scale can, goes on past it. A step with a note
    /// that has nowhere to go stays as it is.
    pub fn moved(self, step: Step, up: bool) -> Step {
        let mut notes: Vec<u8> = step.notes().collect();
        // From the end the others move away from.
        if !up {
            notes.reverse();
        }
        let mut before = None;
        for n in &mut notes {
            let taken = |to: u8| before.is_some_and(|b| if up { to <= b } else { to >= b });
            let to = self.next(*n, up).and_then(|to| if taken(to) { self.next(before?, up) } else { Some(to) });
            let Some(to) = to else { return step };
            *n = to;
            before = Some(to);
        }
        step.with_notes(&notes)
    }

    /// `step` with each note outside the scale moved to the nearest one in
    /// it, down where two are as near. One that lands on another note of the
    /// chord joins it.
    pub fn fitted(self, step: Step) -> Step {
        let near = |n: u8| {
            let at =
                |d: u8| [n.checked_sub(d), Some(n + d)].into_iter().flatten().find(|&n| n < 128 && self.contains(n));
            (0..12).find_map(at).unwrap_or(n)
        };
        let mut notes = [0; MAX_CHORD];
        let count = step.note_count();
        for (to, n) in notes.iter_mut().zip(step.notes()) {
            *to = near(n);
        }
        step.with_notes(&notes[..count])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale(text: &str) -> Scale {
        Scale::parse(text).unwrap().unwrap()
    }

    fn chord(notes: &[u8]) -> Step {
        Step::new(60, 90, 3).with_notes(notes)
    }

    fn notes(s: Step) -> Vec<u8> {
        s.notes().collect()
    }

    #[test]
    fn scales_are_named_and_read_back() {
        for key in 0..12 {
            for s in 0..CHROMATIC {
                let k = Scale::new(key, s).unwrap();
                assert_eq!(Scale::parse(&k.name()), Ok(Some(k)), "{}", k.name());
            }
        }
        for (text, name) in
            [("Am", "A minor"), ("bb", "A# major"), ("minor a", "A minor"), (" F#  DORIAN ", "F# dorian")]
        {
            assert_eq!(scale(text).name(), name, "{text}");
        }
        for none in ["off", " OFF ", "chromatic", "C chromatic"] {
            assert_eq!(Scale::parse(none), Ok(None), "{none}");
        }
        for (bad, why) in [
            ("", "give a key"),
            ("minor", "give the scale's key"),
            ("H minor", "H is no key"),
            ("A minor major", "one scale"),
            ("Am minor", "one scale"),
            ("A B minor", "one key"),
            ("A minor off", "off is no key"),
            ("A minor 80%", "80% is no key"),
        ] {
            let e = Scale::parse(bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        assert_eq!((Scale::new(12, 0), Scale::new(0, CHROMATIC)), (None, None));
    }

    #[test]
    fn a_scale_holds_its_notes_in_every_octave() {
        let held = |text: &str| (0..12).filter(|&n| scale(text).contains(n)).collect::<Vec<_>>();
        assert_eq!(held("C major"), [0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(held("A minor"), [0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(held("B major"), [1, 3, 4, 6, 8, 10, 11]);
        assert_eq!(held("E minor-pentatonic"), [2, 4, 7, 9, 11]);
        for n in 0..116 {
            assert_eq!(scale("F# dorian").contains(n), scale("F# dorian").contains(n + 12));
        }
        assert_eq!(scale("C major").outside(&chord(&[60, 61, 64, 70])), 2);
    }

    #[test]
    fn notes_move_along_the_scale_and_chords_by_degrees() {
        let c = scale("C major");
        let up = |n: &[u8]| notes(c.moved(chord(n), true));
        let down = |n: &[u8]| notes(c.moved(chord(n), false));
        assert_eq!((up(&[60]), up(&[64]), down(&[60])), (vec![62], vec![65], vec![59]));
        assert_eq!((up(&[61]), down(&[61])), (vec![62], vec![60]), "one outside goes to the next one in it");
        assert_eq!(up(&[60, 64, 67]), [62, 65, 69], "C major to D minor");
        assert_eq!(down(&[62, 65, 69]), [60, 64, 67]);
        // Two that would meet stay two.
        assert_eq!(up(&[69, 70]), [71, 72]);
        assert_eq!(down(&[70, 71]), [67, 69]);
        assert_eq!(up(&[60, 61, 62, 63]), [62, 64, 65, 67]);
        // The rest of the step stays.
        let s = c.moved(Step { chance: 40, offset: -3, ratchet: 2, ..chord(&[60, 64]) }, true);
        assert_eq!((s.velocity, s.length, s.chance, s.offset, s.ratchet), (90, 3, 40, -3, 2));
    }

    #[test]
    fn a_chord_at_midi_s_ends_keeps_its_shape() {
        let c = scale("C major");
        assert_eq!(notes(c.moved(chord(&[120, 127]), true)), [120, 127]);
        assert_eq!(notes(c.moved(chord(&[0, 4]), false)), [0, 4]);
        assert_eq!(notes(c.moved(chord(&[124, 125]), true)), [125, 127]);
        // No D# up there: C# major's highest note is 126.
        assert_eq!(notes(scale("C# major").moved(chord(&[126]), true)), [126]);
        assert_eq!(notes(scale("C# major").moved(chord(&[126, 127]), true)), [126, 127]);
    }

    #[test]
    fn notes_outside_go_to_the_nearest_in_the_scale_down_on_a_tie() {
        let fit = |s: &str, n: &[u8]| notes(scale(s).fitted(chord(n)));
        assert_eq!(fit("C major", &[61]), [60]);
        assert_eq!(fit("C major", &[60, 64, 70]), [60, 64, 69]);
        assert_eq!(fit("C major", &[60, 61, 64]), [60, 64], "it joins the note it lands on");
        // Three semitones between F and G# in A harmonic: each to its own.
        assert_eq!((fit("A harmonic", &[66]), fit("A harmonic", &[67])), (vec![65], vec![68]));
        assert_eq!((fit("B major", &[0]), fit("C# major", &[127])), (vec![1], vec![126]), "within MIDI's notes");
        for key in 0..12 {
            for s in 0..CHROMATIC {
                let k = Scale::new(key, s).unwrap();
                for n in 0..128 {
                    let to = k.fitted(chord(&[n]));
                    assert_eq!(k.outside(&to), 0);
                    assert!(to.note == n || !k.contains(n), "{} moved {n}", k.name());
                }
            }
        }
    }
}
