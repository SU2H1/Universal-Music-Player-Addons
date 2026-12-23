//! How high a voice is, heard by a network: SwiftF0 (Lars Nieradzik, MIT licence), 22,000
//! weights that read the height of a voice also where YIN (`pitch.rs`) finds no single one: in
//! a chorus of several voices, or with a guitar still in it.  data/heights.bin holds its bands
//! and weights (prepare.py).

use std::sync::atomic::{AtomicBool, Ordering};

use realfft::RealFftPlanner;

use crate::pitch::{self, semitone, Line};
use crate::separate::VOICE_RATE;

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

/// The height of a voice at each `HOP` samples, and how sure it is that there is one (0 to 1).
pub type Track = Vec<(f32, f32)>;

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

    /// The heights of `x` (at `RATE`), as semitones; empty when stopped.
    pub fn track(&self, x: &[f32], stop: &AtomicBool) -> Track {
        let moments = x.len() / HOP;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 6);
        let mut out: Track = vec![(0.0, 0.0); moments];
        let pieces: std::sync::Mutex<Vec<(usize, &mut [(f32, f32)])>> = std::sync::Mutex::new(out.chunks_mut(PIECE).enumerate().collect());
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
                    for (p, (heights, any)) in piece.iter_mut().zip(&heard[from - first..]) {
                        *p = (height(heights), 1.0 / (1.0 + (-any).exp()));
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

/// The line of `voice` (at `VOICE_RATE`) with the heights of its `track()`.
pub fn line(voice: &[f32], track: &Track) -> Line {
    let level = pitch::levels(voice);
    let quiet = pitch::quiet(&level);
    let heard = |least: f32| -> Vec<Option<f32>> {
        let one = |(f, l): (usize, &f32)| {
            let at = pitch::seconds(f, VOICE_RATE) * RATE as f64 / HOP as f64;
            let part = at.fract() as f32;
            let of = |i: usize| track.get(i).filter(|t| t.1 > least).map(|t| t.0);
            match (of(at as usize), of(at as usize + 1)) {
                _ if *l < quiet => None,
                (Some(a), Some(b)) if (a - b).abs() < 1.0 => Some(a + (b - a) * part),
                (a, b) => if part < 0.5 { a } else { b },
            }
        };
        level.iter().enumerate().map(one).collect()
    };
    let (pitch, faint) = (heard(SURE), heard(FAINT));
    Line { pitch, faint, level }
}

/// The height among the likely ones of a moment: between the steps, by how likely those next to
/// the likeliest are.
fn height(likely: &[f32]) -> f32 {
    let hz = |step: usize| LOWEST * (HIGHEST / LOWEST).powf(step as f32 / (STEPS - 1) as f32);
    let sung: Vec<usize> = (0..STEPS).filter(|s| SUNG.contains(&hz(*s))).collect();
    let best = sung.into_iter().max_by(|a, b| likely[*a].total_cmp(&likely[*b])).unwrap_or(0);
    let near = best.saturating_sub(1)..(best + 2).min(STEPS);
    let (mut sum, mut all) = (0.0, 0.0);
    for step in near {
        let w = (likely[step] - likely[best]).exp();
        sum += w * semitone(hz(step));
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
        let track = network().track(&x, &AtomicBool::new(false));
        assert_eq!(track.len(), 187);
        for (at, height, sure) in [(20, 55.785, 0.931), (40, 57.519, 0.9023), (55, 55.748, 0.9509), (75, 64.423, 0.6767), (90, 64.282, 0.7976), (115, 64.756, 0.6631)] {
            assert!((track[at].0 - height).abs() < 0.02 && (track[at].1 - sure).abs() < 0.005, "{at}: {:?} for {height} {sure}", track[at]);
        }
        // (the sudden end of the sound is a click)
        assert!(track[130..180].iter().all(|t| t.1 < FAINT), "{:?}", &track[130..180]);
        assert!(network().track(&x, &AtomicBool::new(true)).is_empty());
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
