//! The score: how well the microphone's line follows the song's own notes, how well it is in
//! time, how steady long notes are, how the loudness follows the original singer, and the
//! techniques a karaoke machine counts: しゃくり (rising into a note), こぶし (a quick turn inside
//! one), フォール (falling off at the end) and ビブラート (trembling).  Everything is worked out
//! anew from the whole line each time (`judge()`), so what is shown while singing and the
//! result at the end are the same.

use crate::melody::{Melody, Note};

/// The microphone at a moment of the song (its key change already taken off).
#[derive(Clone, Copy, Debug)]
pub struct Sung {
    pub at: f64,
    pub pitch: Option<f32>,
    /// that of a second voice, where two sing into one microphone
    pub other: Option<f32>,
    pub level: f32,
}

impl Sung {
    /// The voice that sings this note: the second one only where it is on it and the first is not.
    pub fn voice(&self, target: f32) -> Option<f32> {
        let on = |p: &f32| off(*p, target).abs() as f64 <= ON_BAR;
        self.pitch.filter(on).or(self.other.filter(on)).or(self.pitch)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Technique {
    Scoop,
    Kobushi,
    Fall,
    Vibrato,
}

pub const TECHNIQUES: [Technique; 4] = [Technique::Scoop, Technique::Kobushi, Technique::Fall, Technique::Vibrato];
pub const SECTIONS: usize = 6;

#[derive(Clone, Debug, Default)]
pub struct Judged {
    /// for each note begun: how much of it was hit (0 to 1); None: still to come
    pub notes: Vec<Option<f32>>,
    pub marks: Vec<(Technique, f64)>,
    /// each 0 to 1
    pub pitch: f32,
    /// as `pitch`, with the notes that were nearly hit
    pub near: f32,
    pub timing: f32,
    pub steady: f32,
    pub expression: f32,
    pub technique: f32,
    /// 0 to 100, with three decimals as the machines show it
    pub total: f32,
    /// how much of each part of the song was hit (None: not sung yet)
    pub sections: [Option<f32>; SECTIONS],
}

impl Judged {
    pub fn count(&self, t: Technique) -> usize {
        self.marks.iter().filter(|m| m.0 == t).count()
    }
}

/// The distance to a note in semitones, in whichever octave is nearest.
pub fn off(pitch: f32, target: f32) -> f32 {
    let d = (pitch - target).rem_euclid(12.0);
    if d > 6.0 {
        d - 12.0
    } else {
        d
    }
}

/// A sound's worth at a distance from its note: all within half a semitone, none past 1.2.
fn worth(d: f32) -> f32 {
    ((1.2 - d.abs()) / 0.7).clamp(0.0, 1.0)
}

/// How far from a note's height the drawn line is still on its bar, in semitones: they touch
/// that far (`screen::Paint::bar()`).  With 0.6 and nine tenths for `ENOUGH`, a trained singer who
/// sang the same songs a second time got 77 % of the notes; now it is 88 %.
pub const ON_BAR: f64 = 0.85;
/// The part of a note that is enough for all of it: a voice takes a moment to arrive, and
/// nobody holds every note as long as the song's own singer.
const ENOUGH: f64 = 0.7;
/// Beside its bar a voice still earns a part of the note's points: nearly all of them next to
/// it, none so many semitones from the note's height.
const NEAR: f64 = 1.85;

/// The stretches of a note in which the voice is on its bar: (from, to) in the song's seconds.
/// `late`: the microphone's delay, still in the times of `sung`.
pub fn hits(n: &Note, tuning: f32, sung: &[Sung], late: f64) -> Vec<(f64, f64)> {
    heard(n, tuning, sung, late).0
}

/// The `hits()` of a note, and what the time beside its bar is worth, in seconds on it.
fn heard(n: &Note, tuning: f32, sung: &[Sung], late: f64) -> (Vec<(f64, f64)>, f64) {
    let first = |t: f64| sung.partition_point(|s| s.at - late < t);
    let mine = &sung[first(n.start - 0.05)..first(n.end + 0.05)];
    let target = n.semitone as f32 + tuning;
    let mut out: Vec<(f64, f64)> = vec![];
    let mut near = 0.0;
    for run in mine.split(|s| s.pitch.is_none()).filter(|r| !r.is_empty()) {
        let line: Vec<(f64, f64)> = run.iter().filter_map(|s| s.voice(target).map(|p| (s.at - late, off(p, target) as f64))).collect();
        let line = calm(&line);
        for w in line.windows(2).filter(|w| w[0].0 >= n.start && w[1].0 <= n.end && w[0].1.abs() > ON_BAR) {
            near += ((NEAR - w[0].1.abs()) / (NEAR - ON_BAR)).max(0.0) * (w[1].0 - w[0].0);
        }
        for (at, _) in line.into_iter().filter(|p| p.1.abs() <= ON_BAR) {
            match out.last_mut() {
                // (a consonant or a slip of a moment does not break the note)
                Some(l) if at - l.1 < 0.06 => l.1 = at,
                _ => out.push((at, at)),
            }
        }
    }
    out.iter_mut().for_each(|h| *h = (h.0.max(n.start), h.1.min(n.end)));
    // (a line that only crosses the bar was not on it)
    out.retain(|h| h.1 - h.0 > 0.05);
    (out, near)
}

/// How much a note counts by how sure it is what the singer sings there (`Note::sure`).
fn counts(sure: f32) -> f32 {
    ((sure - 0.7) / 0.25).clamp(0.05, 1.0)
}

/// How far to each side `calm()` looks: about one whole tremble of a voice.
const CALM_S: f64 = 0.1;

/// The sung line as it is drawn, (time, semitone): without the trembling and the small
/// waves of a voice, but still stepping from note to note.  Whether a note is hit is judged by
/// this line, so that gold is where the line is seen on the bar.
pub fn calm(line: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let around = |l: &[(f64, f64)], at: f64| (l.partition_point(|p| p.0 < at - CALM_S), l.partition_point(|p| p.0 <= at + CALM_S));
    // the middle height keeps the steps between notes sharp...
    let mut heights = vec![];
    let middle: Vec<(f64, f64)> = line
        .iter()
        .map(|p| {
            let (a, b) = around(line, p.0);
            heights.clear();
            heights.extend(line[a..b].iter().map(|p| p.1));
            let half = heights.len() / 2;
            (p.0, *heights.select_nth_unstable_by(half, f64::total_cmp).1)
        })
        .collect();
    // ... and a mean that counts the nearest most rounds what is left
    middle
        .iter()
        .map(|p| {
            let (a, b) = around(&middle, p.0);
            let (sum, all) = middle[a..b].iter().fold((0.0, 0.0), |(sum, all), q| {
                let weight = 1.0 - (q.0 - p.0).abs() / (CALM_S * 1.1);
                (sum + q.1 * weight, all + weight)
            });
            (p.0, sum / all)
        })
        .collect()
}

/// The part of the song (0 to 5) a moment belongs to.
pub fn section(notes: &[Note], at: f64) -> usize {
    let (Some(a), Some(b)) = (notes.first(), notes.last()) else { return 0 };
    (((at - a.start) / (b.end - a.start).max(1e-6) * SECTIONS as f64).max(0.0) as usize).min(SECTIONS - 1)
}

/// How late the microphone is against the song, found where the line fits the notes best
/// (None: too little was sung, or no delay is clearly better than the others).
pub fn delay(melody: &Melody, sung: &[Sung]) -> Option<f64> {
    let voiced: Vec<(f64, f32)> = sung.iter().filter_map(|s| s.pitch.map(|p| (s.at, p))).collect();
    if voiced.len() < 500 {
        return None;
    }
    let fit = |late: f64| {
        let mut i = 0;
        let mut sum = 0.0f32;
        for (at, p) in &voiced {
            let t = at - late;
            while i < melody.notes.len() && melody.notes[i].end <= t {
                i += 1;
            }
            if let Some(n) = melody.notes.get(i).filter(|n| n.start <= t) {
                sum += worth(off(*p, n.semitone as f32 + melody.tuning));
            }
        }
        sum / voiced.len() as f32
    };
    let all: Vec<(f64, f32)> = (-5..=45).map(|i| i as f64 * 0.01).map(|l| (l, fit(l))).collect();
    let mean = all.iter().map(|a| a.1).sum::<f32>() / all.len() as f32;
    let best = all.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
    // (the middle of the delays that are nearly as good)
    let near: Vec<f64> = all.iter().filter(|a| a.1 > best.1 - 0.004).map(|a| a.0).collect();
    (best.1 > 0.3 && best.1 > mean * 1.04).then(|| near.iter().sum::<f64>() / near.len() as f64)
}

/// A stretch of the line without silence: (time, semitone) with octave slips taken out.
fn stretches(sung: &[Sung]) -> Vec<Vec<(f64, f32)>> {
    let mut out: Vec<Vec<(f64, f32)>> = vec![];
    let mut open = false;
    for s in sung {
        let Some(mut p) = s.pitch else {
            continue;
        };
        if let Some(l) = out.last_mut().filter(|_| open) {
            let (t, last) = l[l.len() - 1];
            if s.at - t < 0.05 && s.at > t {
                // the finder may hear an octave more or less for a moment
                let jump = p - last;
                if jump.abs() > 8.0 {
                    p -= (jump / 12.0).round() * 12.0;
                }
                l.push((s.at, p));
                continue;
            }
        }
        out.push(vec![(s.at, p)]);
        open = true;
    }
    out.retain(|s| s.len() >= 8);
    // (one frame's slip is not a turn)
    for s in &mut out {
        let before = s.clone();
        for i in 1..s.len() - 1 {
            let mut w = [before[i - 1].1, before[i].1, before[i + 1].1];
            w.sort_by(f32::total_cmp);
            s[i].1 = w[1];
        }
    }
    out
}

/// The turning points of a line that are at least `least` semitones apart: (time, semitone).
fn turns(line: &[(f64, f32)], least: f32) -> Vec<(f64, f32)> {
    let mut out: Vec<(f64, f32)> = vec![];
    let (mut high, mut low) = (line[0], line[0]);
    let mut up: Option<bool> = None;
    for p in line {
        if p.1 > high.1 {
            high = *p;
        }
        if p.1 < low.1 {
            low = *p;
        }
        if up != Some(false) && high.1 - p.1 >= least {
            out.push(high);
            (up, low) = (Some(false), *p);
            high = *p;
        } else if up != Some(true) && p.1 - low.1 >= least {
            out.push(low);
            (up, high) = (Some(true), *p);
            low = *p;
        }
    }
    out
}

/// The techniques in the line.
fn techniques(melody: &Melody, line: &[Vec<(f64, f32)>]) -> Vec<(Technique, f64)> {
    let mut marks = vec![];
    let notes = &melody.notes;
    let near = |at: f64| notes.iter().filter(move |n| n.start - 0.15 <= at && at < n.end + 0.1);
    for s in line {
        let at = |t: f64| s.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).map(|p| p.1).unwrap_or(0.0);
        let (from, to) = (s[0].0, s[s.len() - 1].0);
        // trembling: turns that follow each other at 3.8 to 8.5 a second there and back
        let t = turns(s, 0.25);
        let mut shaking: Vec<(f64, f64)> = vec![];
        let mut i = 0;
        while i + 1 < t.len() {
            let mut j = i;
            while j + 1 < t.len() && (0.055..=0.14).contains(&(t[j + 1].0 - t[j].0)) && (t[j + 1].1 - t[j].1).abs() < 3.2 {
                j += 1;
            }
            if j - i >= 4 {
                marks.push((Technique::Vibrato, (t[i].0 + t[j].0) / 2.0));
                shaking.push((t[i].0 - 0.05, t[j].0 + 0.1));
            }
            i = j.max(i + 1);
        }
        let calm = |a: f64, b: f64| !shaking.iter().any(|s| s.0 < b && a < s.1);
        // a quick turn away from the note and back
        let sharp = turns(s, 0.6);
        let mut last = f64::MIN;
        for (time, height) in &sharp {
            let (a, b) = (time - 0.1, time + 0.1);
            if a < from + 0.03 || b > to - 0.03 || !calm(a, b) || time - last < 0.25 {
                continue;
            }
            let (l, r) = (at(a), at(b));
            let away = (height - l).abs().min((height - r).abs());
            // (inside one note: where the melody itself moves there is no turn)
            let inside = notes.iter().any(|n| n.start - 0.02 < a && b < n.end + 0.02);
            if (0.7..=3.2).contains(&away) && (l - r).abs() < 0.6 && (height - l).signum() == (height - r).signum() && inside {
                marks.push((Technique::Kobushi, *time));
                last = *time;
            }
        }
        if to - from < 0.25 {
            continue;
        }
        // rising into the note the stretch begins with, or into one after a small pause of the melody
        let first = near(from + 0.05).next().filter(|n| n.length() > 0.15);
        if let Some(n) = first {
            let target = n.semitone as f32 + melody.tuning;
            let low = s.iter().take_while(|p| p.0 < from + 0.12).map(|p| p.1).fold(f32::MAX, f32::min);
            let arrived = s.iter().filter(|p| p.0 > from + 0.06 && p.0 < from + 0.4).find(|p| off(p.1, target).abs() < 0.5);
            if let Some(p) = arrived {
                if (0.8..5.0).contains(&(p.1 - low)) && calm(from, p.0) {
                    marks.push((Technique::Scoop, from));
                }
            }
        }
        // falling off the last note
        let before = at(to - 0.3);
        let end = s[s.len() - 1].1;
        let down = s.iter().filter(|p| p.0 > to - 0.22).collect::<Vec<_>>();
        let falls = down.windows(2).filter(|w| w[1].1 <= w[0].1 + 0.03).count() as f32 > down.len() as f32 * 0.75;
        let held = near(to - 0.3).any(|n| off(before, n.semitone as f32 + melody.tuning).abs() < 0.8);
        if (1.0..9.0).contains(&(before - end)) && falls && held && calm(to - 0.25, to) {
            // (not where the melody goes down to a next note there)
            let next = notes.iter().any(|n| n.start > to - 0.3 && n.start < to + 0.02 && off(end, n.semitone as f32 + melody.tuning).abs() < 0.6);
            if !next {
                marks.push((Technique::Fall, to));
            }
        }
    }
    marks.sort_by(|a, b| a.1.total_cmp(&b.1));
    marks
}

/// Judges a line: `late` is the microphone's delay, `now` the moment of the song reached.
pub fn judge(melody: &Melody, sung: &[Sung], late: f64, now: f64) -> Judged {
    let sung: Vec<Sung> = sung.iter().map(|s| Sung { at: s.at - late, ..*s }).collect();
    let mut out = Judged { notes: vec![None; melody.notes.len()], ..Default::default() };
    let line = stretches(&sung);
    out.marks = techniques(melody, &line);
    let first = |t: f64| sung.partition_point(|s| s.at < t);
    let (mut hit, mut nearly, mut all, mut seconds) = (0.0f32, 0.0f32, 0.0f32, 0.0f64);
    let mut parts = [(0.0f32, 0.0f32); SECTIONS];
    let mut begins: Vec<f64> = vec![];
    let (mut steady, mut long) = (0.0f32, 0.0f32);
    let mut loud: Vec<(f32, f32)> = vec![];
    for (i, n) in melody.notes.iter().enumerate() {
        if n.start > now - late.max(0.0) {
            break;
        }
        let target = n.semitone as f32 + melody.tuning;
        let mine = &sung[first(n.start - 0.05)..first(n.end + 0.05)];
        let done = ((now - late - n.start) / n.length()).clamp(0.0, 1.0);
        let (on, near) = heard(n, melody.tuning, &sung, 0.0);
        let on: f64 = on.iter().map(|h| h.1 - h.0).sum();
        let part = |right: f64| (right / (n.length() * done * ENOUGH).max(0.01)).min(1.0) as f32;
        let h = part(on);
        out.notes[i] = Some(h);
        if done < 1.0 {
            continue;
        }
        let w = n.length().clamp(0.12, 1.2) as f32 * counts(n.sure);
        hit += h * w;
        nearly += part(on + near) * w;
        all += w;
        seconds += n.length();
        let p = &mut parts[section(&melody.notes, (n.start + n.end) / 2.0)];
        p.0 += h * w;
        p.1 += w;
        if h < 0.3 {
            continue;
        }
        let around = &sung[first(n.start - 0.3)..first((n.start + 0.4).min(n.end))];
        if let Some(b) = around.iter().find(|s| s.voice(target).is_some_and(|p| worth(off(p, target)) > 0.6)) {
            // (only notes that begin after another height or a pause show when they were begun)
            let before = i.checked_sub(1).map(|b| melody.notes[b]);
            if before.is_none_or(|b| n.start - b.end > 0.1 || b.semitone != n.semitone) {
                begins.push(b.at - n.start);
            }
        }
        if n.length() > 0.4 {
            // the middle of a long note, trembling smoothed out
            let inner: Vec<f32> = sung[first(n.start + 0.1)..first(n.end - 0.05)].iter().filter_map(|s| s.voice(target)).map(|p| off(p, target)).collect();
            if inner.len() > 20 {
                let smooth: Vec<f32> = inner.windows(17).map(|w| w.iter().sum::<f32>() / 17.0).collect();
                let mean = smooth.iter().sum::<f32>() / smooth.len() as f32;
                let away = (smooth.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / smooth.len() as f32).sqrt();
                steady += (1.0 - (away - 0.12) / 0.6).clamp(0.0, 1.0) * w;
                long += w;
            }
        }
        // the loudness of a note, mine and the singer's
        let mean = |v: &mut dyn Iterator<Item = f32>| {
            let (mut s, mut n) = (0.0, 0);
            for l in v {
                (s, n) = (s + l, n + 1);
            }
            (n > 3).then(|| s / n as f32)
        };
        let frame = |t: f64| ((t / melody.step) as usize).min(melody.level.len());
        let theirs = mean(&mut melody.level[frame(n.start)..frame(n.end)].iter().copied());
        let own = mean(&mut mine.iter().filter(|s| s.pitch.is_some()).map(|s| s.level));
        if let (Some(a), Some(b)) = (theirs, own) {
            loud.push((a, b));
        }
    }
    if all <= 0.0 {
        return out;
    }
    (out.pitch, out.near) = (hit / all, nearly / all);
    for (s, (h, a)) in out.sections.iter_mut().zip(parts) {
        *s = (a > 0.0).then(|| h / a);
    }
    if !begins.is_empty() {
        begins.sort_by(f64::total_cmp);
        // (what is late in every note is the way through the air and the cable)
        let usual = begins[begins.len() / 2].clamp(-0.12, 0.12);
        let timing = begins.iter().map(|b| (1.0 - ((b - usual).abs() - 0.08) / 0.25).clamp(0.0, 1.0)).sum::<f64>() as f32 / begins.len() as f32;
        // (the song's own singers have 0.8 to 0.85: a slide into a note has no one beginning)
        out.timing = (timing / 0.85).min(1.0);
    }
    out.steady = if long > 0.0 { steady / long } else { out.pitch };
    if loud.len() >= 8 {
        let n = loud.len() as f32;
        let (ma, mb) = (loud.iter().map(|l| l.0).sum::<f32>() / n, loud.iter().map(|l| l.1).sum::<f32>() / n);
        let (mut ab, mut aa, mut bb) = (0.0, 1e-6, 1e-6);
        for (a, b) in &loud {
            ab += (a - ma) * (b - mb);
            aa += (a - ma).powi(2);
            bb += (b - mb).powi(2);
        }
        let same = ab / (aa * bb as f32).sqrt();
        let range = (bb as f32 / n).sqrt();
        out.expression = 0.5 * (same / 0.55).clamp(0.0, 1.0) + 0.5 * ((range - 0.5) / 3.0).clamp(0.0, 1.0);
    }
    // about one technique for every eight seconds of singing is full marks, of any two kinds or more
    let enough = (seconds / 8.0).max(1.5);
    let kinds = TECHNIQUES.iter().filter(|t| out.count(**t) > 0).count();
    out.technique = ((out.marks.len() as f64 / enough) as f32).min(1.0) * if kinds > 1 { 1.0 } else { 0.7 };
    let rest = 10.0 * out.timing + 10.0 * out.steady + 10.0 * out.expression + 8.0 * out.technique;
    out.total = (total(out.pitch, out.near, rest) * 1000.0).round() / 1000.0;
    out
}

/// The points for the notes hit (`pitch`; `near`: with those nearly hit) and up to 38 for how
/// they are sung.  As on the machines, somebody who gets seven or eight notes of ten has about 80.
fn total(pitch: f32, near: f32, rest: f32) -> f32 {
    let notes = (pitch + near) / 2.0;
    // (a wrong song meets a note in ten by chance, one note held throughout two or three: below
    // six of ten there is less and less for anything but the notes)
    let real = ((notes - 0.25) / 0.35).clamp(0.0, 1.0);
    62.0 * notes + real * real * (3.0 - 2.0 * real) * rest
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f64 = 0.0116;

    fn melody() -> Melody {
        // 24 notes of 0.6 s with short rests, in a tune
        let tune = [60, 62, 64, 65, 67, 65, 64, 62];
        let notes: Vec<Note> = (0..24).map(|i| Note { start: 1.0 + i as f64 * 0.8, end: 1.6 + i as f64 * 0.8, semitone: tune[i % 8], sure: 1.0 }).collect();
        let n = (22.0 / STEP) as usize;
        let level = (0..n).map(|f| -20.0 + 4.0 * (f as f32 * STEP as f32 * 0.9).sin()).collect();
        Melody { notes, step: STEP, onset: vec![0.0; n], active: vec![true; n], level, tuning: 0.0 }
    }

    /// Sings the melody through `f`: (note, seconds since its beginning) gives what is added in
    /// semitones, or None for silence; `late` seconds after the song.
    fn sing(m: &Melody, late: f64, f: impl Fn(usize, f64) -> Option<f32>) -> Vec<Sung> {
        (0..(21.0 / STEP) as usize)
            .map(|i| {
                let at = i as f64 * STEP;
                let t = at - late;
                let n = m.notes.iter().position(|n| n.start <= t && t < n.end);
                let pitch = n.and_then(|n| f(n, t - m.notes[n].start).map(|d| m.notes[n].semitone as f32 + d));
                Sung { at, pitch, other: None, level: -30.0 + 4.0 * (t as f32 * 0.9).sin() }
            })
            .collect()
    }

    #[test]
    fn good_singing_is_worth_more_than_bad_singing_and_silence_nothing() {
        let m = melody();
        let good = judge(&m, &sing(&m, 0.0, |_, _| Some(0.1)), 0.0, 21.0);
        assert!(good.pitch > 0.99 && good.timing > 0.95 && good.steady > 0.95, "{good:?}");
        assert!((88.0..=93.0).contains(&good.total), "{}", good.total);
        let octave = judge(&m, &sing(&m, 0.0, |_, _| Some(-12.1)), 0.0, 21.0);
        assert!((octave.total - good.total).abs() < 1.0);
        let wrong = judge(&m, &sing(&m, 0.0, |n, _| Some(if n % 2 == 0 { 3.0 } else { 0.0 })), 0.0, 21.0);
        assert!((40.0..75.0).contains(&wrong.total), "{}", wrong.total);
        let droning = judge(&m, &sing(&m, 0.0, |n, _| Some(61.0 - m.notes[n].semitone as f32)), 0.0, 21.0);
        assert!(droning.total < 30.0, "{}", droning.total);
        let silent = judge(&m, &sing(&m, 0.0, |_, _| None), 0.0, 21.0);
        assert_eq!(silent.total, 0.0);
        assert_eq!(silent.notes, vec![Some(0.0); 24]);
        // the second half is still to come
        let half = judge(&m, &sing(&m, 0.0, |_, _| Some(0.0)), 0.0, 10.7);
        assert!(half.notes[11].is_some() && half.notes[13].is_none());
        assert!(half.sections[0].is_some() && half.sections[5].is_none());
    }

    #[test]
    fn only_the_part_sung_right_counts() {
        let m = melody();
        let notes = |f: &dyn Fn(usize, f64) -> Option<f32>| judge(&m, &sing(&m, 0.0, f), 0.0, 21.0).notes.into_iter().map(|n| n.unwrap()).collect::<Vec<f32>>();
        // (notes of 0.6 s)
        let half = notes(&|_, t| Some(if t > 0.3 { 0.1 } else { 3.0 }));
        assert!(half.iter().all(|n| (0.4..0.65).contains(n)), "{half:?}");
        let quarter = notes(&|_, t| Some(if t < 0.17 { 0.1 } else { 3.0 }));
        assert!(quarter.iter().all(|n| (0.15..0.4).contains(n)), "{quarter:?}");
        // a semitone off is beside the bar, a trembling voice on it is not
        let flat = notes(&|_, _| Some(-0.95));
        assert!(flat.iter().all(|n| *n == 0.0), "{flat:?}");
        let shaking = notes(&|_, t| Some(0.8 * (t * 5.5 * std::f64::consts::TAU).sin() as f32));
        assert!(shaking.iter().all(|n| *n > 0.9), "{shaking:?}");
        // about how far off most people sing (the bar and the line are thick enough to touch)
        let near = notes(&|n, _| Some(if n % 2 == 0 { 0.7 } else { -0.7 }));
        assert!(near.iter().all(|n| *n > 0.9), "{near:?}");
        // sliding past the height of a note is not singing it
        let slide = notes(&|_, t| Some((t * 25.0) as f32 - 5.5));
        assert!(slide.iter().all(|n| *n < 0.2), "{slide:?}");
    }

    #[test]
    fn of_two_voices_the_one_on_the_note_counts() {
        let m = melody();
        // a third above the melody, with the melody beside it in every note but the first
        let mut two = sing(&m, 0.0, |_, _| Some(4.0));
        let melody = sing(&m, 0.0, |n, _| (n > 0).then_some(0.2));
        two.iter_mut().zip(&melody).for_each(|(s, m)| s.other = m.pitch);
        let j = judge(&m, &two, 0.0, 21.0);
        assert!(j.notes[0] == Some(0.0) && j.notes[1..].iter().all(|n| n.unwrap() > 0.9), "{:?}", j.notes);
        assert_eq!(two[two.len() / 2].voice(0.0), two[two.len() / 2].pitch);
    }

    #[test]
    fn a_near_miss_is_worth_a_part_and_no_gold() {
        let m = melody();
        let off = |d: f32| judge(&m, &sing(&m, 0.0, |_, _| Some(d)), 0.0, 21.0);
        let (on, close, beside, wrong) = (off(0.3), off(1.0), off(1.5), off(2.0));
        assert!(on.pitch > 0.99 && on.near > 0.99, "{on:?}");
        assert!((0.8..=1.0).contains(&close.near) && (0.3..0.7).contains(&beside.near), "{} {}", close.near, beside.near);
        assert!(close.pitch == 0.0 && close.notes.iter().all(|n| *n == Some(0.0)) && hits(&m.notes[0], 0.0, &sing(&m, 0.0, |_, _| Some(1.0)), 0.0).is_empty());
        assert_eq!((wrong.pitch, wrong.near), (0.0, 0.0));
        assert!(on.total > close.total + 20.0 && close.total > beside.total && beside.total > wrong.total, "{} {} {} {}", on.total, close.total, beside.total, wrong.total);
    }

    #[test]
    fn a_note_the_guide_is_not_sure_of_counts_little() {
        let mut m = melody();
        // every fourth note is missed
        let sung = sing(&m, 0.0, |n, _| (n % 4 != 1).then_some(0.0));
        let sure = judge(&m, &sung, 0.0, 21.0);
        assert!((0.7..0.8).contains(&sure.pitch), "{}", sure.pitch);
        m.notes.iter_mut().skip(1).step_by(4).for_each(|n| n.sure = 0.2);
        let doubtful = judge(&m, &sung, 0.0, 21.0);
        assert!(doubtful.pitch > 0.95 && doubtful.total > sure.total + 5.0, "{} {}", doubtful.pitch, doubtful.total);
        assert_eq!(doubtful.notes, sure.notes);
    }

    /// (shares of the notes as measured with recorded singers, and about what the machines give)
    #[test]
    fn ordinary_singing_gets_about_eighty() {
        // seven and a half of ten notes, half of the others nearly, sung without much art
        let usual = total(0.75, 0.87, 28.0);
        assert!((78.0..=84.0).contains(&usual), "{usual}");
        assert!((90.0..=96.0).contains(&total(0.9, 0.94, 34.0)));
        assert!((58.0..=70.0).contains(&total(0.5, 0.65, 26.0)));
        assert_eq!(total(1.0, 1.0, 38.0), 100.0);
        // a wrong song, one note held throughout, and nothing
        assert!(total(0.1, 0.17, 25.0) < 10.0 && total(0.17, 0.26, 25.0) < 20.0);
        assert_eq!(total(0.0, 0.0, 0.0), 0.0);
        // more is always worth more
        let line: Vec<f32> = (0..=100).map(|p| total(p as f32 / 100.0, p as f32 / 100.0, 25.0)).collect();
        assert!(line.windows(2).all(|w| w[0] < w[1]), "{line:?}");
    }

    #[test]
    fn gold_is_where_the_line_is_on_the_bar() {
        let m = melody();
        let n = &m.notes[2];
        // right from 0.2 to 0.4 s of a note, sung 0.15 s late
        let sung = sing(&m, 0.15, |_, t| Some(if (0.2..0.4).contains(&t) { 0.2 } else { -2.0 }));
        let h = hits(n, 0.0, &sung, 0.15);
        assert_eq!(h.len(), 1, "{h:?}");
        assert!((h[0].0 - n.start - 0.2).abs() < 0.03 && (h[0].1 - n.start - 0.4).abs() < 0.03, "{h:?}");
        assert!(hits(n, 0.0, &[], 0.0).is_empty());
    }

    #[test]
    fn the_sung_line_is_drawn_without_its_trembling() {
        const STEP: f64 = 0.0116;
        let tau = std::f64::consts::TAU;
        // a second each on 60 and 64 with vibrato and a little roughness
        let line: Vec<(f64, f64)> = (0..172)
            .map(|i| {
                let at = i as f64 * STEP;
                let rough = if i % 3 == 0 { 0.15 } else { -0.05 };
                (at, if at < 1.0 { 60.0 } else { 64.0 } + 0.6 * (at * 5.5 * tau).sin() + rough)
            })
            .collect();
        let drawn = calm(&line);
        assert_eq!(drawn.iter().map(|p| p.0).collect::<Vec<_>>(), line.iter().map(|p| p.0).collect::<Vec<_>>());
        for (at, height) in &drawn {
            let note = if *at < 1.0 { 60.0 } else { 64.0 };
            // (both ends of the line and the step itself aside)
            if (0.15..0.85).contains(at) || (1.15..1.85).contains(at) {
                assert!((height - note).abs() < 0.2, "{height} at {at}");
            }
        }
        // a short note between two others still shows
        let short: Vec<(f64, f64)> = (0..86).map(|i| (i as f64 * STEP, if (43..60).contains(&i) { 65.0 } else { 62.0 })).collect();
        assert!(calm(&short).iter().map(|p| p.1).fold(0.0, f64::max) > 64.5);
        assert_eq!(calm(&[]), []);
    }

    #[test]
    fn the_microphones_delay_is_found() {
        let m = melody();
        let s = sing(&m, 0.17, |_, _| Some(0.0));
        let d = delay(&m, &s).expect("a delay");
        assert!((d - 0.17).abs() < 0.03, "{d}");
        assert!(judge(&m, &s, d, 21.2).total > 88.0);
        assert_eq!(delay(&m, &sing(&m, 0.0, |_, _| None)), None);
    }

    #[test]
    fn techniques_are_counted() {
        let m = melody();
        let counts = |f: &dyn Fn(usize, f64) -> Option<f32>| {
            let j = judge(&m, &sing(&m, 0.0, f), 0.0, 21.0);
            TECHNIQUES.map(|t| j.count(t))
        };
        assert_eq!(counts(&|_, _| Some(0.0)), [0, 0, 0, 0]);
        // each in three of the notes
        let some = |n: usize| n % 8 == 3;
        assert_eq!(counts(&|n, t| Some(if some(n) { ((t - 0.15) * 12.0).min(0.0) as f32 } else { 0.0 })), [3, 0, 0, 0]);
        assert_eq!(counts(&|n, t| Some(if some(n) && (t - 0.3).abs() < 0.07 { 1.5 * (1.0 - (t - 0.3).abs() / 0.07) as f32 } else { 0.0 })), [0, 3, 0, 0]);
        assert_eq!(counts(&|n, t| Some(if some(n) { ((0.4 - t) * 12.0).min(0.0) as f32 } else { 0.0 })), [0, 0, 3, 0]);
        assert_eq!(counts(&|n, t| Some(if some(n) { 0.5 * (t * 5.5 * std::f64::consts::TAU).sin() as f32 } else { 0.0 })), [0, 0, 0, 3]);
    }
}
