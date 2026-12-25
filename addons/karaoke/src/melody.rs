//! The notes to sing, read from the song's own voice: the line of its pitches (`pitch.rs`) is
//! cut into notes of whole semitones (a hidden Markov model whose states are the semitones),
//! with a new note where the same height is sung again.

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

/// `flux`: how much of the voice's spectrum is new, for each frame of the line.
pub fn read(line: &Line, flux: &[f32], rate: u32, allowed: impl Fn(f64) -> bool) -> Melody {
    let n = line.pitch.len();
    let step = seconds(1, rate);
    let tuning = tuning(line);
    let states = (HIGH - LOW + 1) as usize;
    // silent (0), then a state for each semitone
    let mut cost = vec![0.0f32; states + 1];
    let mut from: Vec<Vec<u8>> = Vec::with_capacity(n);
    const CHANGE: f32 = 5.5;
    for p in &line.pitch {
        let least = cost.iter().copied().fold(f32::MAX, f32::min);
        let way = cost.iter().position(|c| *c == least).unwrap_or(0) as u8;
        let mut back = vec![0u8; states + 1];
        let mut now = vec![0.0f32; states + 1];
        for s in 0..=states {
            // a change costs as much from everywhere (0 here is the cheapest)
            let (stay, go) = (cost[s] - least, CHANGE * if s == 0 { 0.35 } else { 1.0 });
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
    // the beginnings of sounds: the spectrum's news against what is usual around it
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
    let mut notes: Vec<Note> = vec![];
    let mut f = 0;
    while f < n {
        let s = path[f];
        let start = f;
        f += 1;
        // the same height sung again: a clear beginning in the middle of the note
        while f < n && path[f] == s && !(s > 0 && (f - start) as f64 * step > 0.16 && (onset[f] > 0.75 && stops(line, f) || returns(line, f))) {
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
        let note = Note { start: a as f64 * step, end: b as f64 * step, semitone, sure: 1.0 };
        match notes.last_mut() {
            // a scrap between two notes belongs to its neighbour
            Some(l) if note.length() < SHORT && note.start - l.end < 0.03 && (l.semitone - semitone).abs() <= 2 => l.end = note.end,
            _ if note.length() < SHORT => {}
            _ => notes.push(note),
        }
    }
    plain(&mut notes, &onset, step);
    fold(&mut notes);
    let active = path.iter().zip(&line.pitch).map(|(s, p)| *s > 0 || p.is_some()).collect();
    for note in &mut notes {
        let f = (note.start / step).round() as usize;
        if !line.sure.is_empty() {
            let mine = f.min(n)..((note.end / step).round() as usize).min(n);
            // (what is heard at another height says nothing for this one)
            let here = |f: usize| line.pitch[f].is_some_and(|p| off(p, note.semitone as f32 + tuning).abs() < 1.0);
            note.sure = mine.clone().filter(|f| here(*f)).map(|f| line.sure[f]).sum::<f32>() / mine.len().max(1) as f32;
        }
        if let Some(o) = onset.get_mut(f.min(n.saturating_sub(1))) {
            *o = o.max(0.6);
        }
    }
    Melody { notes, tuning, onset, active, level: line.level.clone(), step }
}

/// Leaves the melody as it would be written: a slide into a note, a turn inside one and the
/// fall at its end are how this singer sings it, and belong to the note next to them.
fn plain(notes: &mut Vec<Note>, onset: &[f32], step: f64) {
    // whether note `b` goes on from `a` without a rest or a new sound
    let joined = |a: &Note, b: &Note| {
        let f = (b.start / step).round() as usize;
        let new = onset[f.saturating_sub(4).min(onset.len())..(f + 5).min(onset.len())].iter().copied().fold(0.0, f32::max);
        b.start - a.end < 0.03 && (a.semitone - b.semitone).abs() <= 2 && new < 0.75
    };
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

/// Whether the voice grows quiet or loses its pitch for a moment before frame `f`, as before a
/// new syllable.  (A trembling voice sounds new with every wave, but does not stop.)
fn stops(line: &Line, f: usize) -> bool {
    let level = &line.level;
    let before = level[f.saturating_sub(16)..f.saturating_sub(5)].iter().copied().fold(f32::MIN, f32::max);
    let now = level[f.saturating_sub(6)..(f + 1).min(level.len())].iter().copied().fold(f32::MAX, f32::min);
    now < before - 5.0 || line.pitch[f.saturating_sub(6)..f].iter().any(Option::is_none)
}

/// Whether the voice comes back at frame `f` after a silence, as after a "t" or an "s".
fn returns(line: &Line, f: usize) -> bool {
    let quiet = line.pitch[..f].iter().rev().take_while(|p| p.is_none()).count();
    line.pitch[f].is_some() && quiet >= 2 && line.level[f - quiet..f].iter().any(|l| *l < line.level[(f + 3).min(line.level.len() - 1)] - 12.0)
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
            plain(&mut n, onset, step);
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
        let m = read(&track(&x, 22_050), &flux(&x), 22_050, |_| true);
        let got: Vec<i32> = m.notes.iter().map(|n| n.semitone).collect();
        assert_eq!(got, [60, 64, 62, 67, 67], "{:?}", m.notes);
        assert!((m.tuning - 0.3).abs() < 0.06, "{}", m.tuning);
        for (n, (a, b)) in m.notes.iter().zip([(0.3, 0.8), (0.8, 1.8), (1.8, 2.2), (2.6, 3.0), (3.06, 3.5)]) {
            assert!((n.start - a).abs() < 0.08 && (n.end - b).abs() < 0.08, "{n:?}");
        }
    }
}
