//! The clip view's layout: the song laid out in time, as columns of a
//! fixed number of pulses, and where each audio track's clips fall on it.
//!
//! Each song entry starts a column of its own, so an entry whose length is
//! not a whole number of columns ends on a shorter one. Times are in
//! seconds from the song's start, at the tempo each entry sets (held or
//! ramped), as the engine places clips: a clip starts on its entry's pulse
//! and plays its file's frames at the file's rate, until it ends or the
//! next clip on the track starts.

use crate::clip::{ClipAudio, ClipData};
use crate::engine::transport::span_frames;
use crate::project::Project;

/// The column lengths the view offers, in pulses, with their note values.
pub const UNITS: [(u16, &str); 6] = [(3, "1/32"), (6, "1/16"), (12, "1/8"), (24, "1/4"), (48, "1/2"), (96, "1/1")];

/// The song in time, a column of `unit` pulses at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    /// Each entry's start in seconds, its pulses, and its tempo at its start
    /// and change per 16th note.
    entries: Vec<(f64, u64, f64, f64)>,
    /// Where each entry's columns begin, then the total.
    first_col: Vec<usize>,
    /// The pulses before each entry, then the song's.
    prefix: Vec<u64>,
    unit: u64,
    end: f64,
}

impl Timeline {
    pub fn new(p: &Project, unit: u16) -> Self {
        let unit = u64::from(unit.max(1));
        let (mut entries, mut first_col) = (Vec::with_capacity(p.song.len()), Vec::with_capacity(p.song.len() + 1));
        let mut prefix = Vec::with_capacity(p.song.len() + 1);
        let (mut t, mut col, mut pulse) = (0.0, 0, 0);
        for (i, &pattern) in p.song.iter().enumerate() {
            let pulses = p.pattern_pulses(pattern).max(1);
            let (bpm, slope) = p.entry_tempo(i);
            entries.push((t, pulses, bpm, slope));
            first_col.push(col);
            prefix.push(pulse);
            t += span_frames(bpm, slope, pulses as f64 / 6.0, 1.0);
            col += pulses.div_ceil(unit) as usize;
            pulse += pulses;
        }
        first_col.push(col);
        prefix.push(pulse);
        Timeline { entries, first_col, prefix, unit, end: t }
    }

    /// Song entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The song's length in seconds.
    pub fn end(&self) -> f64 {
        self.end
    }

    /// Pulses in entry `e`.
    pub fn pulses(&self, e: usize) -> u64 {
        self.entries.get(e).map_or(0, |x| x.1)
    }

    pub fn unit(&self) -> u64 {
        self.unit
    }

    /// Seconds from the song's start to `pulse` pulses into entry `e`;
    /// a pulse past the entry's end goes on at its tempo, and an entry past
    /// the song's goes on from its end at the tempo the song ends with.
    pub fn seconds(&self, e: usize, pulse: f64) -> f64 {
        match self.entries.get(e) {
            Some(&(t, _, bpm, slope)) => t + span_frames(bpm, slope, pulse / 6.0, 1.0),
            None => self.end + span_frames(self.end_tempo(), 0.0, pulse / 6.0, 1.0),
        }
    }

    /// The tempo the song ends at.
    fn end_tempo(&self) -> f64 {
        self.entries.last().map_or(120.0, |&(_, pulses, bpm, slope)| bpm + slope * pulses as f64 / 6.0)
    }

    /// The song position `t` seconds in: the entry and the pulse into it
    /// (not a whole one), or `None` outside the song.
    pub fn position(&self, t: f64) -> Option<(usize, f64)> {
        if !(0.0..self.end).contains(&t) {
            return None;
        }
        let e = self.entries.partition_point(|x| x.0 <= t).saturating_sub(1);
        let (start, pulses, bpm, slope) = self.entries[e];
        let into = |p: f64| start + span_frames(bpm, slope, p / 6.0, 1.0);
        let (mut lo, mut hi) = (0.0, pulses as f64);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if into(mid) <= t { lo = mid } else { hi = mid }
        }
        Some((e, lo))
    }

    /// Columns in the whole song.
    pub fn columns(&self) -> usize {
        self.first_col.last().copied().unwrap_or(0)
    }

    /// The column holding `pulse` of entry `e`.
    pub fn column(&self, e: usize, pulse: u64) -> usize {
        let e = e.min(self.len().saturating_sub(1));
        self.first_col.get(e).copied().unwrap_or(0) + (pulse.min(self.pulses(e).saturating_sub(1)) / self.unit) as usize
    }

    /// Where column `c` starts: its entry and pulse.
    pub fn column_start(&self, c: usize) -> Option<(usize, u64)> {
        if c >= self.columns() {
            return None;
        }
        let e = self.first_col.partition_point(|&f| f <= c) - 1;
        Some((e, (c - self.first_col[e]) as u64 * self.unit))
    }

    /// The seconds column `c` spans.
    pub fn column_span(&self, c: usize) -> Option<(f64, f64)> {
        let (e, p) = self.column_start(c)?;
        let end = (p + self.unit).min(self.pulses(e));
        Some((self.seconds(e, p as f64), self.seconds(e, end as f64)))
    }

    /// The column start after `(e, pulse)`, if the song goes on.
    pub fn next(&self, e: usize, pulse: u64) -> Option<(usize, u64)> {
        if e >= self.len() {
            return None;
        }
        let p = (pulse / self.unit + 1) * self.unit;
        if p < self.pulses(e) { Some((e, p)) } else { (e + 1 < self.len()).then_some((e + 1, 0)) }
    }

    /// The column start before `(e, pulse)`, if there is one.
    pub fn prev(&self, e: usize, pulse: u64) -> Option<(usize, u64)> {
        if e >= self.len() {
            return None;
        }
        if pulse > 0 {
            let p = pulse.min(self.pulses(e));
            return Some((e, (p - 1) / self.unit * self.unit));
        }
        let e = e.checked_sub(1)?;
        Some((e, (self.pulses(e) - 1) / self.unit * self.unit))
    }

    /// Seconds a pulse takes past the song's end.
    fn end_pulse_seconds(&self) -> f64 {
        span_frames(self.end_tempo(), 0.0, 1.0 / 6.0, 1.0)
    }

    /// Pulses from the song's start to `t` seconds (not a whole number);
    /// past its end, at the tempo it ends with.
    pub fn pulses_at(&self, t: f64) -> f64 {
        let total = self.prefix.last().copied().unwrap_or(0) as f64;
        match self.position(t) {
            Some((e, p)) => self.prefix[e] as f64 + p,
            None if t <= 0.0 => 0.0,
            None => total + (t - self.end) / self.end_pulse_seconds(),
        }
    }

    /// Pulses from the song's start to pulse `pulse` of entry `e`.
    pub fn song_pulse(&self, e: usize, pulse: f64) -> f64 {
        self.prefix.get(e).map_or(f64::INFINITY, |&p| p as f64 + pulse)
    }

    /// Seconds from the song's start to `g` pulses into it (as
    /// [`Timeline::pulses_at`] counts them).
    fn seconds_at(&self, g: f64) -> f64 {
        let total = self.prefix.last().copied().unwrap_or(0) as f64;
        if g >= total {
            return self.end + (g - total) * self.end_pulse_seconds();
        }
        let g = g.max(0.0);
        let e = self.prefix.partition_point(|&q| q as f64 <= g) - 1;
        self.seconds(e, g - self.prefix[e] as f64)
    }

    /// The seconds a column's pulses take from `t` on (`later`) or up to
    /// it, across entries and their tempos (none before the song's start).
    pub fn unit_seconds(&self, t: f64, later: bool) -> f64 {
        let g = self.pulses_at(t);
        let to = if later { g + self.unit as f64 } else { (g - self.unit as f64).max(0.0) };
        (self.seconds_at(to) - t).abs()
    }
}

/// Where a clip sounds on the song: from `start` to `end` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    /// The clip's index on its track.
    pub index: usize,
    pub start: f64,
    /// Where it ends, or the next clip cuts it off; `start` for a clip
    /// whose file is not loaded, which is shown only where it starts.
    pub end: f64,
}

/// Where each of `clips` sounds, in order: those anchored past their
/// entry's end play nowhere and are left out. `audio` gives a clip's
/// file, if it is loaded.
pub fn spans<'a>(tl: &Timeline, clips: &[ClipData], audio: impl Fn(&str) -> Option<&'a ClipAudio>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for (index, c) in clips.iter().enumerate() {
        let e = usize::from(c.entry);
        if e >= tl.len() || u64::from(c.pulse) >= tl.pulses(e) {
            continue;
        }
        let start = tl.seconds(e, f64::from(c.pulse));
        let end = audio(&c.path).map_or(start, |a| start + played(c, a) as f64 / f64::from(a.sample_rate()));
        if let Some(last) = out.last_mut() {
            last.end = last.end.min(start);
        }
        out.push(Span { index, start, end });
    }
    out
}

/// Which of `spans` column `(t0, t1)` shows: the last to start in it,
/// or else the one sounding where it starts.
pub fn owner(spans: &[Span], t0: f64, t1: f64) -> Option<usize> {
    let starting = spans.iter().rposition(|s| (t0..t1).contains(&s.start));
    starting.or_else(|| spans.iter().position(|s| s.sounds_at(t0)))
}

/// Far less than a frame at any rate: times this close are one time, as
/// two ways of reckoning one place differ by rounding.
pub const EPSILON: f64 = 1e-9;

impl Span {
    /// Whether it sounds at `t` seconds (and on past it).
    pub fn sounds_at(&self, t: f64) -> bool {
        self.start <= t && t + EPSILON < self.end
    }
}

/// The loudest the clip plays from `t0` to `t1` seconds of the song, with
/// its gain and fades, as its file's overview has it; `span` is where it
/// sounds.
pub fn level(c: &ClipData, a: &ClipAudio, span: &Span, t0: f64, t1: f64) -> f32 {
    let (from, to) = (t0.max(span.start), t1.min(span.end));
    if from >= to {
        return 0.0;
    }
    let rate = f64::from(a.sample_rate());
    let x0 = ((from - span.start) * rate).floor().max(0.0) as u64;
    let len = played(c, a);
    let x1 = (((to - span.start) * rate).ceil() as u64).clamp(x0 + 1, len.max(x0 + 1));
    let peak = a.peak((c.start + x0) as usize, (c.start + x1) as usize);
    let fade = |x: u64| {
        let mut g = 1.0;
        if x < c.fade_in {
            g *= x as f64 / c.fade_in as f64;
        }
        let left = len.saturating_sub(x);
        if left < c.fade_out {
            g *= left as f64 / c.fade_out as f64;
        }
        g
    };
    // The fades are straight lines and multiply where they overlap, so the
    // loudest point is at an end, where one starts or ends, or midway
    // through the clip, the top of their product.
    // Over the frames it plays in the column, x0 to the one before x1.
    let last = x1.min(len) - 1;
    let at = [x0, last, c.fade_in, len.saturating_sub(c.fade_out), len / 2];
    let envelope = at.iter().map(|&x| fade(x.clamp(x0, last))).fold(0.0, f64::max);
    peak * crate::engine::fader_gain(crate::engine::VOLUME.clamp(c.gain_db)) * envelope as f32
}

/// The frames of its file clip `c` plays: its length, or less where the
/// file ends sooner (as the engine plays it).
pub fn played(c: &ClipData, a: &ClipAudio) -> u64 {
    c.len.min((a.frames() as u64).saturating_sub(c.start))
}

/// What a clip-view key changes about a clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nudge {
    /// Where it starts on the song, by a column.
    Move,
    /// Where it starts, by a column, with as much of its file trimmed off
    /// or brought back, so what it plays stays in place.
    Start,
    /// Where it ends, by a column's time at its end.
    End,
    FadeIn,
    FadeOut,
    /// Its gain, by a decibel.
    Gain,
}

/// The fade lengths the fade keys step through, in milliseconds.
pub const FADES_MS: [f64; 12] = [0.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0];

/// Clip `c`, which plays `a`, changed as `what` asks (`later`: later,
/// longer or louder), with where the cursor goes after it, if it moves:
/// the column of its new start, or of its new end. An error says why it
/// cannot change so.
pub fn nudge(
    tl: &Timeline,
    c: &ClipData,
    a: &ClipAudio,
    what: Nudge,
    later: bool,
) -> Result<(ClipData, Option<(usize, u64)>), String> {
    let rate = f64::from(a.sample_rate());
    let anchor = (usize::from(c.entry), u64::from(c.pulse));
    let start = tl.seconds(anchor.0, anchor.1 as f64);
    let len = played(c, a);
    let mut n = c.clone();
    let step = || {
        let to = if later { tl.next(anchor.0, anchor.1) } else { tl.prev(anchor.0, anchor.1) };
        to.ok_or_else(|| {
            if later { "The clip starts in the song's last column" } else { "The clip starts the song" }.to_string()
        })
    };
    let cursor = match what {
        Nudge::Move => Some(step()?),
        Nudge::Start => {
            let to = step()?;
            let frames = ((tl.seconds(to.0, to.1 as f64) - start).abs() * rate).round() as u64;
            if later {
                if frames >= len {
                    return Err("The clip is not longer than a column".into());
                }
                (n.start, n.len) = (c.start + frames, len - frames);
            } else {
                if frames > c.start {
                    let why = if c.start == 0 {
                        "The clip already starts at its file's start"
                    } else {
                        "Less than a column of its file comes before the clip"
                    };
                    return Err(why.into());
                }
                (n.start, n.len) = (c.start - frames, len + frames);
            }
            Some(to)
        }
        Nudge::End => {
            let end = start + len as f64 / rate;
            let d = (tl.unit_seconds(end, later) * rate).round().max(1.0) as u64;
            let most = (a.frames() as u64).saturating_sub(c.start);
            n.len = if later {
                if len >= most {
                    return Err("The clip already ends at its file's end".into());
                }
                (len + d).min(most)
            } else {
                if len <= d {
                    return Err("The clip is not longer than a column".into());
                }
                len - d
            };
            let end = start + n.len as f64 / rate;
            tl.position(end - 1e-9).map(|(e, p)| (e, p as u64 / tl.unit() * tl.unit()))
        }
        Nudge::FadeIn | Nudge::FadeOut => {
            let (fade, name) =
                if what == Nudge::FadeIn { (&mut n.fade_in, "fade-in") } else { (&mut n.fade_out, "fade-out") };
            // In the file's frames, so a length that rounds to the one it
            // has is passed over.
            let steps = FADES_MS.map(|ms| ((ms / 1000.0 * rate).round() as u64).min(len));
            let to = if later { steps.iter().find(|&&f| f > *fade) } else { steps.iter().rev().find(|&&f| f < *fade) };
            let Some(&to) = to else {
                return Err(match (later, *fade >= len) {
                    (true, true) => format!("The {name} is as long as the clip"),
                    (true, false) => format!("The {name} is at its longest"),
                    (false, _) => format!("The clip has no {name}"),
                });
            };
            *fade = to;
            None
        }
        Nudge::Gain => {
            let volume = &crate::engine::VOLUME;
            // To the next whole decibel that way.
            let to = volume.clamp(if later { (c.gain_db + 1.0).floor() } else { (c.gain_db - 1.0).ceil() });
            if to == c.gain_db {
                return Err(format!("The clip's gain is at its {}", if later { "highest" } else { "lowest" }));
            }
            n.gain_db = to;
            None
        }
    };
    if let Some((e, p)) = cursor.filter(|_| matches!(what, Nudge::Move | Nudge::Start)) {
        (n.entry, n.pulse) = (e as u16, p as u16);
    }
    n.fade_in = n.fade_in.min(n.len);
    n.fade_out = n.fade_out.min(n.len);
    Ok((n, cursor))
}

/// A clip in a line: its file, how long it plays from where in the file,
/// its gain and fades; `a` is its file's audio, if it is loaded.
pub fn describe(c: &ClipData, a: Option<&ClipAudio>) -> String {
    let name = std::path::Path::new(&c.path).file_name().map_or(c.path.clone(), |n| n.to_string_lossy().into_owned());
    let Some(a) = a else { return format!("{name} (missing)") };
    let rate = f64::from(a.sample_rate());
    let time = |frames: u64| {
        let s = frames as f64 / rate;
        if frames == 0 {
            "none".to_string()
        } else if s < 1.0 {
            format!("{:.0} ms", s * 1000.0)
        } else {
            format!("{s:.2} s")
        }
    };
    let gain =
        if c.gain_db <= crate::engine::VOLUME.min { "silent".to_string() } else { format!("{:+.1} dB", c.gain_db) };
    let name = if a.stream().is_some() { format!("{name} (streamed)") } else { name };
    format!(
        "{name} · {} from {} · {gain} · fades {} / {}",
        time(played(c, a)),
        if c.start == 0 { "its start".to_string() } else { time(c.start) },
        time(c.fade_in),
        time(c.fade_out),
    )
}

/// A block character as tall as `level` on a 48 dB scale; the lowest
/// stands for anything quieter, so a clip shows where it is silent too.
pub fn glyph(level: f32) -> char {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let db = 20.0 * level.max(1e-9).log10();
    let i = ((db + 48.0) / 48.0 * 8.0).ceil().clamp(1.0, 8.0) as usize;
    BLOCKS[i - 1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::transport::Division;

    /// Entries A (16 16ths, 96 pulses) and B (8 16ths, 48 pulses) at 120
    /// BPM: two seconds and one.
    fn song() -> Project {
        let mut p = Project::new();
        p.song = vec![0, 1];
        p.pattern_lens[1] = 8;
        p
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn each_entry_starts_a_column_and_the_cursor_steps_across_them() {
        let mut p = song();
        let tl = Timeline::new(&p, 24);
        assert_eq!((tl.len(), tl.columns(), tl.end()), (2, 6, 3.0));
        assert_eq!((tl.column_start(3), tl.column_start(4), tl.column_start(6)), (Some((0, 72)), Some((1, 0)), None));
        assert_eq!((tl.column(1, 30), tl.column(1, 500), tl.column(9, 0)), (5, 5, 4));
        assert_eq!(tl.column_span(5), Some((2.5, 3.0)));
        assert_eq!((tl.next(0, 72), tl.next(0, 30), tl.next(1, 24)), (Some((1, 0)), Some((0, 48)), None));
        assert_eq!((tl.prev(1, 0), tl.prev(0, 30), tl.prev(0, 0)), (Some((0, 72)), Some((0, 24)), None));
        // Eight triplet 16ths are 32 pulses: a whole column and a third.
        p.divisions[1] = Division::SixteenthTriplet;
        let tl = Timeline::new(&p, 24);
        assert_eq!(tl.columns(), 6);
        let (a, b) = tl.column_span(5).unwrap();
        assert!(close(a, 2.5) && close(b, 2.0 + 32.0 / 48.0), "{a} {b}");
        assert_eq!((tl.next(1, 24), tl.prev(1, 0)), (None, Some((0, 72))));
    }

    #[test]
    fn times_follow_the_tempo_points_and_ramps_and_turn_back_into_places() {
        let mut p = song();
        p.song = vec![0, 0, 1, 0];
        p.tempo_points[1] = Some(90.0);
        p.tempo_points[3] = Some(150.0);
        for ramp in [false, true] {
            p.tempo_ramp = ramp;
            let tl = Timeline::new(&p, 6);
            assert_eq!(tl.seconds(0, 0.0), 0.0);
            for e in 1..4 {
                assert!(close(tl.seconds(e, 0.0), p.entries_frames(0, e - 1, 1.0)), "{e}");
            }
            assert!(close(tl.end(), p.song_seconds()));
            for (e, pulse) in [(0, 10.0), (1, 50.5), (2, 0.0), (3, 95.0)] {
                let (e2, p2) = tl.position(tl.seconds(e, pulse)).unwrap();
                assert!(e2 == e && (p2 - pulse).abs() < 1e-6, "{e} {pulse}: {e2} {p2}");
            }
            assert_eq!((tl.position(tl.end()), tl.position(-0.1)), (None, None));
            // Past the end the song goes on at the tempo it ends with.
            assert!(close(tl.seconds(4, 6.0) - tl.end(), 15.0 / 150.0));
            assert!(close(tl.unit_seconds(tl.end() + 1.0, true), 15.0 / 150.0));
        }
    }

    #[test]
    fn a_clip_sounds_until_it_ends_or_the_next_starts() {
        let tl = Timeline::new(&song(), 24);
        let a = ClipAudio::new(vec![vec![0.5; 48_000]], 48_000).unwrap();
        let clips = [
            ClipData::new("a".into(), 0, 0, 48_000),
            ClipData::new("a".into(), 0, 24, 48_000),
            // Its file is not loaded: shown only where it starts.
            ClipData::new("b".into(), 1, 0, 10),
            // Past its entry's end: it plays nowhere.
            ClipData::new("a".into(), 1, 60, 10),
        ];
        let spans = spans(&tl, &clips, |p| (p == "a").then_some(&a));
        let want = [(0, 0.0, 0.5), (1, 0.5, 1.5), (2, 2.0, 2.0)];
        assert_eq!(spans, want.map(|(index, start, end)| Span { index, start, end }));
        let owners: Vec<_> = (0..6).map(|c| tl.column_span(c).and_then(|(t0, t1)| owner(&spans, t0, t1))).collect();
        assert_eq!(owners, [Some(0), Some(1), Some(1), None, Some(2), None]);
        // Two starting in one column: the later one shows.
        assert_eq!(owner(&spans, 0.0, 2.0), Some(1));
        // A clip plays no further than its file goes.
        let long = [ClipData { start: 47_000, ..ClipData::new("a".into(), 0, 0, 48_000) }];
        assert_eq!(super::spans(&tl, &long, |_| Some(&a))[0].end, 1000.0 / 48_000.0);
    }

    #[test]
    fn a_column_shows_how_loud_the_clip_plays_there() {
        let tl = Timeline::new(&song(), 6);
        let a = ClipAudio::new(vec![vec![0.5; 48_000]], 48_000).unwrap();
        let c = ClipData::new("a".into(), 0, 0, 48_000);
        let span = spans(&tl, std::slice::from_ref(&c), |_| Some(&a))[0];
        assert_eq!(level(&c, &a, &span, 0.0, 0.1), 0.5);
        assert_eq!(level(&c, &a, &span, 1.0, 1.1), 0.0, "after it ends");
        let quieter = ClipData { gain_db: -6.0, ..c.clone() };
        assert!((level(&quieter, &a, &span, 0.0, 0.1) - 0.5 * crate::dsp::db_to_gain(-6.0)).abs() < 1e-6);
        // Over the fades, the loudest point the column reaches.
        let faded = ClipData { fade_in: 48_000, ..c.clone() };
        assert!((level(&faded, &a, &span, 0.0, 0.1) - 0.5 * 4799.0 / 48_000.0).abs() < 1e-6);
        // A frame faded in from silence plays at none: its one frame is the
        // fade's first.
        let one = ClipData { fade_in: 1, ..ClipData::new("a".into(), 0, 0, 1) };
        let span = spans(&tl, std::slice::from_ref(&one), |_| Some(&a))[0];
        assert_eq!(level(&one, &a, &span, 0.0, 0.125), 0.0);
        let span = spans(&tl, std::slice::from_ref(&c), |_| Some(&a))[0];
        let out = ClipData { fade_out: 24_000, ..c.clone() };
        assert!((level(&out, &a, &span, 0.75, 0.875) - 0.5 * 0.5).abs() < 1e-3);
        assert_eq!(level(&out, &a, &span, 0.25, 0.375), 0.5);
        // Fades over the whole of a short clip meet at a quarter, midway.
        let both = ClipData { fade_in: 4800, fade_out: 4800, ..ClipData::new("a".into(), 0, 0, 4800) };
        let span = spans(&tl, std::slice::from_ref(&both), |_| Some(&a))[0];
        assert!((level(&both, &a, &span, 0.0, 0.125) - 0.125).abs() < 1e-6);
        let blocks: String = [1.0, 0.5, 0.06, 0.004, 0.0].map(glyph).iter().collect();
        assert_eq!(blocks, "█▇▄▁▁");
    }

    #[test]
    fn nudges_move_trim_fade_and_turn_up_a_clip() {
        // Columns of a 16th: 0.125 s, 6000 frames of a 48 kHz file of 2 s.
        let tl = Timeline::new(&song(), 6);
        let a = ClipAudio::new(vec![vec![0.5; 96_000]], 48_000).unwrap();
        let c = ClipData { start: 12_000, ..ClipData::new("a".into(), 0, 90, 48_000) };
        let go = |c: &ClipData, what, later| nudge(&tl, c, &a, what, later);
        let (moved, at) = go(&c, Nudge::Move, true).unwrap();
        assert_eq!((moved.at(), moved.start, moved.len, at), ((1, 0), 12_000, 48_000, Some((1, 0))));
        assert_eq!(go(&c, Nudge::Move, false).unwrap().0.at(), (0, 84));
        // The start moves with the file under it, so what plays stays put.
        let (s, at) = go(&c, Nudge::Start, false).unwrap();
        assert_eq!((s.at(), s.start, s.len, at), ((0, 84), 6000, 54_000, Some((0, 84))));
        let (s, _) = go(&c, Nudge::Start, true).unwrap();
        assert_eq!((s.at(), s.start, s.len), ((1, 0), 18_000, 42_000));
        let from_zero = ClipData { start: 0, ..c.clone() };
        assert_eq!(go(&from_zero, Nudge::Start, false).unwrap_err(), "The clip already starts at its file's start");
        let little = ClipData { start: 3000, ..c.clone() };
        assert!(go(&little, Nudge::Start, false).unwrap_err().starts_with("Less than a column"));
        let short = ClipData { len: 6000, ..c.clone() };
        assert_eq!(go(&short, Nudge::Start, true).unwrap_err(), "The clip is not longer than a column");
        // The end moves by a column's time where it is; the cursor goes to
        // the column it now ends in.
        let (e, at) = go(&c, Nudge::End, true).unwrap();
        assert_eq!((e.at(), e.start, e.len, at), ((0, 90), 12_000, 54_000, Some((1, 42))));
        assert_eq!(go(&c, Nudge::End, false).unwrap().0.len, 42_000);
        assert_eq!(go(&ClipData { len: 80_000, ..c.clone() }, Nudge::End, true).unwrap().0.len, 84_000);
        let whole = ClipData { len: 84_000, ..c.clone() };
        assert_eq!(go(&whole, Nudge::End, true).unwrap_err(), "The clip already ends at its file's end");
        assert_eq!(go(&short, Nudge::End, false).unwrap_err(), "The clip is not longer than a column");
        let faded = ClipData { fade_out: 48_000, ..c.clone() };
        assert_eq!(go(&faded, Nudge::End, false).unwrap().0.fade_out, 42_000, "a fade no longer than the clip");
        // Fades step through their lengths, up to the clip's.
        let f = go(&c, Nudge::FadeIn, true).unwrap().0;
        assert_eq!((f.fade_in, go(&f, Nudge::FadeIn, true).unwrap().0.fade_in), (240, 480));
        assert_eq!(go(&ClipData { fade_out: 480, ..c.clone() }, Nudge::FadeOut, false).unwrap().0.fade_out, 240);
        assert_eq!(go(&c, Nudge::FadeIn, false).unwrap_err(), "The clip has no fade-in");
        let tiny = ClipData { len: 300, fade_in: 240, ..c.clone() };
        let f = go(&tiny, Nudge::FadeIn, true).unwrap().0;
        assert_eq!(f.fade_in, 300);
        assert_eq!(go(&f, Nudge::FadeIn, true).unwrap_err(), "The fade-in is as long as the clip");
        assert_eq!(go(&faded, Nudge::FadeOut, true).unwrap_err(), "The fade-out is as long as the clip");
        let slow = ClipAudio::new(vec![vec![0.5; 100_000]], 8000).unwrap();
        let longest = ClipData { fade_out: 80_000, ..ClipData::new("a".into(), 0, 0, 100_000) };
        let err = nudge(&tl, &longest, &slow, Nudge::FadeOut, true).unwrap_err();
        assert_eq!(err, "The fade-out is at its longest");
        // The gain goes by whole decibels, within the fader's range.
        let between = ClipData { gain_db: -3.4, ..c.clone() };
        assert_eq!(go(&between, Nudge::Gain, true).unwrap().0.gain_db, -3.0);
        assert_eq!(go(&between, Nudge::Gain, false).unwrap().0.gain_db, -4.0);
        assert_eq!(go(&ClipData { gain_db: -3.0, ..c.clone() }, Nudge::Gain, true).unwrap().0.gain_db, -2.0);
        let top = ClipData { gain_db: crate::engine::VOLUME.max, ..c.clone() };
        assert_eq!(go(&top, Nudge::Gain, true).unwrap_err(), "The clip's gain is at its highest");
        // At the song's ends a clip goes no further.
        let first = ClipData::new("a".into(), 0, 0, 10);
        assert_eq!(go(&first, Nudge::Move, false).unwrap_err(), "The clip starts the song");
        let last = ClipData::new("a".into(), 1, 42, 10);
        assert_eq!(go(&last, Nudge::Move, true).unwrap_err(), "The clip starts in the song's last column");
    }

    #[test]
    fn a_column_s_time_is_taken_on_the_side_it_moves_to() {
        // A 16th is 0.125 s at 120 BPM and 0.25 s at 60.
        let mut p = song();
        p.song = vec![0, 0];
        p.tempo_points[1] = Some(60.0);
        let tl = Timeline::new(&p, 6);
        assert!(close(tl.unit_seconds(2.0, false), 0.125) && close(tl.unit_seconds(2.0, true), 0.25));
        // A steep ramp is not carried past its entry: the next one's tempo
        // takes over there.
        p.tempo_points[0] = Some(300.0);
        p.tempo_points[1] = Some(20.0);
        p.tempo_ramp = true;
        let tl = Timeline::new(&p, 24);
        let t = tl.seconds(0, 90.0);
        assert!(close(tl.unit_seconds(t, true), tl.seconds(1, 18.0) - t), "{}", tl.unit_seconds(t, true));
        // Past the song's end, at the tempo it ends with, also back into it:
        // at 20 BPM a pulse is 0.125 s.
        assert!(close(tl.unit_seconds(tl.end() + 1.0, true), 3.0));
        assert!(close(tl.unit_seconds(tl.end() + 1.0, false), 3.0));
        // An empty song has no columns to step to.
        let empty = Timeline::new(&Project::new(), 6);
        assert_eq!((empty.prev(0, 1), empty.next(0, 0), empty.columns()), (None, None, 0));
        assert!(close(empty.unit_seconds(0.0, true), 0.125));
    }

    #[test]
    fn fade_steps_go_by_the_file_s_frames() {
        // At 44.1 kHz 5 ms rounds to 221 frames, at 22.05 kHz to 110.
        let tl = Timeline::new(&song(), 6);
        let a = ClipAudio::new(vec![vec![0.5; 44_100]], 44_100).unwrap();
        let c = ClipData { fade_in: 221, ..ClipData::new("a".into(), 0, 0, 44_100) };
        assert_eq!(nudge(&tl, &c, &a, Nudge::FadeIn, false).unwrap().0.fade_in, 0);
        assert_eq!(nudge(&tl, &c, &a, Nudge::FadeIn, true).unwrap().0.fade_in, 441);
        let b = ClipAudio::new(vec![vec![0.5; 22_050]], 22_050).unwrap();
        let c = ClipData { fade_out: 110, ..ClipData::new("a".into(), 0, 0, 22_050) };
        assert_eq!(nudge(&tl, &c, &b, Nudge::FadeOut, true).unwrap().0.fade_out, 221);
        assert_eq!(nudge(&tl, &c, &b, Nudge::FadeOut, false).unwrap().0.fade_out, 0);
    }

    #[test]
    fn a_clip_ending_where_a_column_starts_is_not_in_it() {
        // At 125 BPM a 16th is 0.12 s: a clip from pulse 1 for 0.1 s ends
        // on the second column's start, however the sum rounds.
        let mut p = song();
        p.tempo = 125.0;
        let tl = Timeline::new(&p, 6);
        let a = ClipAudio::new(vec![vec![0.5; 4800]], 48_000).unwrap();
        let spans = spans(&tl, &[ClipData::new("a".into(), 0, 1, 4800)], |_| Some(&a));
        let owner_of = |c| tl.column_span(c).and_then(|(t0, t1)| owner(&spans, t0, t1));
        assert_eq!((owner_of(0), owner_of(1)), (Some(0), None), "{:?}", spans);
    }

    #[test]
    fn a_clip_is_described_in_a_line() {
        let a = ClipAudio::new(vec![vec![0.5; 96_000]], 48_000).unwrap();
        let c = ClipData {
            start: 4800,
            fade_in: 240,
            gain_db: -3.5,
            ..ClipData::new("/x/take 1.wav".into(), 0, 0, 72_000)
        };
        assert_eq!(describe(&c, Some(&a)), "take 1.wav · 1.50 s from 100 ms · -3.5 dB · fades 5 ms / none");
        let whole = ClipData::new("v.wav".into(), 0, 0, 96_000);
        assert_eq!(describe(&whole, Some(&a)), "v.wav · 2.00 s from its start · +0.0 dB · fades none / none");
        assert_eq!(describe(&whole, None), "v.wav (missing)");
    }
}
