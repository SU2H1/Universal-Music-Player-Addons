//! The height of a voice: YIN's cumulative mean normalised difference, worked out with a
//! Fourier transform, for the song's own voice (`track()`, which looks at the whole song) and
//! for the microphone (`Live`, which hears one piece after the other).

use crate::heights::Heights;
use crate::wave::{Fft, C32};

/// The samples between two pitches: 11.6 ms at 22,050 Hz.
pub const STEP: usize = 256;
/// The sound compared with itself, and the longest and shortest period (64 to 1,102 Hz).
const WINDOW: usize = 1024;
const LONGEST: usize = 344;
const SHORTEST: usize = 20;
/// The samples one pitch needs.
pub const FRAME: usize = WINDOW + LONGEST + 8;
const MOST: usize = 6;

pub fn seconds(frame: usize, rate: u32) -> f64 {
    (frame * STEP) as f64 / rate as f64
}

/// A frequency as a number of semitones (69 = 440 Hz).
pub fn semitone(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

#[derive(Clone, Copy, Debug)]
struct Guess {
    semitone: f32,
    /// 0: repeats itself exactly, 1: not at all
    rough: f32,
}

/// One frame's pitches.
pub struct Yin {
    fft: Fft,
    rate: f32,
    a: Vec<f32>,
    b: Vec<f32>,
    fa: Vec<C32>,
    fb: Vec<C32>,
    d: Vec<f32>,
}

impl Yin {
    pub fn new(rate: u32) -> Yin {
        let fft = Fft::new(2048);
        let bins = fft.bins();
        Yin { fft, rate: rate as f32, a: vec![0.0; 2048], b: vec![0.0; 2048], fa: vec![C32::default(); bins], fb: vec![C32::default(); bins], d: vec![0.0; LONGEST + 2] }
    }

    /// The likely pitches of `x` (`FRAME` samples), the most regular first.
    fn guesses(&mut self, x: &[f32]) -> Vec<Guess> {
        // d(τ) = Σ (x[i] − x[i + τ])² over WINDOW = energy(0) + energy(τ) − 2 × correlation(τ)
        self.a.fill(0.0);
        self.b.fill(0.0);
        self.a[..WINDOW].copy_from_slice(&x[..WINDOW]);
        self.b[..FRAME].copy_from_slice(&x[..FRAME]);
        self.fft.forward(&mut self.a, &mut self.fa);
        self.fft.forward(&mut self.b, &mut self.fb);
        for (a, b) in self.fa.iter_mut().zip(&self.fb) {
            *a = a.conj() * b;
        }
        self.fft.inverse(&mut self.fa, &mut self.a);
        let first: f32 = x[..WINDOW].iter().map(|v| v * v).sum();
        if first < 1e-7 {
            return vec![];
        }
        let (mut energy, mut sum) = (first, 0.0f32);
        self.d[0] = 1.0;
        for t in 1..self.d.len() {
            energy += x[t + WINDOW - 1].powi(2) - x[t - 1].powi(2);
            let d = (first + energy - 2.0 * self.a[t] / 2048.0).max(0.0);
            sum += d;
            self.d[t] = if sum > 0.0 { d * t as f32 / sum } else { 1.0 };
        }
        let d = &self.d;
        let mut out: Vec<Guess> = vec![];
        for t in SHORTEST..=LONGEST {
            let (l, m, r) = (d[t - 1], d[t], d[t + 1]);
            if m < 0.7 && m <= l && m < r {
                let bend = l - 2.0 * m + r;
                let off = if bend > 1e-9 { (0.5 * (l - r) / bend).clamp(-0.5, 0.5) } else { 0.0 };
                out.push(Guess { semitone: semitone(self.rate / (t as f32 + off)), rough: (m - 0.25 * (l - r) * off).max(0.0) });
            }
        }
        out.sort_by(|a, b| a.rough.total_cmp(&b.rough));
        // a multiple of the period repeats as well as the period: the shortest that is nearly as good comes first
        if let Some(best) = out.first().map(|g| g.rough) {
            if let Some(i) = (0..out.len()).filter(|i| out[*i].rough < best + 0.06).max_by(|a, b| out[*a].semitone.total_cmp(&out[*b].semitone)) {
                let g = out.remove(i);
                out.insert(0, g);
            }
        }
        out.truncate(MOST);
        out
    }
}

/// How loud `x` is, in dB below full scale.
pub fn level(x: &[f32]) -> f32 {
    let e = x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32;
    10.0 * (e + 1e-12).log10()
}

/// A voice's line: a pitch for each `STEP` (None: silent, or no pitch) and how loud it is.
#[derive(Clone, Debug, Default)]
pub struct Line {
    pub pitch: Vec<Option<f32>>,
    /// the pitches and, where there is none, what may be one (of a voice that hardly has any)
    pub faint: Vec<Option<f32>>,
    pub level: Vec<f32>,
    /// how sure each height is (0 to 1; empty: not known)
    pub sure: Vec<f32>,
}

/// How loud `x` is at each `STEP`.
pub fn levels(x: &[f32]) -> Vec<f32> {
    (0..x.len() / STEP).map(|f| level(&x[(f * STEP).saturating_sub(STEP)..((f + 1) * STEP).min(x.len())])).collect()
}

/// Below this a voice is silent.
pub fn quiet(levels: &[f32]) -> f32 {
    let mut heard: Vec<f32> = levels.iter().copied().filter(|l| *l > -70.0).collect();
    heard.sort_by(f32::total_cmp);
    let loud = heard.get(heard.len() * 9 / 10).copied().unwrap_or(0.0);
    (loud - 28.0).max(-62.0)
}

/// The line of a whole recording: of each frame's likely pitches the ones that make the
/// smoothest way through (Viterbi).  (`heights.rs` hears more; this needs no data.)
pub fn track(x: &[f32], rate: u32) -> Line {
    let frames = x.len() / STEP;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 6);
    let share = frames.div_ceil(threads).max(1);
    let mut all: Vec<Vec<Guess>> = Vec::with_capacity(frames);
    std::thread::scope(|s| {
        let parts: Vec<_> = (0..frames)
            .step_by(share)
            .map(|from| {
                s.spawn(move || {
                    let mut yin = Yin::new(rate);
                    let mut frame = vec![0.0f32; FRAME];
                    (from..(from + share).min(frames))
                        .map(|f| {
                            let start = (f * STEP) as isize - (FRAME / 2) as isize;
                            for (i, v) in frame.iter_mut().enumerate() {
                                let at = start + i as isize;
                                *v = if at >= 0 { x.get(at as usize).copied().unwrap_or(0.0) } else { 0.0 };
                            }
                            yin.guesses(&frame)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for p in parts {
            all.extend(p.join().unwrap_or_default());
        }
    });
    let levels = levels(x);
    let quiet = quiet(&levels);
    // the states of a frame: silent (0), then its guesses
    const SWITCH: f32 = 0.35;
    let mut cost: Vec<f32> = vec![0.0];
    let mut from: Vec<Vec<u8>> = Vec::with_capacity(all.len());
    for (f, (guesses, level)) in all.iter().zip(&levels).enumerate() {
        let before: &[Guess] = if f > 0 { &all[f - 1] } else { &[] };
        let silent = if *level < quiet { 0.0 } else { 0.28 };
        let voiced = if *level < quiet { 1.0 } else { 0.0 };
        let (mut now, mut back) = (Vec::with_capacity(guesses.len() + 1), Vec::with_capacity(guesses.len() + 1));
        for to in 0..=guesses.len() {
            let (mut best, mut way) = (f32::MAX, 0u8);
            for (i, c) in cost.iter().enumerate() {
                let step = match (i, to) {
                    (0, 0) => 0.0,
                    (0, _) | (_, 0) => SWITCH,
                    _ => {
                        let jump = (before[i - 1].semitone - guesses[to - 1].semitone).abs();
                        if jump < 1.0 {
                            jump * 0.05
                        } else {
                            (0.05 + (jump - 1.0) * 0.06).min(0.9)
                        }
                    }
                };
                if c + step < best {
                    (best, way) = (c + step, i as u8);
                }
            }
            let own = if to == 0 { silent } else { guesses[to - 1].rough + voiced + 0.02 * (to - 1) as f32 };
            now.push(best + own);
            back.push(way);
        }
        let least = now.iter().copied().fold(f32::MAX, f32::min);
        now.iter_mut().for_each(|c| *c -= least);
        cost = now;
        from.push(back);
    }
    let mut state = cost.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map(|a| a.0).unwrap_or(0);
    let mut pitch = vec![None; all.len()];
    for f in (0..all.len()).rev() {
        if state > 0 {
            pitch[f] = Some(all[f][state - 1].semitone);
        }
        state = from[f][state] as usize;
    }
    Line { faint: pitch.clone(), pitch, level: levels, sure: vec![] }
}

/// The microphone's line, some frames at a time.  YIN alone hears a clear voice in a quiet room;
/// of a breathy one, or with noise or the song from the speakers in it, it misses a quarter to a
/// half.  So the network says whether there is a voice and about how high, and YIN how high
/// exactly, trembling and all, where it hears the same.
pub struct Live {
    yin: Yin,
    heights: Option<&'static Heights>,
    /// the last sound: the next frame's middle is `BEFORE` samples into it
    kept: Vec<f32>,
    last: Option<f32>,
    /// the room without a voice, in dB
    floor: f32,
}

/// One frame of the microphone: its pitch, that of a second voice beside it, how loud it is, and how many samples ago its middle was.
#[derive(Clone, Copy, Debug)]
pub struct Heard {
    pub pitch: Option<f32>,
    pub other: Option<f32>,
    pub level: f32,
    pub ago: usize,
}

/// The samples that `Live` keeps before a frame's middle and waits for after it, and the frames it
/// works out together.
const BEFORE: usize = 16 * STEP;
const AFTER: usize = 900;
const TOGETHER: usize = 3;

impl Live {
    pub fn new(rate: u32, heights: Option<&'static Heights>) -> Live {
        Live { yin: Yin::new(rate), heights, kept: vec![0.0; BEFORE], last: None, floor: -60.0 }
    }

    /// More sound (`x` at the line's rate); the frames that are whole now.
    pub fn hear(&mut self, x: &[f32]) -> Vec<Heard> {
        self.kept.extend_from_slice(x);
        let mut out = vec![];
        let mut done = 0;
        while let Some(sound) = self.kept.get(done..done + BEFORE + (TOGETHER - 1) * STEP + AFTER) {
            let middles = (0..TOGETHER).map(|f| BEFORE + f * STEP);
            let heights = self.heights.map(|h| h.now(sound, middles.clone()));
            for (f, middle) in middles.enumerate() {
                let level = level(&sound[middle - STEP..middle + STEP]);
                // the floor falls at once and rises slowly (about 3 dB a second)
                self.floor = if level < self.floor { level } else { (self.floor + 0.035).min(level) }.clamp(-90.0, -45.0);
                let (pitch, other) = if level > (self.floor + 9.0).max(-58.0) {
                    let guesses = self.yin.guesses(&sound[middle - FRAME / 2..middle + FRAME / 2]);
                    match &heights {
                        Some(h) => (h[f].map(|h| exactly(h.0, &guesses)), h[f].and_then(|h| h.1)),
                        None => (alone(&guesses, self.last), None),
                    }
                } else {
                    (None, None)
                };
                self.last = pitch;
                out.push(Heard { pitch, other, level, ago: self.kept.len() - done - middle });
            }
            done += TOGETHER * STEP;
        }
        self.kept.drain(..done);
        out
    }
}

/// The height that the network heard, as exactly as YIN heard it.
fn exactly(height: f32, guesses: &[Guess]) -> f32 {
    let near = guesses.iter().filter(|g| g.rough < 0.3).map(|g| g.semitone).min_by(|a, b| (a - height).abs().total_cmp(&(b - height).abs()));
    near.filter(|n| (n - height).abs() < 1.0).unwrap_or(height)
}

/// The height by YIN alone, after the one of the frame before (`last`).
fn alone(guesses: &[Guess], last: Option<f32>) -> Option<f32> {
    // keep to the voice of the frame before where it is the clearer one (a height an octave or
    // two below repeats itself just as well, so it must be better)
    let first = guesses.first().filter(|g| g.rough < 0.22);
    let same = last.and_then(|n| guesses.iter().find(|g| (g.semitone - n).abs() < 1.5 && g.rough < 0.3));
    match (first, same) {
        (Some(f), Some(s)) if s.rough + 0.01 < f.rough => Some(s.semitone),
        (Some(f), _) => Some(f.semitone),
        (None, s) => s.map(|s| s.semitone),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A voice: harmonics of a pitch that `f` gives (semitones; None: silence) for each second.
    pub fn sing(rate: u32, seconds: f64, f: impl Fn(f64) -> Option<f32>) -> Vec<f32> {
        let mut phase = 0.0f64;
        let mut loud = 0.0f32;
        (0..(seconds * rate as f64) as usize)
            .map(|i| {
                let s = f(i as f64 / rate as f64);
                loud += (if s.is_some() { 1.0 } else { 0.0 } - loud) * 0.004;
                if let Some(s) = s {
                    phase += 440.0 * 2f64.powf((s as f64 - 69.0) / 12.0) / rate as f64;
                }
                let p = phase * std::f64::consts::TAU;
                let v: f64 = [(1.0, 0.5), (2.0, 1.0), (3.0, 0.6), (4.0, 0.3), (5.0, 0.2)].iter().map(|(h, a)| a * (p * h).sin()).sum();
                v as f32 * 0.12 * loud
            })
            .collect()
    }

    #[test]
    fn a_line_is_found_and_silence_is_silence() {
        let tune = |t: f64| match t {
            t if t < 0.5 => None,
            t if t < 1.0 => Some(57.0),
            t if t < 1.5 => Some(45.3),
            t if t < 2.0 => Some(69.0),
            _ => None,
        };
        let x = sing(22_050, 2.5, tune);
        let l = track(&x, 22_050);
        let mut live = Live::new(22_050, crate::heights());
        let mut heard = vec![];
        for (i, c) in x.chunks(441).enumerate() {
            heard.extend(live.hear(c).iter().map(|h| (((i * 441 + c.len() - h.ago) as f64) / 22_050.0, h.pitch)));
        }
        let mut n = 0;
        for f in 0..l.pitch.len() {
            let t = seconds(f, 22_050);
            if [0.5, 1.0, 1.5, 2.0].iter().any(|e| (t - e).abs() < 0.06) {
                continue;
            }
            match (l.pitch[f], tune(t)) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 0.15, "{t}: {a} not {b}"),
                (None, None) => {}
                other => panic!("{t}: {other:?}"),
            }
            n += 1;
        }
        assert!(n > 150);
        let wrong = heard.iter().filter(|(t, p)| ![0.5, 1.0, 1.5, 2.0].iter().any(|e| (t - e).abs() < 0.08) && match (p, tune(*t)) {
            (Some(a), Some(b)) => (a - b).abs() > 0.2,
            (None, None) => false,
            _ => true,
        });
        let wrong: Vec<_> = wrong.collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(heard.len() > 150);
    }

    /// A voice in a loud room: YIN alone loses most of it.
    #[cfg(karaoke_data)]
    #[test]
    fn the_microphone_hears_a_voice_in_noise() {
        let mut dice = 7u32;
        let mut noise = || {
            (dice, _) = dice.wrapping_mul(1_664_525).overflowing_add(1_013_904_223);
            dice as f32 / u32::MAX as f32 - 0.5
        };
        let x: Vec<f32> = sing(22_050, 3.0, |t| (0.5..2.5).contains(&t).then_some(if t < 1.5 { 57.0 } else { 62.0 })).into_iter().map(|v| v + noise() * 0.5).collect();
        let share = |heights: Option<&'static Heights>| {
            let mut live = Live::new(22_050, heights);
            let mut heard = vec![];
            for (i, c) in x.chunks(441).enumerate() {
                heard.extend(live.hear(c).iter().map(|h| (((i * 441 + c.len() - h.ago) as f64) / 22_050.0, h.pitch)));
            }
            let sung: Vec<_> = heard.iter().filter(|h| (0.6..1.4).contains(&h.0) || (1.6..2.4).contains(&h.0)).collect();
            let quiet = heard.iter().filter(|h| (0.05..0.4).contains(&h.0) && h.1.is_some()).count();
            assert!(sung.len() > 130 && quiet < 3, "{} {quiet}", sung.len());
            sung.iter().filter(|h| h.1.is_some_and(|p| (p - if h.0 < 1.5 { 57.0 } else { 62.0 }).abs() < 0.3)).count() as f32 / sung.len() as f32
        };
        let (alone, both) = (share(None), share(crate::heights()));
        assert!(alone < 0.6 && both > 0.95, "{alone} {both}");
    }
}
