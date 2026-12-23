//! Taking the singer out of a song: the network (`net.rs`) says for every piece of the
//! spectrum how much of it is the voice (`Mask`), which `sound.rs` uses while the song plays;
//! the voice by itself (at half the rate) is what `melody.rs` reads the notes from.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::net::{Net, BINS, FRAMES};
use crate::wave::{hann, Fft, C32, RATE};

const N: usize = 4096;
/// Samples between two frames, at `RATE`.
pub const HOP: usize = 1024;
/// The rate of `Parts::voice`.
pub const VOICE_RATE: u32 = RATE / 2;
/// The bins above the network's are treated as the average of these.
const TOP: std::ops::Range<usize> = 768..BINS;

/// How much of the sound is the voice (0 to 255), for each channel, frame and bin.
pub struct Mask {
    pub frames: usize,
    /// for each channel: frames × `BINS`
    v: [Vec<u8>; 2],
    /// for each channel and frame: above the bins the network looks at (11 kHz)
    top: [Vec<u8>; 2],
}

impl Mask {
    #[cfg(test)]
    pub fn flat(frames: usize, value: u8) -> Mask {
        let (v, top) = (vec![value; frames * BINS], vec![value; frames]);
        Mask { frames, v: [v.clone(), v], top: [top.clone(), top] }
    }

    /// The voice's share around second `at` of the song for the `bins` bins of a transform
    /// whose bins are `width` Hz apart.
    pub fn row(&self, channel: usize, at: f64, width: f32, out: &mut [f32]) {
        // frame t is centred on sample HOP × t − N / 2
        let f = ((at * RATE as f64 + (N / 2) as f64) / HOP as f64).clamp(0.0, (self.frames.max(1) - 1) as f64);
        let (a, part) = (f.floor() as usize, (f - f.floor()) as f32);
        let b = (a + 1).min(self.frames.saturating_sub(1));
        if self.frames == 0 {
            out.fill(0.0);
            return;
        }
        let (v, top) = (&self.v[channel], &self.top[channel]);
        let (ra, rb) = (&v[a * BINS..][..BINS], &v[b * BINS..][..BINS]);
        let above = (top[a] as f32 * (1.0 - part) + top[b] as f32 * part) / 255.0;
        let step = width / (RATE as f32 / N as f32);
        for (k, o) in out.iter_mut().enumerate() {
            let x = k as f32 * step;
            let i = x as usize;
            *o = if i + 1 >= BINS {
                above
            } else {
                let y = x - i as f32;
                let at = |r: &[u8]| r[i] as f32 * (1.0 - y) + r[i + 1] as f32 * y;
                (at(ra) * (1.0 - part) + at(rb) * part) / 255.0
            };
        }
    }
}

/// What a song is made of.
pub struct Parts {
    pub mask: Mask,
    /// the voice, one channel at `VOICE_RATE`
    pub voice: Vec<f32>,
}

struct Piece {
    first: usize,
    mask: [Vec<u8>; 2],
    top: [Vec<u8>; 2],
    voice: Vec<f32>,
}

fn piece(net: &Net, x: &[f32], first: usize, frames: usize, window: &[f32]) -> Piece {
    let mut fft = Fft::new(N);
    let mut spectra = vec![C32::default(); 2 * FRAMES * BINS];
    let (mut frame, mut bins) = (vec![0.0f32; N], vec![C32::default(); N / 2 + 1]);
    let used = FRAMES.min(frames - first);
    for c in 0..2 {
        for t in 0..used {
            let start = ((first + t) * HOP) as isize - N as isize;
            for (i, f) in frame.iter_mut().enumerate() {
                let s = start + i as isize;
                *f = if s >= 0 { x.get(s as usize * 2 + c).copied().unwrap_or(0.0) * window[i] } else { 0.0 };
            }
            fft.forward(&mut frame, &mut bins);
            spectra[(c * FRAMES + t) * BINS..][..BINS].copy_from_slice(&bins[..BINS]);
        }
    }
    let share = net.voice(spectra.iter().map(|s| s.norm()).collect());
    let byte = |v: f32| (v * 255.0 + 0.5) as u8;
    let (mut mask, mut top) = ([vec![], vec![]], [vec![], vec![]]);
    for c in 0..2 {
        let s = &share[c * FRAMES * BINS..][..used * BINS];
        mask[c] = s.iter().map(|v| byte(*v)).collect();
        top[c] = s.chunks_exact(BINS).map(|r| byte(r[TOP].iter().sum::<f32>() / TOP.len() as f32)).collect();
    }
    // the voice in one channel, from half the bins: half the rate
    let mut half = Fft::new(N / 2);
    let small = hann(N / 2);
    let mut voice = vec![0.0f32; used * HOP / 2 + N / 2];
    let (mut part, mut out) = (vec![C32::default(); half.bins()], vec![0.0f32; N / 2]);
    for t in 0..used {
        for k in 0..BINS {
            let (l, r) = (t * BINS + k, (FRAMES + t) * BINS + k);
            part[k] = (spectra[l] * share[l] + spectra[r] * share[r]) * 0.5;
        }
        part[BINS] = C32::default();
        half.inverse(&mut part, &mut out);
        // (Hann² with a quarter's step adds up to 1.5; the big transform's size brings it back to scale)
        for (i, o) in out.iter().enumerate() {
            voice[t * HOP / 2 + i] += o * small[i] / (1.5 * N as f32);
        }
    }
    Piece { first, mask, top, voice }
}

/// Separates `x` (interleaved stereo at `RATE`), telling `progress` the share done (0 to 1).
/// None when `stop` was set.
pub fn separate(net: &Net, x: &[f32], stop: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Option<Parts> {
    let samples = x.len() / 2;
    let frames = samples.div_ceil(HOP) + N / HOP;
    let pieces: Vec<usize> = (0..frames).step_by(FRAMES).collect();
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let found: Mutex<Vec<Piece>> = Mutex::new(vec![]);
    let window = hann(N);
    // the song that plays, and the window, need the processor too
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let threads = (cores.saturating_sub(1)).clamp(1, 6).min(pieces.len());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(first) = pieces.get(i) else { return };
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let p = piece(net, x, *first, frames, &window);
                if let Ok(mut f) = found.lock() {
                    f.push(p);
                }
                progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f32 / pieces.len() as f32);
            });
        }
    });
    let mut found = found.into_inner().ok()?;
    if stop.load(Ordering::Relaxed) || found.len() != pieces.len() {
        return None;
    }
    found.sort_by_key(|p| p.first);
    let mut mask = Mask { frames, v: [vec![], vec![]], top: [vec![], vec![]] };
    // (the transforms begin N samples before the song)
    let mut voice = vec![0.0f32; samples / 2];
    for p in found {
        for (c, (m, t)) in p.mask.iter().zip(&p.top).enumerate() {
            mask.v[c].extend_from_slice(m);
            mask.top[c].extend_from_slice(t);
        }
        let start = (p.first * HOP / 2) as isize - (N / 2) as isize;
        for (i, v) in p.voice.iter().enumerate() {
            let at = start + i as isize;
            if at >= 0 && (at as usize) < voice.len() {
                voice[at as usize] += v;
            }
        }
    }
    Some(Parts { mask, voice })
}
