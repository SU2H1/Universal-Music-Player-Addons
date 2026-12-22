//! Reading a song's sound with the player's FFmpeg, and the short Fourier transforms.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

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
pub fn decode(ffmpeg: &str, path: &str, stop: &AtomicBool) -> Result<Vec<f32>, String> {
    let mut child = command(ffmpeg)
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
        if n == 0 || stop.load(Ordering::Relaxed) {
            break;
        }
        have += n;
        let whole = have - have % 4;
        samples.extend(buf[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        buf.copy_within(whole..have, 0);
        have -= whole;
    }
    if stop.load(Ordering::Relaxed) {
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
