//! The notes to sing, read from the song's own voice: the line of its pitches (`pitch.rs`) is
//! cut into notes of whole semitones (a hidden Markov model whose states are the semitones),
//! with a new note where the same height is sung again.  Where the lyrics' syllables are known to
//! begin, they say where a new note is to be expected.

use crate::pitch::{seconds, Line};
use crate::score::off;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub start: f64,
    pub end: f64,
    /// 69 = 440 Hz (with the song's own tuning, `Melody::tuning`)
    pub semitone: i32,
    /// how sure it is that this is what the singer sings (0 to 1)
    pub sure: f32,
}

impl Note {
    pub fn length(&self) -> f64 {
        self.end - self.start
    }

    /// How sure the network is of its height, over its whole length (1 where that is not known).
    pub fn heard(&self, line: &Line, tuning: f32, step: f64) -> f32 {
        if line.sure.is_empty() {
            return 1.0;
        }
        let frame = |t: f64| ((t / step).round() as usize).min(line.pitch.len());
        let mine = frame(self.start)..frame(self.end);
        // (what is heard at another height says nothing for this one)
        let here = |f: usize| line.pitch[f].is_some_and(|p| off(p, self.semitone as f32 + tuning).abs() < 1.0);
        mine.clone().filter(|f| here(*f)).map(|f| line.sure[f]).sum::<f32>() / mine.len().max(1) as f32
    }
}

#[derive(Clone, Debug, Default)]
pub struct Melody {
    pub notes: Vec<Note>,
    /// how far the song's semitones are from the usual ones (−0.5 to 0.5)
    pub tuning: f32,
    /// where a new sound begins, for each frame of the line (0 to 1): the words' beginnings
    pub onset: Vec<f32>,
    /// whether the voice is heard, for each frame
    pub active: Vec<bool>,
    pub level: Vec<f32>,
    /// seconds between two frames
    pub step: f64,
}

impl Melody {
    /// How many seconds between two moments have a note.
    pub fn sung(&self, from: f64, to: f64) -> f64 {
        let first = self.notes.partition_point(|n| n.end <= from);
        self.notes[first..].iter().take_while(|n| n.start < to).map(|n| n.end.min(to) - n.start.max(from)).sum()
    }

    /// How high the song's singer is at a moment, in Hz (None: between the notes).
    pub fn height(&self, at: f64) -> Option<f32> {
        let n = &self.notes[self.notes.partition_point(|n| n.end <= at)..];
        n.first().filter(|n| n.start <= at).map(|n| 440.0 * 2f32.powf((n.semitone as f32 + self.tuning - 69.0) / 12.0))
    }
}

const LOW: i32 = 36;
const HIGH: i32 = 90;
/// The shortest note (seconds).
const SHORT: f64 = 0.09;
/// A shorter one may only be the way to the note next to it (seconds).
const SLIDE: f64 = 0.16;
/// What a new note costs (on the scale of what a frame costs at another height): at the
/// beginning of a syllable, elsewhere, and elsewhere after a silence.
const CHANGE: f32 = 5.5;
const WITHIN: f32 = 9.0;
const AFTER_SILENCE: f32 = 7.0;
/// A syllable may be heard so many seconds before it is said to begin, and after.
const BEFORE: f64 = 0.07;
const AFTER: f64 = 0.15;

/// The song's tuning: the offset from whole semitones that most of the line agrees on.  Nearly
/// all songs are close to 0, so a line that does not agree with itself does not move it far.
fn tuning(line: &Line) -> f32 {
    // a seventh of a second within 0.7 semitones: where the voice rests on a height
    const REST: usize = 13;
    let (mut x, mut y, mut count) = (0.0f32, 0.0f32, 0.0f32);
    let mut heights = Vec::with_capacity(REST);
    for w in line.pitch.windows(REST) {
        heights.clear();
        heights.extend(w.iter().flatten());
        heights.sort_unstable_by(f32::total_cmp);
        if heights.len() == REST && heights[REST - 1] - heights[0] < 0.7 {
            let r = heights[REST / 2] * std::f32::consts::TAU;
            (x, y, count) = (x + r.cos(), y + r.sin(), count + 1.0);
        }
    }
    let doubt = 1.0 - x.hypot(y) / f32::max(count, 1.0);
    y.atan2(x + 0.4 * count * doubt * doubt) / std::f32::consts::TAU
}

/// `flux`: how much of the voice's spectrum is new, for each frame of the line; `syllables`: when
/// those of the lyrics begin, in their order (none: not known).
pub fn read(line: &Line, flux: &[f32], rate: u32, allowed: impl Fn(f64) -> bool, syllables: &[f64]) -> Melody {
    let n = line.pitch.len();
    let step = seconds(1, rate);
    let tuning = tuning(line);
    let states = (HIGH - LOW + 1) as usize;
    // silent (0), then a state for each semitone
    let mut cost = vec![0.0f32; states + 1];
    let mut from: Vec<Vec<u8>> = Vec::with_capacity(n);
    let mut onset = beginnings(flux, n, step);
    // the frames near a syllable's beginning, and of these the one where it is heard best
    let known = !syllables.is_empty();
    let frame = |t: f64| ((t / step).round().max(0.0) as usize).min(n);
    let (mut near, mut cut) = (vec![!known; n], vec![false; n]);
    for s in syllables {
        let around = frame(s - BEFORE)..frame(s + AFTER);
        near[around.clone()].fill(true);
        let clear = |f: usize| onset[f] - 4.0 * (f as f64 * step - s).abs() as f32;
        if let Some(f) = around.max_by(|a, b| clear(*a).total_cmp(&clear(*b))) {
            cut[f] = true;
        }
    }
    for (p, near) in line.pitch.iter().zip(near) {
        let least = cost.iter().copied().fold(f32::MAX, f32::min);
        let way = cost.iter().position(|c| *c == least).unwrap_or(0) as u8;
        // what a new note costs (0 here is the cheapest state; as much from each height), and
        // where it comes from
        let silent = cost[0] - least + AFTER_SILENCE;
        let new = match near {
            true => (CHANGE, way),
            false if silent < WITHIN => (silent, 0),
            false => (WITHIN, way),
        };
        let mut back = vec![0u8; states + 1];
        let mut now = vec![0.0f32; states + 1];
        for s in 0..=states {
            let (stay, (go, way)) = (cost[s] - least, if s == 0 { (0.35 * CHANGE, way) } else { new });
            let (c, b) = if stay <= go { (stay, s as u8) } else { (go, way) };
            let own = match (p, s) {
                (None, 0) => 0.0,
                (None, _) => 0.7,
                (Some(_), 0) => 1.6,
                (Some(p), s) => {
                    let off = (p - tuning - (LOW + s as i32 - 1) as f32).abs();
                    (off * off / 0.72).min(6.0)
                }
            };
            now[s] = c + own;
            back[s] = b;
        }
        cost = now;
        from.push(back);
    }
    let mut state = cost.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map(|a| a.0).unwrap_or(0);
    let mut path = vec![0usize; n];
    for f in (0..n).rev() {
        path[f] = state;
        state = from[f][state] as usize;
    }
    let mut notes: Vec<Note> = vec![];
    let mut f = 0;
    while f < n {
        let s = path[f];
        let start = f;
        f += 1;
        // the same height sung again: a clear beginning in the middle of the note, or the
        // voice comes back
        let again = |f: usize| {
            if known {
                // (with what is left of a note, no new one begins)
                (cut[f] || returns(line, f, 5)) && path[f..].iter().take((0.15 / step) as usize).all(|p| *p > 0)
            } else {
                onset[f] > 0.75 && stops(line, f) || returns(line, f, 2)
            }
        };
        let least = if known { SHORT } else { SLIDE };
        while f < n && path[f] == s && !(s > 0 && (f - start) as f64 * step > least && again(f)) {
            f += 1;
        }
        if s == 0 || !allowed(start as f64 * step) {
            continue;
        }
        let semitone = LOW + s as i32 - 1;
        // without the silent frames at the edges
        let (mut a, mut b) = (start, f);
        while a < b && line.pitch[a].is_none() {
            a += 1;
        }
        while b > a && line.pitch[b - 1].is_none() {
            b -= 1;
        }
        b = dies(&line.level[a..b], step).map_or(b, |n| a + n);
        let note = Note { start: a as f64 * step, end: b as f64 * step, semitone, sure: 1.0 };
        match notes.last_mut() {
            // a scrap between two notes belongs to its neighbour
            Some(l) if note.length() < SHORT && note.start - l.end < 0.03 && (l.semitone - semitone).abs() <= 2 => l.end = note.end,
            _ if note.length() < SHORT => {}
            _ => notes.push(note),
        }
    }
    plain(&mut notes, &onset, &cut, &line.pitch, step);
    fold(&mut notes);
    let active = path.iter().zip(&line.pitch).map(|(s, p)| *s > 0 || p.is_some()).collect();
    for note in &mut notes {
        let f = (note.start / step).round() as usize;
        note.sure = note.heard(line, tuning, step);
        if let Some(o) = onset.get_mut(f.min(n.saturating_sub(1))) {
            *o = o.max(0.6);
        }
    }
    Melody { notes, tuning, onset, active, level: line.level.clone(), step }
}

/// The beginnings of sounds (0 to 1, for `n` frames): the spectrum's news against what is usual
/// around it.
fn beginnings(flux: &[f32], n: usize, step: f64) -> Vec<f32> {
    let mut onset = vec![0.0f32; n];
    let around = (0.4 / step) as usize;
    let mut sorted: Vec<f32> = flux.iter().copied().filter(|f| *f > 0.0).collect();
    sorted.sort_by(f32::total_cmp);
    let high = sorted.get(sorted.len() * 95 / 100).copied().unwrap_or(1.0).max(1e-6);
    for f in 0..n.min(flux.len()) {
        let near = &flux[f.saturating_sub(around)..(f + around).min(flux.len())];
        let mean = near.iter().sum::<f32>() / near.len() as f32;
        let peak = flux[f.saturating_sub(3)..(f + 4).min(flux.len())].iter().all(|v| *v <= flux[f]);
        if peak {
            onset[f] = ((flux[f] - mean) / (high - mean).max(high * 0.3)).clamp(0.0, 1.0);
        }
    }
    onset
}

/// Leaves the melody as it would be written: a slide into a note, a turn inside one and the
/// fall at its end are how this singer sings it, and belong to the note next to them.
/// (`cut`: where the lyrics' syllables begin, if that is known.)
fn plain(notes: &mut Vec<Note>, onset: &[f32], cut: &[bool], pitch: &[Option<f32>], step: f64) {
    /// a height that leaves its note for no longer than this comes back to it (seconds)
    const TURN: f64 = 0.12;
    let known = cut.contains(&true);
    // whether a new sound begins with a note
    let new = |n: &Note| {
        let f = (n.start / step).round() as usize;
        let near = |around: usize, n: usize| f.saturating_sub(around).min(n)..(f + around + 1).min(n);
        if known { cut[near(8, cut.len())].contains(&true) } else { onset[near(4, onset.len())].iter().any(|o| *o >= 0.75) }
    };
    // a held note is one
    notes.dedup_by(|b, a| {
        let frame = |t: f64| ((t / step).round() as usize).min(pitch.len());
        let same = a.semitone == b.semitone && b.start - a.end < TURN && !new(b) && pitch[frame(a.end)..frame(b.start)].iter().all(Option::is_some);
        if same {
            a.end = b.end;
        }
        same
    });
    // whether note `b` goes on from `a` without a rest or a new sound
    let joined = |a: &Note, b: &Note| b.start - a.end < 0.03 && (a.semitone - b.semitone).abs() <= 2 && !new(b);
    // the shortest first, each to the longer of its neighbours
    loop {
        let next = (0..notes.len())
            .filter(|i| notes[*i].length() < SLIDE)
            .filter_map(|i| {
                let before = (i > 0 && joined(&notes[i - 1], &notes[i])).then(|| i - 1);
                let after = (i + 1 < notes.len() && joined(&notes[i], &notes[i + 1])).then_some(i + 1);
                let to = [before, after].into_iter().flatten().filter(|k| notes[*k].length() >= notes[i].length()).max_by(|a, b| notes[*a].length().total_cmp(&notes[*b].length()))?;
                Some((i, to))
            })
            .min_by(|a, b| notes[a.0].length().total_cmp(&notes[b.0].length()));
        let Some((i, to)) = next else { break };
        (notes[to].start, notes[to].end) = (notes[to].start.min(notes[i].start), notes[to].end.max(notes[i].end));
        notes.remove(i);
        // (what was on both sides of a turn is one note)
        let k = to.min(i);
        for k in [k + 1, k] {
            if k > 0 && k < notes.len() && notes[k - 1].semitone == notes[k].semitone && joined(&notes[k - 1], &notes[k]) {
                notes[k - 1].end = notes[k].end;
                notes.remove(k);
            }
        }
    }
}

/// After how many of its frames a note has died away, when it is heard for a while after that: the
/// echo of a held sound.
fn dies(level: &[f32], step: f64) -> Option<usize> {
    /// how much quieter an echo is (dB), and for how long it is heard at least
    const ECHO: f32 = 10.0;
    const LONG: f64 = 0.15;
    if level.is_empty() {
        return None;
    }
    let mean = |f: usize| {
        let r = &level[f.saturating_sub(2)..(f + 3).min(level.len())];
        r.iter().sum::<f32>() / r.len() as f32
    };
    let smooth: Vec<f32> = (0..level.len()).map(mean).collect();
    let mut sorted = smooth.clone();
    let place = sorted.len() * 3 / 4;
    let usual = *sorted.select_nth_unstable_by(place, f32::total_cmp).1;
    let end = smooth.iter().rposition(|l| *l >= usual - ECHO)? + 1;
    ((level.len() - end) as f64 * step >= LONG).then_some(end)
}

/// Whether the voice grows quiet or loses its pitch for a moment before frame `f`, as before a
/// new syllable.  (A trembling voice sounds new with every wave, but does not stop.)
fn stops(line: &Line, f: usize) -> bool {
    let level = &line.level;
    let before = level[f.saturating_sub(16)..f.saturating_sub(5)].iter().copied().fold(f32::MIN, f32::max);
    let now = level[f.saturating_sub(6)..(f + 1).min(level.len())].iter().copied().fold(f32::MAX, f32::min);
    now < before - 5.0 || line.pitch[f.saturating_sub(6)..f].iter().any(Option::is_none)
}

/// Whether the voice comes back at frame `f` after a silence, as after a "t" or an "s".
fn returns(line: &Line, f: usize, least: usize) -> bool {
    let quiet = line.pitch[..f].iter().rev().take_while(|p| p.is_none()).count();
    line.pitch[f].is_some() && quiet >= least && line.level[f - quiet..f].iter().any(|l| *l < line.level[(f + 3).min(line.level.len() - 1)] - 12.0)
}

/// A note far from the notes around it is one whose octave was misread: it is brought to them.
/// (A leap of an octave that is held, or one of several, stays: that is how some songs go.)
fn fold(notes: &mut [Note]) {
    const NEAR: usize = 4;
    const APART: f64 = 8.0;
    for i in 0..notes.len() {
        let n = notes[i];
        let mut around: Vec<i32> = (i.saturating_sub(NEAR)..(i + NEAR + 1).min(notes.len()))
            .filter(|k| *k != i && notes[*k].start - n.end < APART && n.start - notes[*k].end < APART)
            .map(|k| notes[k].semitone)
            .collect();
        if around.len() < 3 {
            continue;
        }
        around.sort_unstable();
        let middle = around[around.len() / 2];
        let far = (n.semitone - middle).abs();
        if far > 14 || far > 9 && n.length() < 0.35 {
            let near = [-24, -12, 12, 24].map(|o| n.semitone + o).into_iter().min_by_key(|s| (s - middle).abs());
            notes[i].semitone = near.filter(|s| (s - middle).abs() <= 7).unwrap_or(n.semitone);
        }
    }
}

/// What the voice itself says about where its words begin, for each frame of its line.
pub struct Sounds {
    /// how much speaks for a new sound beginning here (the logarithm of its odds)
    pub begin: Vec<f32>,
    /// how quiet it is (0 to 1)
    pub quiet: Vec<f32>,
    pub step: f64,
}

/// `voice` at `rate`, its line and its `flux()`.
pub fn sounds(voice: &[f32], line: &Line, flux: &[f32], rate: u32) -> Sounds {
    let n = line.pitch.len();
    let step = seconds(1, rate);
    let mut sum = vec![0.0f64; voice.len() + 1];
    for (i, v) in voice.iter().enumerate() {
        sum[i + 1] = sum[i] + (*v as f64) * (*v as f64);
    }
    // the loudness (dB) of the voice between two moments around a frame
    let loud = |f: usize, a: f64, b: f64| {
        let place = |t: f64| ((f * crate::pitch::STEP) as f64 + t * rate as f64).clamp(0.0, voice.len() as f64) as usize;
        (10.0 * ((sum[place(b)] - sum[place(a)]) / ((b - a) * rate as f64) + 1e-7).log10()) as f32
    };
    let mut all: Vec<f32> = (0..n).map(|f| loud(f, 0.0, 0.05)).collect();
    let place = all.len() * 95 / 100;
    let top = if all.is_empty() { 0.0 } else { *all.select_nth_unstable_by(place.min(n - 1), f32::total_cmp).1 };
    let new = beginnings(flux, n, step);
    let middle = |r: std::ops::Range<usize>| -> Option<f32> {
        let mut x: Vec<f32> = line.pitch[r.start.min(n)..r.end.min(n)].iter().flatten().copied().collect();
        x.sort_by(f32::total_cmp);
        (!x.is_empty()).then(|| x[x.len() / 2])
    };
    let begin = (0..n)
        .map(|f| {
            let peak = new[f.saturating_sub(2)..(f + 3).min(n)].iter().copied().fold(0.0, f32::max);
            let now = loud(f, 0.0, 0.06);
            let rise = (now - loud(f, -0.07, -0.01)).clamp(-20.0, 30.0);
            let level = (now - top).clamp(-40.0, 5.0);
            let jump = match (middle(f.saturating_sub(8)..f.saturating_sub(1)), middle(f + 1..f + 8)) {
                (Some(a), Some(b)) => (a - b).abs().min(6.0),
                _ => 0.0,
            };
            let (a, b) = (f.saturating_sub(6), (f + 7).min(n));
            let without = line.pitch[a..b].iter().filter(|p| p.is_none()).count() as f32 / (b - a) as f32;
            1.9 * peak + 0.05 * rise + 0.045 * level + 0.1 * jump + 0.75 * without - 2.95
        })
        .collect();
    let quiet = (0..n).map(|f| ((top - 25.0 - loud(f, -0.03, 0.03)) / 10.0).clamp(0.0, 1.0)).collect();
    Sounds { begin, quiet, step }
}

/// How much of the spectrum of `x` is new in each frame of `pitch::STEP` samples.
pub fn flux(x: &[f32]) -> Vec<f32> {
    use crate::wave::{hann, Fft, C32};
    const N: usize = 1024;
    let mut fft = Fft::new(N);
    let window = hann(N);
    let (mut frame, mut bins) = (vec![0.0f32; N], vec![C32::default(); N / 2 + 1]);
    let mut last = vec![0.0f32; 40];
    (0..x.len() / crate::pitch::STEP)
        .map(|f| {
            let start = (f * crate::pitch::STEP) as isize - (N / 2) as isize;
            for (i, v) in frame.iter_mut().enumerate() {
                let at = start + i as isize;
                *v = if at >= 0 { x.get(at as usize).copied().unwrap_or(0.0) * window[i] } else { 0.0 };
            }
            fft.forward(&mut frame, &mut bins);
            // 40 bands, narrow below and wide above (100 Hz to 9 kHz)
            let mut new = 0.0;
            for (b, l) in last.iter_mut().enumerate() {
                let edge = |b: f32| (4.7 * 90f32.powf(b / 40.0)) as usize;
                let (a, z) = (edge(b as f32), edge(b as f32 + 1.0).max(edge(b as f32) + 1).min(N / 2));
                let e: f32 = bins[a..z].iter().map(|c| c.norm()).sum::<f32>() / (z - a) as f32;
                let v = (1.0 + e * 60.0).ln();
                new += (v - *l).max(0.0);
                // (against the loudest of the last frames, so a trembling voice is not new)
                *l = v.max(*l * 0.86);
            }
            new
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::{tests::sing, track};

    #[test]
    fn a_note_read_in_the_wrong_octave_comes_to_the_others() {
        let line = |s: &[(i32, f64)]| {
            let mut at = 0.0;
            let mut notes = vec![];
            for (semitone, long) in s {
                notes.push(Note { start: at, end: at + long, semitone: *semitone, sure: 1.0 });
                at += long + 0.1;
            }
            fold(&mut notes);
            notes.iter().map(|n| n.semitone).collect::<Vec<_>>()
        };
        assert_eq!(line(&[(60, 0.4), (62, 0.4), (38, 0.5), (64, 0.4), (62, 0.4)]), [60, 62, 62, 64, 62]);
        assert_eq!(line(&[(60, 0.4), (62, 0.4), (74, 0.2), (64, 0.4), (62, 0.4)]), [60, 62, 62, 64, 62]);
        // an octave that is held, and one that is a fifth away from the others, stay
        assert_eq!(line(&[(60, 0.4), (62, 0.4), (74, 0.9), (64, 0.4), (67, 0.2)]), [60, 62, 74, 64, 67]);
    }

    #[test]
    fn a_slide_into_a_note_is_no_note_of_its_own() {
        let step = 0.01;
        let line = |onset: &[f32], notes: &[(f64, f64, i32)]| {
            let mut n: Vec<Note> = notes.iter().map(|n| Note { start: n.0, end: n.1, semitone: n.2, sure: 1.0 }).collect();
            plain(&mut n, onset, &[], &[], step);
            n.iter().map(|n| ((n.start * 100.0).round() as i32, (n.end * 100.0).round() as i32, n.semitone)).collect::<Vec<_>>()
        };
        let calm = vec![0.0; 400];
        // up to a note in small steps, and a turn in the middle of one
        assert_eq!(line(&calm, &[(1.0, 1.1, 66), (1.1, 1.3, 67), (1.3, 1.4, 68), (1.4, 2.4, 69)]), [(100, 130, 67), (130, 240, 69)]);
        assert_eq!(line(&calm, &[(1.0, 1.5, 65), (1.5, 1.6, 66), (1.6, 2.0, 65)]), [(100, 200, 65)]);
        // a short note of the melody stays: after a rest, with a sound of its own, or far away
        assert_eq!(line(&calm, &[(1.0, 1.5, 65), (1.6, 1.7, 66)]).len(), 2);
        assert_eq!(line(&calm, &[(1.0, 1.5, 65), (1.5, 1.6, 69)]).len(), 2);
        let mut sound = calm.clone();
        sound[150] = 1.0;
        assert_eq!(line(&sound, &[(1.0, 1.5, 65), (1.5, 1.6, 66)]).len(), 2);
    }

    #[test]
    fn a_held_note_is_one_unless_a_syllable_begins_in_it() {
        let (step, held) = (0.01, vec![Some(65.0); 400]);
        let line = |cut: &[bool], pitch: &[Option<f32>]| {
            let mut n = [(1.0, 1.5), (1.58, 2.0)].map(|n| Note { start: n.0, end: n.1, semitone: 65, sure: 1.0 }).to_vec();
            plain(&mut n, &[1.0; 400], cut, pitch, step);
            n.len()
        };
        let at = |second: f64| (0..400).map(|f| f == (second * 100.0) as usize).collect::<Vec<bool>>();
        assert_eq!((line(&at(0.5), &held), line(&at(1.55), &held)), (1, 2));
        // nor where it is silent in between
        let mut rest = held.clone();
        rest[153] = None;
        assert_eq!(line(&at(0.5), &rest), 2);
    }

    #[test]
    fn an_echo_is_no_part_of_a_note() {
        let level = |parts: &[(usize, f32)]| parts.iter().flat_map(|(n, db)| vec![*db; *n]).collect::<Vec<f32>>();
        assert!(dies(&level(&[(50, -20.0), (30, -36.0)]), 0.01).is_some_and(|n| (48..=52).contains(&n)));
        // a consonant, a quiet moment inside, and a note that only grows quieter
        assert_eq!(dies(&level(&[(50, -20.0), (10, -36.0)]), 0.01), None);
        assert_eq!(dies(&level(&[(30, -20.0), (20, -40.0), (30, -22.0)]), 0.01), None);
        assert_eq!(dies(&(0..80).map(|f| -20.0 - f as f32 / 10.0).collect::<Vec<f32>>(), 0.01), None);
        assert_eq!(dies(&[], 0.01), None);
    }

    #[test]
    fn notes_begin_with_the_syllables() {
        let step = seconds(1, 22_050);
        // held from 0.5 to 3.0, with a short turn at 1.4 and a new sound every tenth of a second
        let height = |t: f64| (0.5..3.0).contains(&t).then_some(if (1.4..1.52).contains(&t) { 62.4 } else { 60.0 });
        let n = (4.0 / step) as usize;
        let line = |height: &dyn Fn(f64) -> Option<f32>| Line { pitch: (0..n).map(|f| height(f as f64 * step)).collect(), level: vec![-20.0; n], ..Default::default() };
        let flux: Vec<f32> = (0..n).map(|f| if f % 9 == 0 { 1.0 } else { 0.0 }).collect();
        let of = |height: &dyn Fn(f64) -> Option<f32>, syllables: &[f64]| {
            let m = read(&line(height), &flux, 22_050, |_| true, syllables);
            m.notes.iter().map(|n| ((n.start * 10.0).round() / 10.0, (n.end * 10.0).round() / 10.0, n.semitone)).collect::<Vec<_>>()
        };
        assert_eq!(of(&height, &[0.5]), [(0.5, 3.0, 60)]);
        assert_eq!(of(&height, &[0.5, 2.2]), [(0.5, 2.2, 60), (2.2, 3.0, 60)]);
        // a syllable that is said to begin where the voice ends is no note
        assert_eq!(of(&height, &[0.5, 2.95]), [(0.5, 3.0, 60)]);
        // a small step up is a note with a syllable of its own, and a way of singing without
        let step_up = |t: f64| (0.5..3.0).contains(&t).then_some(if (2.0..2.25).contains(&t) { 60.7 } else { 60.0 });
        assert_eq!(of(&step_up, &[0.5]), [(0.5, 3.0, 60)]);
        assert_eq!(of(&step_up, &[0.5, 2.0, 2.25]).iter().map(|n| n.2).collect::<Vec<_>>(), [60, 61, 60]);
    }

    #[test]
    fn a_line_that_does_not_agree_on_a_tuning_stays_near_the_usual_one() {
        let of = |off: &dyn Fn(usize) -> f32| tuning(&Line { pitch: (0..4000).map(|f| Some(60.0 + (f / 40 % 7) as f32 + off(f / 40))).collect(), ..Default::default() });
        assert!((of(&|_| 0.45) - 0.45).abs() < 0.02);
        // (each note somewhere else, a little more of them high)
        let any = |n: usize| (n * 7 % 20) as f32 / 20.0;
        assert!(of(&any).abs() < 0.05);
        assert!(of(&|n| if n % 6 == 0 { 0.45 } else { any(n) }).abs() < 0.2);
    }

    #[test]
    fn notes_are_read_from_a_voice() {
        // three notes with a trembling second one, a rest, and one sung twice; all 30 cents high
        let tune = |t: f64| {
            let s = match t {
                t if t < 0.3 => return None,
                t if t < 0.8 => 60.0,
                t if t < 1.8 => 64.0 + 0.5 * (t * 5.5 * std::f64::consts::TAU).sin() as f32,
                t if t < 2.2 => 62.0,
                t if t < 2.6 => return None,
                t if t < 3.0 => 67.0,
                t if t < 3.06 => return None,
                t if t < 3.5 => 67.0,
                _ => return None,
            };
            Some(s + 0.3)
        };
        let x = sing(22_050, 4.0, tune);
        let m = read(&track(&x, 22_050), &flux(&x), 22_050, |_| true, &[]);
        let got: Vec<i32> = m.notes.iter().map(|n| n.semitone).collect();
        assert_eq!(got, [60, 64, 62, 67, 67], "{:?}", m.notes);
        assert!((m.tuning - 0.3).abs() < 0.06, "{}", m.tuning);
        for (n, (a, b)) in m.notes.iter().zip([(0.3, 0.8), (0.8, 1.8), (1.8, 2.2), (2.6, 3.0), (3.06, 3.5)]) {
            assert!((n.start - a).abs() < 0.08 && (n.end - b).abs() < 0.08, "{n:?}");
        }
    }
}
