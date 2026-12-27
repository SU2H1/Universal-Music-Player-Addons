//! Reading a song's sound with the player's FFmpeg, and the short Fourier transforms.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::work::Work;

pub type C32 = Complex<f32>;

/// The rate the separation network was made for.
pub const RATE: u32 = 44_100;
/// Songs longer than this are not prepared (their masks would fill the memory).
pub const LONGEST_S: f64 = 20.0 * 60.0;

/// A program without a console window on Windows, and without the libraries of the player's own
/// folder on Linux.
pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// The song at `path` as interleaved stereo at `RATE` (Err: what FFmpeg said).
pub fn decode(ffmpeg: &str, path: &str, work: &Work) -> Result<Vec<f32>, String> {
    let mut ffmpeg = command(ffmpeg);
    // (a song of another computer has an address of the player's own, which no proxy knows)
    for name in ["http_proxy", "HTTP_PROXY", "all_proxy", "ALL_PROXY"] {
        ffmpeg.env_remove(name);
    }
    let mut child = ffmpeg
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-ac", "2", "-ar", &RATE.to_string()])
        .args(["-t", &format!("{}", LONGEST_S + 1.0)])
        .args(["-f", "f32le", "-acodec", "pcm_f32le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let err = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            s
        })
    });
    let mut out = child.stdout.take().ok_or("no output")?;
    let mut samples: Vec<f32> = vec![];
    let mut buf = vec![0u8; 1 << 18];
    let mut have = 0;
    loop {
        let n = out.read(&mut buf[have..]).unwrap_or(0);
        if n == 0 || work.stopped() {
            break;
        }
        have += n;
        let whole = have - have % 4;
        samples.extend(buf[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        buf.copy_within(whole..have, 0);
        have -= whole;
    }
    if work.stopped() {
        let _ = child.kill();
    }
    let _ = child.wait();
    let said = err.and_then(|e| e.join().ok()).unwrap_or_default();
    samples.truncate(samples.len() / 2 * 2);
    if samples.is_empty() {
        let line = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no sound").to_string();
        return Err(line);
    }
    for v in &mut samples {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
    Ok(samples)
}

/// A Hann window for overlapping transforms.
pub fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect()
}

/// A transform of real numbers and its way back, with their work space.
pub struct Fft {
    pub n: usize,
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    a: Vec<C32>,
    b: Vec<C32>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        let mut p = RealFftPlanner::<f32>::new();
        let (there, back) = (p.plan_fft_forward(n), p.plan_fft_inverse(n));
        let (a, b) = (there.make_scratch_vec(), back.make_scratch_vec());
        Fft { n, there, back, a, b }
    }

    pub fn bins(&self) -> usize {
        self.n / 2 + 1
    }

    /// `x` (n numbers, used up) into `out` (n / 2 + 1 bins).
    pub fn forward(&mut self, x: &mut [f32], out: &mut [C32]) {
        let _ = self.there.process_with_scratch(x, out, &mut self.a);
    }

    /// The other way (`x` is used up), not divided by n.
    pub fn inverse(&mut self, x: &mut [C32], out: &mut [f32]) {
        x[0].im = 0.0;
        if let Some(last) = x.last_mut() {
            last.im = 0.0;
        }
        let _ = self.back.process_with_scratch(x, out, &mut self.b);
    }
}

/// Brings one channel from a rate to another, sample by sample.
pub struct Resampler {
    /// the way from one sample to the next, in samples of the old rate
    step: f64,
    /// the last samples, and where the next one of the new rate is among them
    kept: Vec<f32>,
    at: f64,
    /// what the samples around a place count, for `PARTS` places between two of them
    counts: Vec<f32>,
    reach: usize,
}

const PARTS: usize = 256;

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        let step = from.max(1) as f64 / to.max(1) as f64;
        // (what the new rate has no place for is left out)
        let cut = 0.92 / step.max(1.0);
        let reach = (8.0 * step.max(1.0)).ceil() as usize;
        let mut counts = vec![];
        for part in 0..=PARTS {
            let row: Vec<f64> = (0..2 * reach)
                .map(|i| {
                    let away = i as f64 - (reach - 1) as f64 - part as f64 / PARTS as f64;
                    let wave = std::f64::consts::PI * away * cut;
                    let sinc = if wave.abs() < 1e-9 { 1.0 } else { wave.sin() / wave };
                    sinc * (std::f64::consts::FRAC_PI_2 * away / reach as f64).cos().powi(2)
                })
                .collect();
            let sum: f64 = row.iter().sum();
            counts.extend(row.iter().map(|r| (r / sum) as f32));
        }
        let mut kept = Vec::with_capacity(Resampler::MOST + 1);
        kept.resize(reach - 1, 0.0);
        Resampler { step, kept, at: (reach - 1) as f64, counts, reach }
    }

    const MOST: usize = 1 << 14;

    pub fn put(&mut self, x: f32, out: &mut Vec<f32>) {
        self.kept.push(x);
        while self.at as usize + self.reach < self.kept.len() {
            let first = self.at as usize + 1 - self.reach;
            let part = (self.at.fract() * PARTS as f64).round() as usize;
            let counts = &self.counts[part * 2 * self.reach..][..2 * self.reach];
            out.push(self.kept[first..].iter().zip(counts).map(|(k, c)| k * c).sum());
            self.at += self.step;
        }
        if self.kept.len() == Resampler::MOST {
            // (before the first one that is still needed)
            let gone = self.at as usize + 1 - self.reach;
            self.kept.drain(..gone);
            self.at -= gone as f64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_stays_the_same_at_another_rate() {
        const TO: u32 = 22_050;
        for from in [16_000, 44_100, 48_000, 96_000, 192_000] {
            // (what is too high for the new rate is gone)
            for (hz, much) in [(100.0, 1.0f32), (5_000.0, 1.0), (15_000.0, 0.0)] {
                if hz > from as f32 * 0.4 {
                    continue;
                }
                let tone = |i: usize, rate: u32| (i as f64 * hz as f64 * std::f64::consts::TAU / rate as f64).sin() as f32;
                let (mut r, mut out) = (Resampler::new(from, TO), vec![]);
                (0..from as usize / 2).for_each(|i| r.put(tone(i, from), &mut out));
                assert!((out.len() as i64 - TO as i64 / 2).abs() < 12, "{from}: {}", out.len());
                let off = (100..out.len()).map(|i| (out[i] - much * tone(i, TO)).abs()).fold(0.0, f32::max);
                assert!(off < 0.02, "{hz} Hz from {from}: {off}");
            }
        }
    }
}
