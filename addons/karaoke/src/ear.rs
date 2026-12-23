//! What a second of sound sounds like: YAMNet, Google's small network that names sounds (3.2
//! million weights, trained on AudioSet, Apache-2.0), run on this computer.  Of its 521 sounds
//! only those that tell a singer from an instrument are worked out (`Heard`); `singer.rs`
//! uses them.  data/ear.bin holds the weights as the player's mood analysis has them (one byte
//! each, batch normalisation folded in) and, after them, those three sounds' own (prepare.py).

use std::sync::atomic::{AtomicBool, Ordering};

use realfft::{RealFftPlanner, RealToComplex};

/// The network hears mono sound at this rate.
pub const RATE: u32 = 16_000;
/// Samples and step of one spectrum, and its transform.
const WINDOW: usize = 400;
const HOP: usize = 160;
const FFT: usize = 512;
/// One look: 96 spectra (0.96 s) of 64 bands.
const FRAMES: usize = 96;
const BANDS: usize = 64;
const LOOK: usize = WINDOW + (FRAMES - 1) * HOP;
/// Spectra between two looks (0.48 s).
const NEXT: usize = 48;
const SIZE: usize = 1024;
const MAGIC: &[u8] = b"UMPMOOD1";
/// (stride, output channels) of the 13 pairs of a depthwise and a pointwise convolution after
/// the first one, which has 32 channels.
const FIRST: usize = 32;
const PAIRS: [(usize, usize); 13] = [
    (1, 64),
    (2, 128),
    (1, 128),
    (2, 256),
    (1, 256),
    (2, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (2, 1024),
    (1, 1024),
];

/// How much a sound is like each of these (AudioSet's sounds 24, 133 and 261): about −15 (not
/// at all) to 5.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    pub singing: f32,
    pub instrument: f32,
    pub song: f32,
}

struct Layer {
    weights: Vec<f32>,
    bias: Vec<f32>,
}

pub struct Ear {
    /// 3 × 3 × 32
    first: Layer,
    /// (3 × 3 × in, in × out)
    pairs: Vec<(Layer, Layer)>,
    /// for each sound of `Heard`: a bias, then `SIZE` weights
    sounds: Vec<f32>,
    /// for each band: the first bin and the weights from there
    bands: Vec<(usize, Vec<f32>)>,
    window: Vec<f32>,
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn layer(data: &mut &[u8], inputs: usize, outputs: usize) -> Option<Layer> {
    let mut take = |n: usize| {
        let (a, b) = data.split_at_checked(n)?;
        *data = b;
        Some(a)
    };
    if take(4)? != (outputs as u32).to_le_bytes() {
        return None;
    }
    let scale = floats(take(4 * outputs)?);
    let bias = floats(take(4 * outputs)?);
    let weights = take(inputs * outputs)?.iter().enumerate().map(|(i, b)| *b as i8 as f32 * scale[i % outputs]).collect();
    Some(Layer { weights, bias })
}

/// The bands of a spectrum as YAMNet hears them (125 to 7,500 Hz on the mel scale).
fn bands() -> Vec<(usize, Vec<f32>)> {
    let mel = |hz: f64| 1127.0 * (hz / 700.0).ln_1p();
    let (lo, hi) = (mel(125.0), mel(7500.0));
    let edge = |i: usize| lo + (hi - lo) * i as f64 / (BANDS + 1) as f64;
    (0..BANDS)
        .map(|b| {
            let (a, c, z) = (edge(b), edge(b + 1), edge(b + 2));
            let all: Vec<(usize, f32)> = (1..=FFT / 2)
                .map(|k| {
                    let m = mel(k as f64 * RATE as f64 / FFT as f64);
                    (k, ((m - a) / (c - a)).min((z - m) / (z - c)) as f32)
                })
                .filter(|w| w.1 > 0.0)
                .collect();
            (all.first().map_or(0, |x| x.0), all.into_iter().map(|x| x.1).collect())
        })
        .collect()
}

/// The rows (or columns) of the input that a 3-wide kernel at output position `i` covers:
/// (kernel index, input position), TensorFlow's "same" padding.
fn covered(i: usize, stride: usize, size: usize) -> impl Iterator<Item = (usize, usize)> {
    let before = if stride == 1 { 1 } else { 0 };
    (0..3).filter_map(move |k| (i * stride + k).checked_sub(before).filter(|p| *p < size).map(|p| (k, p)))
}

fn relu(x: &mut [f32], bias: &[f32]) {
    for row in x.chunks_exact_mut(bias.len()) {
        for (v, b) in row.iter_mut().zip(bias) {
            *v = (*v + b).max(0.0);
        }
    }
}

impl Ear {
    pub fn read(data: &[u8]) -> Option<Ear> {
        let mut data = data.strip_prefix(MAGIC)?;
        let first = layer(&mut data, 9, FIRST)?;
        let mut inputs = FIRST;
        let mut pairs = vec![];
        for (_, outputs) in PAIRS {
            pairs.push((layer(&mut data, 9, inputs)?, layer(&mut data, inputs, outputs)?));
            inputs = outputs;
        }
        let sounds = floats(data);
        let window = (0..WINDOW).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / WINDOW as f64).cos()) as f32).collect();
        (sounds.len() == 3 * (SIZE + 1)).then(|| Ear { first, pairs, sounds, bands: bands(), window })
    }

    /// The logarithms of the bands of spectrum `i` of `x`.
    fn spectrum(&self, x: &[f32], i: usize, fft: &dyn RealToComplex<f32>, out: &mut Vec<f32>) {
        let mut input = fft.make_input_vec();
        let mut bins = fft.make_output_vec();
        for ((d, s), w) in input.iter_mut().zip(&x[i * HOP..i * HOP + WINDOW]).zip(&self.window) {
            *d = s * w;
        }
        let _ = fft.process(&mut input, &mut bins);
        for (start, weights) in &self.bands {
            let sum: f32 = weights.iter().zip(&bins[*start..]).map(|(w, z)| w * z.norm()).sum();
            out.push((sum + 0.001).ln());
        }
    }

    /// What the network makes of one look (`FRAMES` × `BANDS`).
    fn look(&self, look: &[f32]) -> Heard {
        let (mut h, mut w) = (FRAMES / 2, BANDS / 2);
        let mut x = vec![0.0f32; h * w * FIRST];
        for (at, row) in x.chunks_exact_mut(FIRST).enumerate() {
            for (ki, r) in covered(at / w, 2, FRAMES) {
                for (kj, c) in covered(at % w, 2, BANDS) {
                    let v = look[r * BANDS + c];
                    for (o, k) in row.iter_mut().zip(&self.first.weights[(ki * 3 + kj) * FIRST..][..FIRST]) {
                        *o += v * k;
                    }
                }
            }
        }
        relu(&mut x, &self.first.bias);
        let mut inputs = FIRST;
        for ((depth, point), (stride, outputs)) in self.pairs.iter().zip(PAIRS) {
            let (nh, nw) = (h / stride, w / stride);
            let mut d = vec![0.0f32; nh * nw * inputs];
            for (at, row) in d.chunks_exact_mut(inputs).enumerate() {
                for (ki, r) in covered(at / nw, stride, h) {
                    for (kj, c) in covered(at % nw, stride, w) {
                        let v = &x[(r * w + c) * inputs..][..inputs];
                        for ((o, v), k) in row.iter_mut().zip(v).zip(&depth.weights[(ki * 3 + kj) * inputs..][..inputs]) {
                            *o += v * k;
                        }
                    }
                }
            }
            relu(&mut d, &depth.bias);
            let mut p = vec![0.0f32; nh * nw * outputs];
            // p = d × point: (places × inputs) by (inputs × outputs); the slices have these sizes
            assert!(d.len() == nh * nw * inputs && point.weights.len() == inputs * outputs);
            unsafe {
                matrixmultiply::sgemm(
                    nh * nw,
                    inputs,
                    outputs,
                    1.0,
                    d.as_ptr(),
                    inputs as isize,
                    1,
                    point.weights.as_ptr(),
                    outputs as isize,
                    1,
                    0.0,
                    p.as_mut_ptr(),
                    outputs as isize,
                    1,
                );
            }
            relu(&mut p, &point.bias);
            (x, h, w, inputs) = (p, nh, nw, outputs);
        }
        let mut mean = vec![0.0f32; SIZE];
        for row in x.chunks_exact(SIZE) {
            for (m, v) in mean.iter_mut().zip(row) {
                *m += v / (h * w) as f32;
            }
        }
        let mut each = self.sounds.chunks_exact(SIZE + 1).map(|s| s[0] + s[1..].iter().zip(&mean).map(|(w, m)| w * m).sum::<f32>());
        let mut next = || each.next().unwrap_or(0.0);
        Heard { singing: next(), instrument: next(), song: next() }
    }

    /// What is heard in `x` (at `RATE`) for each look, on `threads` threads (`at()` tells the
    /// look for a moment).  Empty when `stop` was set, and for a sound shorter than one look.
    pub fn listen(&self, x: &[f32], threads: usize, stop: &AtomicBool) -> Vec<Heard> {
        if x.len() < LOOK {
            return vec![];
        }
        let looks = (x.len() - LOOK) / (NEXT * HOP) + 1;
        let share = looks.div_ceil(threads.max(1));
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
        let mut out = vec![Heard::default(); looks];
        std::thread::scope(|s| {
            for (part, out) in out.chunks_mut(share).enumerate() {
                let fft = &fft;
                s.spawn(move || {
                    let mut bands: Vec<f32> = Vec::with_capacity(FRAMES * BANDS);
                    for (i, o) in out.iter_mut().enumerate() {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        // (half of a look's spectra are the last look's)
                        let first = (part * share + i) * NEXT;
                        bands.drain(..(NEXT * BANDS).min(bands.len()));
                        for f in first + bands.len() / BANDS..first + FRAMES {
                            self.spectrum(x, f, fft.as_ref(), &mut bands);
                        }
                        *o = self.look(&bands);
                    }
                });
            }
        });
        if stop.load(Ordering::Relaxed) {
            out.clear();
        }
        out
    }
}

/// What was heard at second `at`, between the two looks around it.
pub fn at(heard: &[Heard], at: f64) -> Heard {
    let Some(last) = heard.len().checked_sub(1) else { return Heard::default() };
    let f = ((at - LOOK as f64 / 2.0 / RATE as f64) * RATE as f64 / (NEXT * HOP) as f64).clamp(0.0, last as f64);
    let (a, b, part) = (heard[f as usize], heard[(f as usize + 1).min(last)], f.fract() as f32);
    let mix = |a: f32, b: f32| a + (b - a) * part;
    Heard { singing: mix(a.singing, b.singing), instrument: mix(a.instrument, b.instrument), song: mix(a.song, b.song) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against a NumPy version of YAMNet with Google's own weights (before they were made one
    /// byte each), on a second of a trembling tone, a fifth or so above it and clicks.
    #[cfg(karaoke_data)]
    #[test]
    fn it_hears_what_googles_network_hears() {
        let ear = Ear::read(crate::EAR).expect("the listening network");
        let mut noise = 777u64;
        let tau = std::f64::consts::TAU;
        let x: Vec<f32> = (0..LOOK)
            .map(|i| {
                noise = (noise * 1_103_515_245 + 12_345) % (1 << 31);
                let t = i as f64;
                let tone = 0.2 * (tau * 220.0 * t / 16e3 * (1.0 + 0.004 * (t / 500.0).sin())).sin() + 0.1 * (tau * 441.0 * t / 16e3).sin();
                (tone + if i / 2000 % 2 == 1 { 0.05 * (noise as f64 / (1u64 << 31) as f64 - 0.5) } else { 0.0 }) as f32
            })
            .collect();
        let heard = ear.listen(&x, 3, &AtomicBool::new(false));
        assert_eq!(heard.len(), 1);
        let h = heard[0];
        for (got, want) in [(h.singing, -16.12), (h.instrument, -4.11), (h.song, -19.94)] {
            assert!((got - want).abs() < 1.0, "{h:?}");
        }
        assert!(ear.listen(&x, 3, &AtomicBool::new(true)).is_empty());
        // the same second twice: three looks, shared between threads or not
        let twice = [x.clone(), x].concat();
        assert_eq!(ear.listen(&twice, 3, &AtomicBool::new(false)), ear.listen(&twice, 1, &AtomicBool::new(false)));
    }

    #[test]
    fn a_moment_between_two_looks_is_between_them() {
        let h = |v| Heard { singing: v, instrument: 0.0, song: -v };
        let all = [h(0.0), h(4.0)];
        let middle = LOOK as f64 / 2.0 / RATE as f64;
        assert_eq!(at(&all, 0.0), h(0.0));
        assert!((at(&all, middle + 0.12).singing - 1.0).abs() < 1e-3);
        assert_eq!(at(&all, 60.0), h(4.0));
        assert_eq!(at(&[], 1.0), Heard::default());
    }
}
