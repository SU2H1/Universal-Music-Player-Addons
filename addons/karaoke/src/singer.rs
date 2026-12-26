//! Whether it is the singer who is heard: the voice that `separate.rs` takes out of a song
//! also holds what sounds like one, above all guitar solos.  Each frame of the voice's line
//! gets the odds that it is sung, from how loud the voice is against its usual loudness and
//! against the whole song, and from what the network of `ear.rs` hears in both.

use std::ops::Range;
use std::sync::atomic::AtomicBool;

use crate::ear::{self, Ear};
use crate::melody::Note;
use crate::pitch::{seconds, Line, STEP};
use crate::separate::VOICE_RATE;
use crate::wave;

/// Frames that are looked at together (half a second).
const AROUND: usize = 21;
/// The odds are cut here, so that no single moment decides.
const MOST: f32 = 6.0;
/// What each frame counts (they are not independent: about 25 say one thing), and what a
/// change between singing and not singing costs.
const EACH: f32 = 0.04;
const CHANGE: f32 = 3.0;

/// What a line of the lyrics adds to the odds while it lasts.
pub const IN_A_LINE: f32 = 1.5;
/// ... and what a line adds that would have next to no notes otherwise.
pub const IN_A_POOR_LINE: f32 = 4.5;
/// What the beginning of a syllable adds, where the singer is heard least clearly, and for how
/// long (seconds).
pub const AT_A_SYLLABLE: f32 = 4.0;
pub const SYLLABLE: f64 = 0.3;
/// A note that counts less than this (`trust`) is seldom the singer: it is an echo, a choir or an
/// instrument.  Where no syllable begins, it has to be clearer.
pub const CLEAR: f32 = 0.3;
pub const CLEAR_ALONE: f32 = 0.6;

/// The whole song in one channel at the rate the network hears; `x` is stereo at `wave::RATE`.
pub fn small(x: &[f32]) -> Vec<f32> {
    resample(&x.chunks_exact(2).map(|s| (s[0] + s[1]) / 2.0).collect::<Vec<f32>>(), wave::RATE, ear::RATE)
}

/// The separated voice at that rate.
pub fn small_voice(voice: &[f32]) -> Vec<f32> {
    resample(voice, VOICE_RATE, ear::RATE)
}

/// `x` at a lower rate (a windowed sinc of 12 zero crossings to each side).
fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    let step = from as f64 / to as f64;
    let half = 12.0 * step;
    // the filter at 64 places between two samples
    const FINE: usize = 64;
    let taps = 2 * half.ceil() as usize + 1;
    let table: Vec<f32> = (0..FINE)
        .flat_map(|p| {
            (0..taps).map(move |i| {
                let t = i as f64 - half.ceil() - p as f64 / FINE as f64;
                let u = t / step * 0.95;
                let sinc = if u.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u) };
                let window = (0.5 + 0.5 * (std::f64::consts::PI * (t / half).clamp(-1.0, 1.0)).cos()).max(0.0);
                (sinc * window * 0.95 / step) as f32
            })
        })
        .collect();
    (0..(x.len() as f64 / step) as usize)
        .map(|i| {
            let at = i as f64 * step;
            let row = &table[((at.fract() * FINE as f64) as usize).min(FINE - 1) * taps..][..taps];
            let start = at as isize - half.ceil() as isize;
            match usize::try_from(start).ok().and_then(|s| x.get(s..s + taps)) {
                Some(x) => x.iter().zip(row).map(|(a, b)| a * b).sum(),
                None => row.iter().enumerate().map(|(k, w)| w * usize::try_from(start + k as isize).ok().and_then(|s| x.get(s)).copied().unwrap_or(0.0)).sum(),
            }
        })
        .collect()
}

/// The energy between 120 and 4,000 Hz (where voices are) for each of `n` steps of
/// `step` samples.
fn energy(x: &[f32], rate: u32, step: f64, n: usize) -> Vec<f64> {
    let mut out = vec![0.0f64; n];
    let near = |hz: f64| 1.0 - (-std::f64::consts::TAU * hz / rate as f64).exp();
    let (low, high) = (near(120.0), near(4000.0));
    let (mut l, mut h) = ([0.0f64; 2], [0.0f64; 2]);
    for (i, v) in x.iter().enumerate() {
        let mut v = *v as f64;
        for s in &mut l {
            *s += (v - *s) * low;
            v -= *s;
        }
        for s in &mut h {
            *s += (v - *s) * high;
            v = *s;
        }
        if let Some(o) = out.get_mut((i as f64 / step) as usize) {
            *o += v * v / step;
        }
    }
    out
}

/// The mean of `x` around each place.
fn smooth(x: &[f64]) -> Vec<f64> {
    let mut sum = vec![0.0; x.len() + 1];
    for (i, v) in x.iter().enumerate() {
        sum[i + 1] = sum[i] + v;
    }
    (0..x.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(AROUND), (i + AROUND + 1).min(x.len()));
            ((sum[b] - sum[a]) / (b - a) as f64).max(0.0)
        })
        .collect()
}

fn db(e: f64) -> f32 {
    10.0 * (e + 1e-9).log10() as f32
}

/// What tells a singer in one frame: how loud the voice is against its usual loudness and
/// against the song, how much it sounds like singing and like an instrument, and how much the
/// whole song sounds like one with a singer.
type Clues = [f32; 5];
/// What each clue counts, and the odds without any (from 84 songs whose singer was also
/// recorded alone).
const WEIGHTS: Clues = [0.17, 0.07, 0.15, -0.3, 0.55];
const OTHERWISE: f32 = 6.4;

/// The clues for each frame of `line`, the line of `voice` (at `VOICE_RATE`); `song` and
/// `little` are `small()`'s and `small_voice()`'s.  None where no pitch is heard; empty when
/// stopped, or without anything to hear.
fn clues(ear: &Ear, line: &Line, voice: &[f32], little: &[f32], song: &[f32], stop: &AtomicBool) -> Vec<Option<Clues>> {
    let n = line.pitch.len();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 6);
    let mine = energy(voice, VOICE_RATE, STEP as f64, n);
    let all = energy(song, ear::RATE, STEP as f64 * ear::RATE as f64 / VOICE_RATE as f64, n);
    let voiced: Vec<f64> = mine.iter().zip(&line.pitch).map(|(e, p)| if p.is_some() { *e } else { 0.0 }).collect();
    let mut usual: Vec<f64> = voiced.iter().copied().filter(|e| *e > 0.0).collect();
    if usual.is_empty() {
        return vec![];
    }
    let place = usual.len() * 9 / 10;
    let usual = db(*usual.select_nth_unstable_by(place, f64::total_cmp).1);
    let in_voice = ear.listen(little, threads, stop);
    let in_song = ear.listen(song, threads, stop);
    if in_voice.is_empty() || in_song.is_empty() {
        return vec![];
    }
    let (voiced, mine, all) = (smooth(&voiced), smooth(&mine), smooth(&all));
    (0..n)
        .map(|f| {
            line.pitch[f]?;
            let at = seconds(f, VOICE_RATE);
            let (v, s) = (ear::at(&in_voice, at), ear::at(&in_song, at));
            let loud = (db(voiced[f]) - usual).max(-40.0);
            let share = (db(mine[f]) - db(all[f])).max(-40.0);
            Some([loud, share, v.singing, v.instrument, s.song])
        })
        .collect()
}

/// The odds (as logarithms: above 0 for sung) of each frame of `line`.  0 where no pitch is
/// heard, and everywhere without the network or when stopped.
pub fn odds(ear: Option<&Ear>, line: &Line, voice: &[f32], little: &[f32], song: &[f32], stop: &AtomicBool) -> Vec<f32> {
    let clues = ear.map(|e| clues(e, line, voice, little, song, stop)).filter(|c| !c.is_empty());
    let Some(clues) = clues else { return vec![0.0; line.pitch.len()] };
    clues.iter().map(|c| c.map_or(0.0, weigh)).collect()
}

fn weigh(clues: Clues) -> f32 {
    (clues.iter().zip(WEIGHTS).map(|(c, w)| c * w).sum::<f32>() + OTHERWISE).clamp(-MOST, MOST)
}

/// Brings the height back up where it drops an octave beside the same note.  When the tone at the
/// lower height is not in `voice` at all, but only what would be its overtones, the network has
/// heard the root of a chord that sounds with the held note.
pub fn raise(line: &mut Line, voice: &[f32]) {
    const N: usize = 2048;
    /// how much weaker than its overtones such a tone is (dB); a sung one is hardly ever
    const ABSENT: f32 = -50.0;
    /// how long the note beside it is looked at, and how far from it that may be (s)
    const BESIDE: f64 = 0.17;
    let frames = |s: f64| (s / seconds(1, VOICE_RATE)) as usize;
    // the stretches in which the height moves only little by little
    let mut runs: Vec<Range<usize>> = vec![];
    let mut last = None;
    for (f, p) in line.pitch.iter().enumerate() {
        match (*p, last) {
            (Some(p), Some(q)) if f32::abs(p - q) < 1.0 => runs.last_mut().expect("begun by the frame before").end = f + 1,
            (Some(_), _) => runs.push(f..f + 1),
            _ => {}
        }
        last = *p;
    }
    runs.retain(|r| r.len() >= frames(0.05));
    let middle = |mut values: Vec<f32>| {
        let half = values.len() / 2;
        *values.select_nth_unstable_by(half, f32::total_cmp).1
    };
    let height = |r: Range<usize>| middle(line.pitch[r].iter().flatten().copied().collect());
    let mut fft = wave::Fft::new(N);
    let window = wave::hann(N);
    let (mut frame, mut bins) = (vec![0.0f32; N], vec![wave::C32::default(); N / 2 + 1]);
    let mut level = |f: usize, height: f32| {
        for (i, (v, w)) in frame.iter_mut().zip(&window).enumerate() {
            *v = (f * STEP + i).checked_sub(N / 2).and_then(|at| voice.get(at)).copied().unwrap_or(0.0) * w;
        }
        fft.forward(&mut frame, &mut bins);
        let first = 440.0 * 2f32.powf((height - 69.0) / 12.0) * N as f32 / VOICE_RATE as f32;
        let power = |h: f32| {
            let at = (first * h).round() as usize;
            bins[at.saturating_sub(1).min(N / 2)..=(at + 1).min(N / 2)].iter().map(|c| c.norm_sqr()).fold(1e-9, f32::max)
        };
        10.0 * (power(1.0) / power(2.0).max(power(4.0)).max(power(6.0))).log10()
    };
    let mut higher = vec![];
    for (i, r) in runs.iter().enumerate() {
        let low = height(r.clone());
        let same = |r: Range<usize>| (height(r) - low - 12.0).abs() < 1.2;
        let before = i > 0 && r.start - runs[i - 1].end < frames(BESIDE) && same(runs[i - 1].end.saturating_sub(frames(BESIDE)).max(runs[i - 1].start)..runs[i - 1].end);
        let after = runs.get(i + 1).is_some_and(|n| n.start - r.end < frames(BESIDE) && same(n.start..n.end.min(n.start + frames(BESIDE))));
        if (before || after) && middle(r.clone().map(|f| level(f, line.pitch[f].unwrap_or(low))).collect()) < ABSENT {
            higher.push(r.clone());
        }
    }
    for p in higher.into_iter().flatten() {
        line.pitch[p] = line.pitch[p].map(|h| h + 12.0);
    }
}

/// How clear the tone of `voice` is in each frame of its line: the part of its sound that lies at
/// the harmonics of its height (0 to 1).  Rap, shouts and drums have little of it.
pub fn tone(line: &Line, voice: &[f32]) -> Vec<f32> {
    const N: usize = 2048;
    /// how far from a harmonic still counts, in bins
    const WIDE: usize = 1;
    let mut fft = wave::Fft::new(N);
    let window = wave::hann(N);
    let bin = |hz: f32| hz * N as f32 / VOICE_RATE as f32;
    let (low, high) = (bin(86.0) as usize, bin(5000.0) as usize);
    let (mut frame, mut bins) = (vec![0.0f32; N], vec![wave::C32::default(); N / 2 + 1]);
    let power = |bins: &[wave::C32]| bins.iter().map(|c| c.norm_sqr()).sum::<f32>();
    (0..line.pitch.len())
        .map(|f| {
            let Some(height) = line.pitch[f].or(line.faint.get(f).copied().flatten()) else { return 0.0 };
            for (i, (v, w)) in frame.iter_mut().zip(&window).enumerate() {
                *v = (f * STEP + i).checked_sub(N / 2).and_then(|at| voice.get(at)).copied().unwrap_or(0.0) * w;
            }
            fft.forward(&mut frame, &mut bins);
            let first = bin(440.0 * 2f32.powf((height - 69.0) / 12.0));
            let (mut here, mut taken) = (0.0f32, 3);
            for harmonic in (1..=12).map(|h| (first * h as f32).round() as usize).take_while(|b| *b < high) {
                // (each bin once, where the harmonics are close)
                let from = (harmonic - WIDE).max(taken + 1);
                here += power(&bins[from.min(harmonic + WIDE + 1)..=harmonic + WIDE]);
                taken = harmonic + WIDE;
            }
            let all = power(&bins[low..high]);
            (here / (all + 1e-9)).min(1.0)
        })
        .collect()
}

/// Makes `Note::sure` how sure it is that a singer sings the note at this height: by how sure
/// the network is of it, how long it is, the `odds()` that it is the singer, and its `tone()`.
/// (What each counts is from 84 songs whose singer was also recorded alone.)
pub fn trust(notes: &mut [Note], line: &Line, odds: &[f32], tone: &[f32]) {
    let step = seconds(1, VOICE_RATE);
    // (without the listening network it is taken to be the singer)
    let unknown = odds.iter().all(|o| *o == 0.0);
    for n in notes {
        let frame = |at: f64| ((at / step).round() as usize).min(line.pitch.len());
        let mine = frame(n.start)..frame(n.end);
        let mean = |x: &[f32], of: &dyn Fn(usize) -> bool| {
            let (sum, all) = mine.clone().filter(|f| of(*f)).filter_map(|f| x.get(f)).fold((0.0, 0.0f32), |(s, n), x| (s + x, n + 1.0));
            sum / all.max(1.0)
        };
        let odd = if unknown { 4.0 } else { mean(odds, &|_| true) };
        let tone = mean(tone, &|f| line.pitch[f].is_some() || line.faint.get(f).is_some_and(Option::is_some));
        let x = 2.4 * n.sure + 0.083 * (n.length().clamp(0.05, 2.0) as f32).ln() + 0.523 * odd + 5.35 * tone - 3.87;
        n.sure = 1.0 / (1.0 + (-x).exp());
    }
}

/// What the odds of this song's voice lack against those of most singers: `begins` are the
/// seconds at which the lyrics' lines begin, where the singer must be heard (empty without
/// lyrics: then only a song with next to no singing lacks anything).
pub fn unlike(odds: &[f32], begins: &[f64]) -> f32 {
    // (most singers' odds at the beginnings of their lines are above this half of the time)
    const USUAL: f32 = 2.6;
    let step = seconds(1, VOICE_RATE);
    let heard = |o: &&f32| **o != 0.0;
    let mut here: Vec<f32> = if begins.is_empty() {
        let all: Vec<f32> = odds.iter().filter(heard).copied().collect();
        let sung = sings(odds, |_| 0.0).iter().zip(odds).filter(|(s, o)| **s && heard(o)).count();
        if sung * 7 > all.len() {
            return 0.0;
        }
        all
    } else {
        let ends = begins.iter().skip(1).copied().chain([f64::MAX]);
        begins.iter().zip(ends).flat_map(|(a, z)| odds.iter().take(((a + 2.0).min(z) / step) as usize).skip((a / step) as usize).filter(heard).copied()).collect()
    };
    if here.is_empty() {
        return 0.0;
    }
    let half = here.len() / 2;
    (USUAL - *here.select_nth_unstable_by(half, f32::total_cmp).1).max(0.0)
}

/// The stretches that are sung, for each frame: `odds()` with `more` added at each second
/// (what the lyrics say), without changing its mind for a single moment (Viterbi).
pub fn sings(odds: &[f32], more: impl Fn(f64) -> f32) -> Vec<bool> {
    let (mut no, mut yes) = (0.0f32, 0.0f32);
    let mut from = Vec::with_capacity(odds.len());
    for (f, o) in odds.iter().enumerate() {
        let own = if *o == 0.0 { 0.0 } else { (o + more(seconds(f, VOICE_RATE))) * EACH };
        from.push((yes - CHANGE > no, no - CHANGE > yes));
        (no, yes) = (no.max(yes - CHANGE), yes.max(no - CHANGE) + own);
    }
    let mut state = yes >= no;
    let mut out = vec![false; odds.len()];
    for f in (0..odds.len()).rev() {
        out[f] = state;
        if if state { from[f].1 } else { from[f].0 } {
            state = !state;
        }
    }
    out
}

/// Whether the singer is heard at each frame: the notes, and the consonants between them
/// (what is loud enough while they sing).
pub fn heard(line: &Line, sings: &[bool]) -> Vec<bool> {
    let mut notes: Vec<f32> = (0..sings.len()).filter(|f| sings[*f] && line.pitch[*f].is_some()).map(|f| line.level[f]).collect();
    if notes.is_empty() {
        return vec![false; sings.len()];
    }
    let loud = notes.len() * 9 / 10;
    let least = *notes.select_nth_unstable_by(loud, f32::total_cmp).1 - 22.0;
    (0..sings.len()).map(|f| sings[f] && (line.pitch[f].is_some() || line.level[f] > least)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(s: f64) -> usize {
        (s / seconds(1, VOICE_RATE)).round() as usize
    }

    #[test]
    fn a_tone_keeps_its_height_and_loudness_at_the_lower_rate() {
        let tone = |hz: f64, rate: u32| (0..rate as usize).map(|i| (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32).collect::<Vec<f32>>();
        let y = resample(&tone(1000.0, 44_100), 44_100, 16_000);
        assert_eq!(y.len(), 16_000);
        for (a, b) in y.iter().zip(tone(1000.0, 16_000)).skip(200).take(15_000) {
            assert!((a - b).abs() < 0.02, "{a} {b}");
        }
        // what the lower rate cannot hold is gone
        assert!(resample(&tone(10_000.0, 44_100), 44_100, 16_000)[200..15_000].iter().all(|v| v.abs() < 0.02));
    }

    #[test]
    fn the_loudness_is_that_of_a_voices_range() {
        let tone = |hz: f64| (0..22_050).map(|i| (std::f64::consts::TAU * hz * i as f64 / 22_050.0).sin() as f32).collect::<Vec<f32>>();
        let loud = |hz| db(energy(&tone(hz), 22_050, 256.0, 86)[40]);
        assert!((loud(700.0) + 3.0).abs() < 1.0, "{}", loud(700.0));
        assert!(loud(40.0) < -12.0, "{}", loud(40.0));
    }

    #[test]
    fn a_note_heard_an_octave_too_low_is_raised() {
        // sung at 220 Hz for a second and a half; from 0.5 to 1.0 the line has it an octave lower
        let voice = |low: f64| -> Vec<f32> {
            (0..2 * VOICE_RATE)
                .map(|i| {
                    let t = i as f64 / VOICE_RATE as f64;
                    let of = |hz: f64| (std::f64::consts::TAU * hz * t).sin();
                    let second = if (0.5..1.0).contains(&t) { low * of(110.0) } else { 0.0 };
                    if t < 1.5 { (0.2 * of(220.0) + 0.1 * of(440.0) + 0.05 * of(660.0) + second) as f32 } else { 0.0 }
                })
                .collect()
        };
        let heights = |voice: &[f32], line: &dyn Fn(f64) -> Option<f32>| {
            let mut l = Line { pitch: (0..frames(2.0)).map(|f| line(seconds(f, VOICE_RATE))).collect(), ..Default::default() };
            raise(&mut l, voice);
            [0.25, 0.75, 1.25].map(|t| l.pitch[frames(t)])
        };
        let line = |t: f64| (t < 1.5).then_some(if (0.5..1.0).contains(&t) { 45.0 } else { 57.0 });
        assert_eq!(heights(&voice(0.0), &line), [Some(57.0); 3]);
        // really sung there, be it softly
        assert_eq!(heights(&voice(0.02), &line), [Some(57.0), Some(45.0), Some(57.0)]);
        // without the same note right beside it nothing says which of the two it is
        let alone = |t: f64| (0.5..1.0).contains(&t).then_some(45.0);
        assert_eq!(heights(&voice(0.0), &alone), [None, Some(45.0), None]);
    }

    #[test]
    fn a_solo_is_not_sung_and_a_moments_doubt_changes_nothing() {
        // 4 s sung, 4 s of a guitar, 4 s sung with a third of a second that sounds like one
        let mut odds = vec![2.5f32; frames(12.0)];
        odds[frames(4.0)..frames(8.0)].fill(-2.5);
        odds[frames(10.0)..frames(10.33)].fill(-2.5);
        let s = sings(&odds, |_| 0.0);
        assert!(s[..frames(3.9)].iter().all(|s| *s) && s[frames(8.1)..].iter().all(|s| *s));
        assert!(!s[frames(4.1)..frames(7.9)].iter().any(|s| *s));
        // where the lyrics say that somebody sings, a small doubt is not enough
        assert!(!sings(&[-1.0; 400], |_| 0.0).iter().any(|s| *s));
        assert!(sings(&[-1.0; 400], |_| IN_A_LINE).iter().all(|s| *s));
        // nothing known (no network): everything counts, as before
        assert!(sings(&[0.0; 400], |_| 0.0).iter().all(|s| *s));
    }

    #[test]
    fn an_unusual_voice_is_known_by_the_lyrics() {
        // a synthetic voice (-3) sings two lines, a guitar (-6) plays between them
        let mut odds = vec![0.0f32; frames(20.0)];
        odds[frames(2.0)..frames(6.0)].fill(-3.0);
        odds[frames(7.0)..frames(12.0)].fill(-6.0);
        odds[frames(13.0)..frames(17.0)].fill(-3.0);
        let more = unlike(&odds, &[2.0, 13.0]);
        assert!((more - 5.6).abs() < 0.01, "{more}");
        let s = sings(&odds, |_| more);
        assert!(s[frames(3.0)] && !s[frames(9.0)] && s[frames(15.0)]);
        // without lyrics it is all there is to sing
        assert!(sings(&odds, |_| unlike(&odds, &[]))[frames(3.0)]);
        // a usual voice changes nothing, with lyrics or without, and neither does no network
        odds.iter_mut().filter(|o| **o == -3.0).for_each(|o| *o = 4.0);
        assert_eq!([unlike(&odds, &[2.0, 13.0]), unlike(&odds, &[])], [0.0, 0.0]);
        assert_eq!(unlike(&[0.0; 900], &[1.0]), 0.0);
    }

    #[test]
    fn a_sung_note_is_trusted_and_a_shout_is_not() {
        // one second sung, one second of a rough voice without a height of its own
        let mut noise = 7u32;
        let x: Vec<f32> = (0..2 * VOICE_RATE)
            .map(|i| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = i as f64 / VOICE_RATE as f64;
                let at = std::f64::consts::TAU * 220.0 * t;
                if t < 1.0 { (0.2 * at.sin() + 0.1 * (2.0 * at).sin() + 0.1 * (3.0 * at).sin()) as f32 } else { (noise >> 16) as f32 / 65536.0 - 0.5 }
            })
            .collect();
        let n = x.len() / STEP;
        let line = Line { pitch: vec![Some(57.0); n], faint: vec![], level: vec![-20.0; n], sure: vec![] };
        let tone = tone(&line, &x);
        assert!(tone[frames(0.5)] > 0.9 && tone[frames(1.5)] < 0.3, "{} {}", tone[frames(0.5)], tone[frames(1.5)]);
        let trusted = |sure: f32, odds: f32| {
            let mut notes = [(0.2, 0.7), (1.2, 1.7)].map(|(start, end)| Note { start, end, semitone: 57, sure });
            trust(&mut notes, &line, &vec![odds; n], &tone);
            notes.map(|n| n.sure)
        };
        let [sung, shout] = trusted(0.7, 4.0);
        assert!(sung > 0.95 && shout < 0.75, "{sung} {shout}");
        // less, where the network is not sure or an instrument is more likely; and no odds at
        // all are no reason to doubt
        assert!(trusted(0.2, 4.0)[0] < sung && trusted(0.7, -3.0)[0] < sung);
        assert_eq!(trusted(0.7, 0.0)[0], sung);
    }

    #[test]
    fn a_voice_and_a_guitar_have_different_odds() {
        // (the middle of what was measured in songs)
        assert!(weigh([-4.8, -3.2, -3.7, -7.1, -6.0]) > 3.0);
        assert!(weigh([-17.2, -13.4, -7.4, -5.0, -9.4]) < -1.0);
        // a solo as loud as the singer
        assert!(weigh([-5.0, -6.0, -9.0, -3.5, -9.0]) < 0.0, "{}", weigh([-5.0, -6.0, -9.0, -3.5, -9.0]));
    }
}
