//! How high a voice is, heard by a network: SwiftF0 (Lars Nieradzik, MIT licence), 22,000
//! weights that read the height of a voice also where YIN (`pitch.rs`) finds no single one: in
//! a chorus of several voices, or with a guitar still in it.  data/heights.bin holds its bands
//! and weights (prepare.py).

use std::sync::atomic::{AtomicBool, Ordering};

use realfft::RealFftPlanner;

use crate::pitch::{self, semitone, Line};
use crate::separate::VOICE_RATE;
use crate::singer;

/// The network hears mono sound at this rate, and gives a height for each `HOP` samples.
pub const RATE: u32 = 16_000;
const HOP: usize = 256;
const MAGIC: &[u8] = b"UMPKHGT1";
/// The three spectra it looks at, in samples, and their bands.
const SPECTRA: [usize; 3] = [1024, 2048, 512];
const BANDS: usize = 128;
/// The numbers it keeps for each band of each moment, and the bands the heights are read from.
const DEEP: usize = 12;
const READ: usize = 96;
/// The heights it knows: `STEPS` between these, evenly spaced in semitones.
const STEPS: usize = 95;
const LOWEST: f32 = 46.875;
const HIGHEST: f32 = 2093.75;
/// The heights a singer can have, in Hz (as in `pitch.rs`).
const SUNG: std::ops::RangeInclusive<f32> = 64.0..=1102.0;
/// How sure it must be that there is a height.  (84 excerpts and 28 songs: at 0.3 it reads
/// what is sung as rightly as YIN did, and a quarter more of it.)
const SURE: f32 = 0.3;
/// ... and that there may be one, in a line that has next to none otherwise.
const FAINT: f32 = 0.1;
/// The line goes on through what sounds for a moment beside the voice (wind chimes, a guitar):
/// from one moment to the next it may move by `FREE` semitones, and each semitone more costs
/// `LEAP`, up to `FAR`; what another height is less likely counts up to `WRONG`.  (84 excerpts:
/// right 83.1 % of the time without it and 84.3 % with it, with a quarter of the leaps.)
const FREE: f32 = 1.1;
const LEAP: f32 = 8.0;
const FAR: f32 = 40.0;
const WRONG: f32 = 12.0;
/// ... and in the microphone, where a height that nobody sings (the song from the speakers) is
/// drawn, and none of it can be weighed against the whole song.
const SURE_NOW: f32 = 0.4;
/// How much of what it takes for heights another one needs to be a second voice (0 to 1).
/// (Where the singers of 28 songs are several at once, a microphone that keeps only one of
/// them has another than the melody half of the time.)
const TWO: f32 = 0.3;
/// The moments worked out together, and those before and after them that they depend on.
const PIECE: usize = 256;
const AROUND: usize = 11;

/// A convolution: `tall` bands by `wide` moments, with `apart` bands between two of its rows.
struct Conv {
    tall: usize,
    wide: usize,
    apart: usize,
    inputs: usize,
    outputs: usize,
    /// (rows × moments × inputs) by outputs
    weights: Vec<f32>,
    bias: Vec<f32>,
}

/// (tall, wide, apart, inputs, outputs) of each, in the order of the file.
const LAYERS: [(usize, usize, usize, usize, usize); 18] = [
    (3, 3, 1, 3, DEEP),
    (7, 3, 1, DEEP, DEEP),
    (7, 3, 1, DEEP, DEEP),
    (7, 1, 17, DEEP, DEEP),
    (7, 1, 17, DEEP, DEEP),
    (5, 1, 27, DEEP, DEEP),
    (5, 1, 27, DEEP, DEEP),
    (3, 1, 40, DEEP, DEEP),
    (3, 1, 40, DEEP, DEEP),
    (3, 1, 48, DEEP, DEEP),
    (3, 1, 48, DEEP, DEEP),
    (7, 3, 2, DEEP, DEEP),
    (7, 3, 2, DEEP, DEEP),
    // the heights
    (3, 3, 1, DEEP, 4),
    (5, 1, 1, 4, 4),
    (1, 1, 1, 4, 1),
    // whether there is one
    (1, 3, 1, 5, 16),
    (1, 1, 1, 16, 1),
];

/// What the network makes of some moments: `bands` × `deep` numbers for each.
struct Sheet {
    bands: usize,
    deep: usize,
    x: Vec<f32>,
}

impl Sheet {
    fn moment(&self, t: usize) -> &[f32] {
        &self.x[t * self.bands * self.deep..][..self.bands * self.deep]
    }

    fn relu(mut self) -> Sheet {
        self.x.iter_mut().for_each(|v| *v = v.max(0.0));
        self
    }
}

impl Conv {
    /// `bands` are left of `x`'s: fewer where the convolution takes no rows from beyond the last.
    fn run(&self, x: &Sheet, bands: usize) -> Sheet {
        let moments = x.x.len() / (x.bands * x.deep);
        let row = self.tall * self.wide * self.inputs;
        let before = self.tall / 2 * self.apart;
        // what each place takes together, side by side, then all places of a moment at once
        let mut taken = vec![0.0f32; bands * row];
        let mut out = vec![0.0f32; moments * bands * self.outputs];
        assert!(self.weights.len() == row * self.outputs && self.inputs == x.deep);
        for (t, out) in out.chunks_exact_mut(bands * self.outputs).enumerate() {
            taken.fill(0.0);
            for j in 0..self.wide {
                let Some(from) = (t + j).checked_sub(self.wide / 2).filter(|f| *f < moments) else { continue };
                let from = x.moment(from);
                for (b, taken) in taken.chunks_exact_mut(row).enumerate() {
                    for i in 0..self.tall {
                        if let Some(at) = (b + i * self.apart).checked_sub(before).filter(|a| *a < x.bands) {
                            taken[(i * self.wide + j) * self.inputs..][..self.inputs].copy_from_slice(&from[at * self.inputs..][..self.inputs]);
                        }
                    }
                }
            }
            for out in out.chunks_exact_mut(self.outputs) {
                out.copy_from_slice(&self.bias);
            }
            // out += taken × weights: (bands × row) by (row × outputs); the slices have these sizes
            unsafe {
                matrixmultiply::sgemm(
                    bands,
                    row,
                    self.outputs,
                    1.0,
                    taken.as_ptr(),
                    row as isize,
                    1,
                    self.weights.as_ptr(),
                    self.outputs as isize,
                    1,
                    1.0,
                    out.as_mut_ptr(),
                    self.outputs as isize,
                    1,
                );
            }
        }
        Sheet { bands, deep: self.outputs, x: out }
    }
}

/// A voice at each `HOP` samples.
pub type Track = Vec<Moment>;

#[derive(Clone, Copy, Debug)]
pub struct Moment {
    /// its height, as a semitone
    pub height: f32,
    /// how sure it is that there is one (0 to 1)
    pub sure: f32,
    /// ... and that it is this one, in whichever octave, and not another (0 to 1)
    pub clear: f32,
    /// the height of a second voice beside it
    pub other: Option<f32>,
}

pub struct Heights {
    /// for each spectrum and band: the first bin and the weights from there
    bands: Vec<Vec<(usize, Vec<f32>)>>,
    layers: Vec<Conv>,
}

impl Heights {
    pub fn read(data: &[u8]) -> Option<Heights> {
        let mut data = data.strip_prefix(MAGIC)?;
        let mut take = |n: usize| {
            let (a, b) = data.split_at_checked(n)?;
            data = b;
            Some(a)
        };
        let floats = |b: &[u8]| b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<f32>>();
        let mut bands = vec![];
        for size in SPECTRA {
            let mut of = vec![];
            for _ in 0..BANDS {
                let h = take(4)?;
                let (start, n) = (u16::from_le_bytes([h[0], h[1]]) as usize, u16::from_le_bytes([h[2], h[3]]) as usize);
                if start + n > size / 2 + 1 {
                    return None;
                }
                of.push((start, floats(take(4 * n)?)));
            }
            bands.push(of);
        }
        let mut layers = vec![];
        for (tall, wide, apart, inputs, outputs) in LAYERS {
            let n = tall * wide * inputs;
            // (the file has them by output, input, row and moment)
            let theirs = floats(take(4 * n * outputs)?);
            let mut weights = vec![0.0; n * outputs];
            for (at, w) in theirs.into_iter().enumerate() {
                let (output, input, place) = (at / n, at % n / (tall * wide), at % (tall * wide));
                weights[(place * inputs + input) * outputs + output] = w;
            }
            layers.push(Conv { tall, wide, apart, inputs, outputs, weights, bias: floats(take(4 * outputs)?) });
        }
        data.is_empty().then_some(Heights { bands, layers })
    }

    /// The three spectra of the moments `from..to` of `x`, as logarithms of their bands.
    fn spectra(&self, x: &[f32], from: usize, to: usize) -> Sheet {
        let mut out = vec![0.0f32; (to - from) * BANDS * SPECTRA.len()];
        let mut planner = RealFftPlanner::<f32>::new();
        for (s, (size, bands)) in SPECTRA.into_iter().zip(&self.bands).enumerate() {
            let fft = planner.plan_fft_forward(size);
            let window: Vec<f32> = (0..size).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / size as f64).cos()) as f32).collect();
            let (mut input, mut bins, mut scratch) = (fft.make_input_vec(), fft.make_output_vec(), fft.make_scratch_vec());
            for t in from..to {
                for (i, (v, w)) in input.iter_mut().zip(&window).enumerate() {
                    *v = (t * HOP + i).checked_sub(size / 2).and_then(|i| x.get(i)).copied().unwrap_or(0.0) * w;
                }
                let _ = fft.process_with_scratch(&mut input, &mut bins, &mut scratch);
                let row = &mut out[(t - from) * BANDS * SPECTRA.len()..];
                for (b, (start, weights)) in bands.iter().enumerate() {
                    let sum: f32 = weights.iter().zip(&bins[*start..]).map(|(w, z)| w * z.norm()).sum();
                    row[b * SPECTRA.len() + s] = (sum + 1e-8).ln();
                }
            }
        }
        Sheet { bands: BANDS, deep: SPECTRA.len(), x: out }
    }

    /// For each of some moments, how likely each height is and that there is one at all (both
    /// before they are made odds).
    fn hear(&self, x: Sheet) -> Vec<(Vec<f32>, f32)> {
        let moments = x.x.len() / (BANDS * SPECTRA.len());
        let loud: Vec<f32> = (0..moments).map(|t| x.moment(t).iter().sum::<f32>() / x.moment(t).len() as f32).collect();
        let l = &self.layers;
        let mut x = l[0].run(&x, BANDS).relu();
        for pair in l[1..13].chunks_exact(2) {
            let mut y = pair[1].run(&pair[0].run(&x, BANDS).relu(), BANDS);
            y.x.iter_mut().zip(&x.x).for_each(|(y, x)| *y += x);
            x = y.relu();
        }
        let low = Sheet { bands: READ, deep: DEEP, x: (0..moments).flat_map(|t| &x.moment(t)[..READ * DEEP]).copied().collect() };
        let x = l[13].run(&low, STEPS).relu();
        let heights = l[15].run(&x, STEPS);
        // the most of each number over all heights, and how loud the moment is
        let y = l[14].run(&x, STEPS);
        let most = (0..moments).flat_map(|t| {
            let y = y.moment(t);
            (0..4).map(move |d| y.iter().skip(d).step_by(4).copied().fold(f32::MIN, f32::max)).chain([loud[t]])
        });
        let any = l[17].run(&l[16].run(&Sheet { bands: 1, deep: 5, x: most.collect() }, 1).relu(), 1);
        (0..moments).map(|t| (heights.moment(t).to_vec(), any.x[t])).collect()
    }

    /// The heights of the voice in `x` (at `RATE`), as semitones; empty when stopped.
    pub fn track(&self, x: &[f32], stop: &AtomicBool) -> Track {
        moments(&self.hear_all(x, stop))
    }

    /// The heights at some places of a voice that still goes on (`x`, its last sound, at
    /// `VOICE_RATE`).  They need 0.18 s of it before them and 0.04 s after them.
    /// ... Each with the height of a second voice, where there is one.
    pub fn now(&self, x: &[f32], places: impl Iterator<Item = usize>) -> Vec<Option<(f32, Option<f32>)>> {
        let x = singer::small_voice(x);
        // (the first moment whose spectra have all their sound)
        let first = SPECTRA[1] / 2 / HOP;
        let heard = self.hear(self.spectra(&x, first, (x.len() / HOP + 1).max(first)));
        let track = moments(&heard.into_iter().map(|(likely, any)| (likely, odds(any))).collect::<Vec<_>>());
        let heard = |at: f64| Some((between(&track, at, SURE_NOW)?, track.get(at.round() as usize).and_then(|m| m.other)));
        places.map(|p| heard(p as f64 / VOICE_RATE as f64 * RATE as f64 / HOP as f64 - first as f64)).collect()
    }

    /// For each moment of `x` how likely each height is, and how sure it is (0 to 1) that there
    /// is one; empty when stopped.
    fn hear_all(&self, x: &[f32], stop: &AtomicBool) -> Vec<(Vec<f32>, f32)> {
        let moments = x.len() / HOP;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 6);
        let mut out: Vec<(Vec<f32>, f32)> = vec![(vec![], 0.0); moments];
        let pieces = std::sync::Mutex::new(out.chunks_mut(PIECE).enumerate().collect::<Vec<_>>());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let Some((i, piece)) = pieces.lock().ok().and_then(|mut p| p.pop()) else { return };
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let (from, to) = (i * PIECE, i * PIECE + piece.len());
                    let first = from.saturating_sub(AROUND);
                    let heard = self.hear(self.spectra(x, first, (to + AROUND).min(moments)));
                    for (p, (heights, any)) in piece.iter_mut().zip(heard.into_iter().skip(from - first)) {
                        *p = (heights, odds(any));
                    }
                });
            }
        });
        if stop.load(Ordering::Relaxed) {
            return vec![];
        }
        out
    }
}

fn odds(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The voice in what the network heard.
fn moments(heard: &[(Vec<f32>, f32)]) -> Track {
    path(heard).into_iter().zip(heard).map(|(step, (likely, sure))| Moment { height: height(likely, step), sure: *sure, clear: clear(likely, step), other: other(likely, step) }).collect()
}

/// The height at a place between two moments, where it is more than `least` sure that there is one.
fn between(track: &Track, at: f64, least: f32) -> Option<f32> {
    let part = at.fract() as f32;
    let of = |i: usize| track.get(i).filter(|t| t.sure > least).map(|t| t.height);
    match (of(at as usize), of(at as usize + 1)) {
        (Some(a), Some(b)) if (a - b).abs() < 1.0 => Some(a + (b - a) * part),
        (a, b) => if part < 0.5 { a } else { b },
    }
}

/// The line of `voice` (at `VOICE_RATE`) with the heights of its `track()`.
pub fn line(voice: &[f32], track: &Track) -> Line {
    let level = pitch::levels(voice);
    let quiet = pitch::quiet(&level);
    let moment = |f: usize| pitch::seconds(f, VOICE_RATE) * RATE as f64 / HOP as f64;
    let heard = |least: f32| -> Vec<Option<f32>> {
        level.iter().enumerate().map(|(f, l)| between(track, moment(f), least).filter(|_| *l >= quiet)).collect()
    };
    let (pitch, faint) = (heard(SURE), heard(FAINT));
    let sure = (0..level.len()).map(|f| track.get(moment(f).round() as usize).map_or(0.0, |t| t.sure * t.clear)).collect();
    Line { pitch, faint, level, sure }
}

/// The height of a step, in Hz.
fn hz(step: usize) -> f32 {
    LOWEST * (HIGHEST / LOWEST).powf(step as f32 / (STEPS - 1) as f32)
}

/// The steps that the line goes through: the likeliest way through all moments, where a leap has
/// to be worth it (Viterbi).  Each moment has how likely each step is, and how sure it is that
/// there is a height.
fn path(heard: &[(Vec<f32>, f32)]) -> Vec<usize> {
    let sung: Vec<usize> = (0..STEPS).filter(|s| SUNG.contains(&hz(*s))).collect();
    let (low, count) = (sung[0], sung.len());
    let apart = semitone(hz(1)) - semitone(hz(0));
    let cost: Vec<f32> = (0..count).map(|d| ((d as f32 * apart - FREE).max(0.0) * LEAP).min(FAR)).collect();
    let mut from = vec![0u8; heard.len() * count];
    let (mut before, mut now) = (vec![0.0f32; count], vec![0.0f32; count]);
    for ((likely, sure), from) in heard.iter().zip(from.chunks_exact_mut(count)) {
        let likely = &likely[low..low + count];
        let most = likely.iter().copied().fold(f32::MIN, f32::max);
        let counts = (sure / SURE).min(1.0);
        for (s, (now, from)) in now.iter_mut().zip(from).enumerate() {
            let mut best = (f32::MIN, 0);
            for (b, v) in before.iter().enumerate() {
                let v = v - cost[b.abs_diff(s)];
                if v > best.0 {
                    best = (v, b);
                }
            }
            *now = best.0 + (likely[s] - most).max(-WRONG) * counts;
            *from = best.1 as u8;
        }
        let top = now.iter().copied().fold(f32::MIN, f32::max);
        now.iter_mut().for_each(|v| *v -= top);
        std::mem::swap(&mut before, &mut now);
    }
    let mut at = (0..count).max_by(|a, b| before[*a].total_cmp(&before[*b])).unwrap_or(0);
    let mut steps = vec![0; heard.len()];
    for (step, from) in steps.iter_mut().zip(from.chunks_exact(count)).rev() {
        *step = low + at;
        at = from[at] as usize;
    }
    steps
}

/// How sure it is that a moment has the height of this step, in whichever octave, and not
/// another (0 to 1): the likeliest there against the likeliest elsewhere.
fn clear(likely: &[f32], step: usize) -> f32 {
    let (mut here, mut elsewhere) = (f32::MIN, f32::MIN);
    for (other, l) in likely.iter().enumerate() {
        let apart = (semitone(hz(other)) - semitone(hz(step))).rem_euclid(12.0);
        let most = if apart.min(12.0 - apart) < 1.0 { &mut here } else { &mut elsewhere };
        *most = most.max(*l);
    }
    odds(here - elsewhere)
}

/// The height of a second voice in a moment whose first one has the height of this step: the
/// likeliest that is another note, where enough speaks for it.
fn other(likely: &[f32], step: usize) -> Option<f32> {
    let apart = |a: usize, b: usize| {
        let d = (semitone(hz(a)) - semitone(hz(b))).rem_euclid(12.0);
        d.min(12.0 - d)
    };
    let second = (0..likely.len()).filter(|s| SUNG.contains(&hz(*s)) && apart(*s, step) > 1.5).max_by(|a, b| likely[*a].total_cmp(&likely[*b]))?;
    let most = likely.iter().copied().fold(f32::MIN, f32::max);
    let (mut here, mut all) = (0.0, 0.0);
    for (s, l) in likely.iter().enumerate() {
        let l = (l - most).exp();
        all += l;
        here += if apart(s, second) < 1.0 { l } else { 0.0 };
    }
    (here > TWO * all).then(|| height(likely, second))
}

/// The height at a step of a moment: between the steps, by how likely those next to it are.
fn height(likely: &[f32], step: usize) -> f32 {
    let (mut sum, mut all) = (0.0, 0.0);
    for near in step.saturating_sub(1)..(step + 2).min(STEPS) {
        let w = (likely[near] - likely[step]).exp();
        sum += w * semitone(hz(near));
        all += w;
    }
    sum / all
}

#[cfg(all(test, karaoke_data))]
mod tests {
    use super::*;
    use crate::pitch::tests::sing;
    use crate::singer::small_voice;

    fn network() -> Heights {
        Heights::read(crate::HEIGHTS).expect("the pitch network")
    }

    /// Against the network as its author runs it (ONNX), on a second of one trembling voice, a
    /// second of three voices at once and a second of next to nothing.
    #[test]
    fn it_hears_what_the_original_hears() {
        let tau = std::f64::consts::TAU;
        let voice = |note: f64, t: f64, trembling: f64| -> f64 {
            let at = 440.0 * 2f64.powf((note - 69.0) / 12.0) * t + 0.6 * (tau * trembling * t).sin();
            [(1.0, 0.5), (2.0, 1.0), (3.0, 0.6), (4.0, 0.3), (5.0, 0.2)].iter().map(|(h, a)| a * (tau * h * at).sin()).sum()
        };
        let mut noise = 777u64;
        let x: Vec<f32> = (0..3 * RATE)
            .map(|i| {
                noise = (noise * 1_103_515_245 + 12_345) % (1 << 31);
                let t = i as f64 / RATE as f64;
                let sung = match t {
                    t if t < 1.0 => voice(57.0, t, 5.0),
                    t if t < 2.0 => voice(60.0, t, 5.0) + voice(64.0, t, 4.3) + voice(67.0, t, 5.7),
                    _ => 0.0,
                };
                (sung * 0.06 + 0.004 * (noise as f64 / (1u64 << 31) as f64 - 0.5)) as f32
            })
            .collect();
        // (of three voices at once it takes the likeliest at each moment, `track()` stays with one)
        let likeliest = |likely: &[f32]| (0..STEPS).max_by(|a, b| likely[*a].total_cmp(&likely[*b])).unwrap();
        let heard = network().hear_all(&x, &AtomicBool::new(false));
        let track: Vec<(f32, f32)> = heard.iter().map(|(likely, sure)| (height(likely, likeliest(likely)), *sure)).collect();
        assert_eq!(track.len(), 187);
        for (at, height, sure) in [(20, 55.785, 0.931), (40, 57.519, 0.9023), (55, 55.748, 0.9509), (75, 64.423, 0.6767), (90, 64.282, 0.7976), (115, 64.756, 0.6631)] {
            assert!((track[at].0 - height).abs() < 0.02 && (track[at].1 - sure).abs() < 0.005, "{at}: {:?} for {height} {sure}", track[at]);
        }
        // (the sudden end of the sound is a click)
        assert!(track[130..180].iter().all(|t| t.1 < FAINT), "{:?}", &track[130..180]);
        assert!(network().track(&x, &AtomicBool::new(true)).is_empty());
    }

    /// A held voice with a chime over it for a moment, then a leap that stays.
    #[test]
    fn the_line_stays_with_the_voice() {
        let step = |note: f32| (0..STEPS).min_by(|a, b| (semitone(hz(*a)) - note).abs().total_cmp(&(semitone(hz(*b)) - note).abs())).unwrap();
        let (held, chime, next) = (step(69.0), step(82.0), step(76.0));
        let moment = |voice: usize, over: Option<usize>| {
            let mut likely = vec![-15.0f32; STEPS];
            likely[voice] = 0.0;
            if let Some(over) = over {
                likely[over] = 3.0;
            }
            (likely, 0.9)
        };
        let heard: Vec<_> = (0..100).map(|t| moment(if t < 60 { held } else { next }, (30..36).contains(&t).then_some(chime))).collect();
        let steps = path(&heard);
        assert!(steps[..60].iter().all(|s| *s == held) && steps[60..].iter().all(|s| *s == next), "{steps:?}");
        assert!(path(&[]).is_empty());
    }

    #[test]
    fn a_second_voice_is_heard_beside_the_first() {
        let step = |note: f32| (0..STEPS).min_by(|a, b| (semitone(hz(*a)) - note).abs().total_cmp(&(semitone(hz(*b)) - note).abs())).unwrap();
        let both = |second: Option<(f32, f32)>| {
            let mut likely = vec![-15.0f32; STEPS];
            likely[step(60.0)] = 0.0;
            if let Some((note, much)) = second {
                likely[step(note)] = much;
            }
            other(&likely, step(60.0))
        };
        assert!(both(Some((64.0, -0.2))).is_some_and(|p| (p - 64.0).abs() < 0.3));
        // not where little speaks for it, nor for an octave or a trembling of the first
        for nothing in [None, Some((64.0, -2.0)), Some((72.0, -0.1)), Some((61.0, -0.1))] {
            assert_eq!(both(nothing), None, "{nothing:?}");
        }
    }

    #[test]
    fn a_tune_is_read_where_it_is_sung() {
        let tune = |t: f64| match t {
            t if t < 0.5 => None,
            t if t < 1.2 => Some(57.0),
            t if t < 1.9 => Some(50.4),
            t if t < 2.6 => Some(69.0),
            _ => None,
        };
        let x = sing(VOICE_RATE, 3.2, tune);
        // (longer than one piece: the pieces fit together)
        let long = [x.clone(), x.clone(), x].concat();
        let l = line(&long, &network().track(&small_voice(&long), &AtomicBool::new(false)));
        assert_eq!((l.pitch.len(), l.faint.len()), (l.level.len(), l.level.len()));
        for (f, p) in l.pitch.iter().enumerate() {
            let t = pitch::seconds(f, VOICE_RATE) % 3.2;
            if [0.0, 0.5, 1.2, 1.9, 2.6, 3.2].iter().any(|e| (t - e).abs() < 0.08) {
                continue;
            }
            match (p, tune(t)) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 0.35, "{t}: {a} not {b}"),
                (None, None) => {}
                other => panic!("{t}: {other:?}"),
            }
        }
    }

    #[test]
    fn damaged_data_is_refused() {
        let data = crate::HEIGHTS;
        assert!(Heights::read(&data[..data.len() - 1]).is_none() && Heights::read(&data[1..]).is_none());
        assert!(Heights::read(&[data, &[0]].concat()).is_none() && Heights::read(&[]).is_none());
    }
}
