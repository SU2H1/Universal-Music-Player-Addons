//! Lyrics whose times are wrong: lines that nobody sings, squeezed into a moment (a verse the
//! file repeats by mistake), are left out, and lines that are early or late (a file made for
//! another edition of the song) are moved to where the singer really begins.

/// A line of the file: its second, how many letters it has (a character of Japanese, Chinese
/// or Korean counts as two), and its length in beats (syllables, or kana).
#[derive(Clone, Copy, Debug)]
pub struct Timed {
    pub at: f64,
    pub letters: usize,
    pub beats: f64,
}

/// `RUN` lines in a row with more letters a second than this are not sung by anybody.  The
/// player judges lyrics by the same numbers (`lyrics::squeezed_from()`): the fastest real
/// songs stay below 29, and files with a verse squeezed into a moment are at 47 and more.
const RUN: usize = 6;
const LETTERS_A_SECOND: f64 = 36.0;
/// Lines closer than this are one: a line and its translation.
const TOGETHER_S: f64 = 0.1;

/// What each line's time needs: `None` where nobody sings it, otherwise the seconds it is to
/// be moved.  `active`: whether the singer is heard (consonants too), for
/// each `step` seconds.
pub fn right(lines: &[Timed], active: &[bool], step: f64) -> Vec<Option<f64>> {
    // lines at the same time stay together
    let mut groups: Vec<Timed> = vec![];
    let mut group = Vec::with_capacity(lines.len());
    for l in lines {
        match groups.last_mut() {
            Some(g) if l.at - g.at < TOGETHER_S => {
                g.letters = g.letters.max(l.letters);
                g.beats = g.beats.max(l.beats);
            }
            _ => groups.push(*l),
        }
        group.push(groups.len() - 1);
    }
    let wrong = squeezed(&groups);
    let sung: Vec<Timed> = groups.iter().zip(&wrong).filter(|(_, w)| !**w).map(|(g, _)| *g).collect();
    let after: Vec<bool> = (0..groups.len()).filter(|i| !wrong[*i]).map(|i| i > 0 && wrong[i - 1]).collect();
    let mut shifts = shifts(&sung, &after, active, step).into_iter();
    let moved: Vec<Option<f64>> = wrong.iter().map(|w| if *w { None } else { shifts.next() }).collect();
    group.into_iter().map(|g| moved[g]).collect()
}

/// For each line, whether it is one of a squeezed run.
fn squeezed(lines: &[Timed]) -> Vec<bool> {
    let mut out = vec![false; lines.len()];
    let pace = |l: &[Timed]| l[..l.len() - 1].iter().map(|l| l.letters).sum::<usize>() as f64 / (l[l.len() - 1].at - l[0].at).max(0.01);
    for (i, w) in lines.windows(RUN + 1).enumerate() {
        if pace(w) > LETTERS_A_SECOND {
            // (a line at either end that has the time it needs is a real one)
            let quick: Vec<bool> = w.windows(2).map(|l| pace(l) > LETTERS_A_SECOND / 2.0).collect();
            let from = quick.iter().position(|q| *q).unwrap_or(0);
            let to = quick.iter().rposition(|q| *q).map_or(RUN, |t| t + 1);
            out[i + from..i + to].fill(true);
        }
    }
    // such a run often ends less hurried: it goes on for as long as the lines that follow
    // are still sung twice as fast as the song's others
    let mut paces: Vec<f64> = lines.windows(2).enumerate().filter(|(i, _)| !out[*i]).map(|(_, w)| pace(w)).collect();
    if paces.is_empty() {
        return out;
    }
    let half = paces.len() / 2;
    let usual = *paces.select_nth_unstable_by(half, f64::total_cmp).1;
    for i in 1..lines.len().saturating_sub(3) {
        if out[i - 1] && !out[i] {
            out[i] = pace(&lines[i..(i + RUN + 1).min(lines.len())]) > 2.0 * usual;
        }
    }
    out
}

/// The shifts that are tried, in seconds: 20 to each side, a tenth apart.
const FAR: usize = 200;
const STEP_S: f64 = 0.1;

/// The gain a line, on average, that is worth moving them.  (28 songs with measured times: at
/// most 0.2 where the file is right, and nearly always more where it is 0.6 seconds off.)
const CLEAR: f32 = 0.25;
/// A singer who is heard more than this share of the song (a choir that never stops) does not
/// show where a line begins.
const ALWAYS: f32 = 0.87;

/// The voice of the song: for each frame whether the singer is heard.
struct Heard {
    /// how many frames were sung before each one
    sum: Vec<u32>,
    /// how clearly a phrase begins at each frame or next to it (0 to 1)
    begins: Vec<f32>,
    step: f64,
}

impl Heard {
    fn new(active: &[bool], step: f64) -> Heard {
        let mut sum = vec![0u32; active.len() + 1];
        for (i, a) in active.iter().enumerate() {
            sum[i + 1] = sum[i] + *a as u32;
        }
        let share = |a: isize, b: isize| {
            let place = |i: isize| i.clamp(0, active.len() as isize) as usize;
            (sum[place(b)] - sum[place(a)]) as f32 / (b - a) as f32
        };
        // sung for the next quarter of a second, and not for a little longer before
        let sharp: Vec<f32> = (0..active.len() as isize).map(|i| (share(i, i + 20) - share(i - 26, i - 1)).max(0.0)).collect();
        let begins = (0..sharp.len()).map(|i| sharp[i.saturating_sub(6)..(i + 7).min(sharp.len())].iter().copied().fold(0.0, f32::max)).collect();
        Heard { sum, begins, step }
    }

    fn frame(&self, at: f64) -> usize {
        ((at / self.step).max(0.0) as usize).min(self.begins.len())
    }

    /// The share of a stretch in which the singer is heard.
    fn share(&self, from: f64, to: f64) -> f32 {
        let (a, b) = (self.frame(from), self.frame(to));
        (self.sum[b.max(a)] - self.sum[a]) as f32 / (b.max(a) - a).max(1) as f32
    }
}

/// How far each line is to be moved, in seconds, so that lines begin where the singer does,
/// are sung while they last and leave the pauses free.  Neighbours move alike: only a clear
/// gain makes them move apart (Viterbi over the shifts of `FAR`).  `after`: the lines that
/// follow a squeezed run.
fn shifts(lines: &[Timed], after: &[bool], active: &[bool], step: f64) -> Vec<f64> {
    let sung = active.iter().filter(|a| **a).count();
    // (too little is heard of a voice that is unlike most: see `singer::unlike()`)
    if lines.len() < 4 || (sung as f64 * step) < 0.4 * lines.len() as f64 {
        return vec![0.0; lines.len()];
    }
    let usual = sung as f32 / active.len() as f32;
    if usual > ALWAYS {
        return vec![0.0; lines.len()];
    }
    const APART: f32 = 4.6;
    const MOST_APART: f32 = 7.0;
    let heard = Heard::new(active, step);
    let length = active.len() as f64 * step;
    let gap = |i: usize| lines.get(i + 1).map_or(30.0, |n| (n.at - lines[i].at).max(0.05));
    let mut paces: Vec<f64> = (0..lines.len()).map(|i| gap(i).min(8.0) / lines[i].beats.max(1.0)).collect();
    let half = paces.len() / 2;
    let pace = *paces.select_nth_unstable_by(half, f64::total_cmp).1;
    let needs = |i: usize| lines[i].beats.max(1.0) * pace;
    // after a squeezed run the times mean nothing until a line has the time it needs: these
    // lines go where they fit best, one after the other
    let mut loose = after.to_vec();
    for i in 1..lines.len() {
        loose[i] |= loose[i - 1] && gap(i - 1) < needs(i - 1) * 0.6;
    }
    let shift = |k: usize| (k as f64 - FAR as f64) * STEP_S;
    // what line `i` is worth at each shift
    let worth = |i: usize| -> Vec<f32> {
        let long = if loose[i] { needs(i) } else { gap(i).min(needs(i) * 1.1) };
        let rest = gap(i) - long * 1.3;
        (0..=2 * FAR)
            .map(|k| {
                let at = lines[i].at + shift(k);
                let little = 0.02 * shift(k).abs() as f32;
                if at < 0.0 || at > length - 0.2 {
                    return -5.0 - little;
                }
                let mut w = 2.2 * heard.begins[heard.frame(at).min(heard.begins.len() - 1)];
                w += 3.6 * (heard.share(at, at + long * 0.85) - usual) * (long / 2.0).min(2.0) as f32;
                if rest > 1.0 {
                    let quiet = at + long * 1.3;
                    w -= 0.5 * (heard.share(quiet, quiet + rest.min(6.0)) - usual) * (rest / 2.0).min(2.0) as f32;
                }
                if i == 0 {
                    w -= 0.5 * (heard.share(at - 6.0, at - 0.1) - usual) * (at.min(6.0) / 3.0) as f32;
                }
                w - little
            })
            .collect()
    };
    let mut best = worth(0);
    let mut as_it_is = best[FAR];
    let mut from: Vec<Vec<u16>> = vec![];
    // (further apart than this, every distance costs the same)
    let near = (MOST_APART as f64 / APART as f64 / STEP_S).ceil() as usize;
    for i in 1..lines.len() {
        let top = (0..best.len()).max_by(|a, b| best[*a].total_cmp(&best[*b])).unwrap_or(FAR);
        let own = worth(i);
        as_it_is += own[FAR];
        let (mut now, mut back) = (vec![0.0f32; best.len()], vec![0u16; best.len()]);
        for k in 0..best.len() {
            let (mut most, mut way) = (best[top] - MOST_APART, top);
            if loose[i] {
                // (whoever came before must have been sung by then)
                let by = lines[i].at + shift(k) - lines[i - 1].at - needs(i - 1) * 0.7;
                let end = ((by / STEP_S).floor() + FAR as f64 + 1.0).clamp(0.0, best.len() as f64) as usize;
                if let Some(j) = (0..end).max_by(|a, b| best[*a].total_cmp(&best[*b])).filter(|j| best[*j] > most) {
                    (most, way) = (best[j], j);
                }
            }
            for (j, b) in best.iter().enumerate().take((k + near + 1).min(best.len())).skip(k.saturating_sub(near)) {
                let v = b - (APART * (k.abs_diff(j) as f64 * STEP_S) as f32).min(MOST_APART);
                if v > most || v == most && j == k {
                    (most, way) = (v, j);
                }
            }
            (now[k], back[k]) = (most + own[k], way as u16);
        }
        best = now;
        from.push(back);
    }
    // most files are right: without a clear gain they stay as they are
    if !after.contains(&true) && best.iter().copied().fold(f32::MIN, f32::max) - as_it_is < CLEAR * lines.len() as f32 {
        return vec![0.0; lines.len()];
    }
    let mut k = (0..best.len()).max_by(|a, b| best[*a].total_cmp(&best[*b])).unwrap_or(FAR);
    let mut out = vec![shift(k)];
    for back in from.iter().rev() {
        k = back[k] as usize;
        out.push(shift(k));
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f64 = 0.0116;

    /// A song of twenty lines, unevenly apart, and the voice that sings them.
    fn song() -> (Vec<Timed>, Vec<bool>) {
        let mut at = 12.0;
        let mut active = vec![false; (150.0 / STEP) as usize];
        let lines = (0..20)
            .map(|i| {
                let l = Timed { at, letters: 24, beats: 8.0 + (i % 3) as f64 };
                let long = l.beats * 0.3;
                active[(at / STEP) as usize..((at + long) / STEP) as usize].fill(true);
                at += long + 0.6 + (i * 7 % 5) as f64 * 0.7;
                l
            })
            .collect();
        (lines, active)
    }

    fn moved(lines: &[Timed], by: impl Fn(usize) -> f64) -> Vec<Timed> {
        lines.iter().enumerate().map(|(i, l)| Timed { at: l.at + by(i), ..*l }).collect()
    }

    #[test]
    fn early_and_late_lines_go_to_where_the_singer_begins() {
        let (lines, active) = song();
        for (name, late) in [("right", 0.0), ("early", -4.0), ("late", 6.5)] {
            for (i, s) in right(&moved(&lines, |_| late), &active, STEP).into_iter().enumerate() {
                assert!((s.unwrap() + late).abs() < 0.25, "{name}: line {i} by {s:?}");
            }
        }
        // from the middle on: another edition with a longer solo
        let half = right(&moved(&lines, |i| if i < 10 { 0.0 } else { -5.0 }), &active, STEP);
        assert!(half.iter().enumerate().all(|(i, s)| (s.unwrap() - if i < 10 { 0.0 } else { 5.0 }).abs() < 0.25), "{half:?}");
    }

    #[test]
    fn a_squeezed_verse_is_left_out() {
        let (mut lines, active) = song();
        // the verse again, in ten lines of half a second each, before the eleventh line
        let verse: Vec<Timed> = (0..10).map(|i| Timed { at: lines[10].at - 5.2 + i as f64 * 0.5, letters: 28, beats: 9.0 }).collect();
        lines.retain(|l| l.at < verse[0].at || l.at >= verse[9].at);
        let before = lines.iter().filter(|l| l.at < verse[0].at).count();
        lines.splice(before..before, verse);
        let s = right(&lines, &active, STEP);
        for (i, s) in s.iter().enumerate() {
            assert_eq!(s.is_none(), (before..before + 10).contains(&i), "line {i}: {s:?}");
            assert!(s.unwrap_or(0.0).abs() < 0.25, "line {i}: {s:?}");
        }
    }

    #[test]
    fn the_lines_after_a_squeezed_verse_find_their_places() {
        let (mut lines, active) = song();
        // the last three lines are sung as before, but the file has them hurried behind the verse
        let sung: Vec<f64> = lines[17..].iter().map(|l| l.at).collect();
        let from = sung[0] - 1.0;
        lines.truncate(17);
        lines.extend((0..12).map(|i| Timed { at: from + i as f64 * 0.45, letters: 28, beats: 9.0 }));
        lines.extend((0..3).map(|i| Timed { at: from + 5.4 + i as f64 * 1.1, letters: 14, beats: 8.0 }));
        let s = right(&lines, &active, STEP);
        assert!(s[17..29].iter().all(|s| s.is_none()), "{s:?}");
        for (l, at) in lines[29..].iter().zip(&s[29..]).map(|(l, s)| l.at + s.unwrap()).zip(sung) {
            assert!((l - at).abs() < 0.25, "{l} for {at}");
        }
    }

    #[test]
    fn a_line_and_its_translation_stay_together() {
        let (lines, active) = song();
        let both: Vec<Timed> = moved(&lines, |_| 3.0).iter().flat_map(|l| [*l, Timed { letters: 60, ..*l }]).collect();
        let s = right(&both, &active, STEP);
        assert!(s.chunks(2).all(|p| p[0] == p[1] && (p[0].unwrap() + 3.0).abs() < 0.25), "{s:?}");
    }

    #[test]
    fn without_a_voice_nothing_moves() {
        let (lines, active) = song();
        assert!(right(&lines, &vec![false; active.len()], STEP).iter().all(|s| *s == Some(0.0)));
        assert!(right(&[], &active, STEP).is_empty() && right(&lines, &[], STEP).len() == 20);
    }
}
