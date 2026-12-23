//! What is heard: the song without its singer (`separate::Mask`), in another key if asked.
//! The player's blocks go through overlapping transforms, so what comes out is one window
//! (about 0.09 s) later than what went in.  A change of key moves each peak of the spectrum
//! with its surroundings (Laroche and Dolson's phase vocoder), so the tempo stays.

use crate::separate::Mask;
use crate::wave::{hann, Fft, C32};

/// The length of a transform at `rate`: 93 ms at 44.1 kHz, about the same elsewhere.
pub fn window(rate: u32) -> usize {
    ((rate as usize * 93 / 1000).next_power_of_two()).max(512)
}

/// How late the sound comes out, in seconds.
pub fn late(rate: u32) -> f64 {
    window(rate) as f64 / rate.max(1) as f64
}

/// What to do with a block.
#[derive(Clone, Copy)]
pub struct Wish<'a> {
    /// the song's mask and the second of the song the block begins at (None: leave the voice)
    pub voice: Option<(&'a Mask, f64)>,
    /// how much of the singer stays (0 to 1)
    pub level: f32,
    /// semitones up or down
    pub key: i32,
}

pub struct Sound {
    rate: u32,
    channels: usize,
    n: usize,
    fft: Fft,
    window: Vec<f32>,
    /// for each channel: the last `n` samples in, and what is still to come out
    before: Vec<Vec<f32>>,
    after: Vec<Vec<f32>>,
    /// samples since the last transform
    since: usize,
    spectra: Vec<Vec<C32>>,
    frame: Vec<f32>,
    share: Vec<f32>,
    turned: Vec<C32>,
    loud: Vec<f32>,
    /// for each bin: the peak it belongs to, and how far that peak's phase was turned
    turn: Vec<f32>,
}

impl Sound {
    pub fn new(channels: usize, rate: u32) -> Sound {
        let n = window(rate);
        let bins = n / 2 + 1;
        Sound {
            rate,
            channels,
            n,
            fft: Fft::new(n),
            window: hann(n),
            before: vec![vec![0.0; n]; channels],
            after: vec![vec![0.0; n]; channels],
            since: 0,
            spectra: vec![vec![C32::default(); bins]; channels],
            frame: vec![0.0; n],
            share: vec![0.0; bins],
            turned: vec![C32::default(); bins],
            loud: vec![0.0; bins],
            turn: vec![0.0; bins],
        }
    }

    pub fn fits(&self, channels: usize, rate: u32) -> bool {
        self.channels == channels && self.rate == rate
    }

    /// Forgets the sound before (the player jumped in the song).
    pub fn clear(&mut self) {
        self.before.iter_mut().chain(&mut self.after).for_each(|b| b.fill(0.0));
        self.turn.fill(0.0);
        self.since = 0;
    }

    /// Changes a block of interleaved samples in place.
    pub fn run(&mut self, x: &mut [f32], wish: Wish) {
        let hop = self.n / 4;
        let mut done = 0;
        let total = x.len() / self.channels;
        while done < total {
            let part = (hop - self.since).min(total - done);
            for c in 0..self.channels {
                let (before, after) = (&mut self.before[c], &self.after[c]);
                // the newest samples are at the end; `after` is read from its beginning
                let at = self.n - hop + self.since;
                for i in 0..part {
                    let v = &mut x[(done + i) * self.channels + c];
                    before[at + i] = *v;
                    *v = after[self.since + i];
                }
            }
            self.since += part;
            done += part;
            if self.since == hop {
                self.since = 0;
                // the middle of the window, in the song's seconds
                let middle = wish.voice.map(|(m, at)| (m, at + (done as f64 - self.n as f64 / 2.0) / self.rate as f64));
                self.frame(middle, wish.level, wish.key);
                for c in 0..self.channels {
                    self.before[c].copy_within(hop.., 0);
                }
            }
        }
    }

    fn frame(&mut self, voice: Option<(&Mask, f64)>, level: f32, key: i32) {
        let hop = self.n / 4;
        let width = self.rate as f32 / self.n as f32;
        for c in 0..self.channels {
            for ((f, b), w) in self.frame.iter_mut().zip(&self.before[c]).zip(&self.window) {
                *f = b * w;
            }
            self.fft.forward(&mut self.frame, &mut self.spectra[c]);
            if let (Some((mask, at)), true) = (voice, level < 0.999) {
                mask.row(c.min(1), at, width, &mut self.share);
                for (s, m) in self.spectra[c].iter_mut().zip(&self.share) {
                    // (a little more than its share: what is left of a voice is heard as a voice)
                    let m = if *m > 0.5 { (m * 1.12).min(1.0) } else { *m };
                    *s *= 1.0 - m * (1.0 - level);
                }
            }
        }
        if key != 0 {
            self.shift(2f32.powf(key as f32 / 12.0), hop);
        }
        for c in 0..self.channels {
            self.fft.inverse(&mut self.spectra[c], &mut self.frame);
            let after = &mut self.after[c];
            after.copy_within(hop.., 0);
            after[self.n - hop..].fill(0.0);
            for ((a, f), w) in after.iter_mut().zip(&self.frame).zip(&self.window) {
                *a += f * w / (1.5 * self.n as f32);
            }
        }
    }

    /// Moves every peak of the spectrum to `ratio` times its frequency.
    fn shift(&mut self, ratio: f32, hop: usize) {
        let bins = self.loud.len();
        for k in 0..bins {
            self.loud[k] = self.spectra.iter().map(|s| s[k].norm_sqr()).sum();
        }
        let l = &self.loud;
        let mut peaks: Vec<usize> = (2..bins - 2).filter(|k| l[*k] > l[k - 1] && l[*k] > l[k - 2] && l[*k] >= l[k + 1] && l[*k] >= l[k + 2]).collect();
        if peaks.is_empty() {
            peaks.push(bins / 2);
        }
        let mut turn = vec![0.0f32; bins];
        let mut moves: Vec<(usize, usize, isize, C32)> = Vec::with_capacity(peaks.len());
        let mut from = 0;
        for (i, p) in peaks.iter().enumerate() {
            // a peak's surroundings end at the quietest bin before the next one
            let to = match peaks.get(i + 1) {
                Some(q) => (*p + 1..=*q).min_by(|a, b| l[*a].total_cmp(&l[*b])).unwrap_or(*q),
                None => bins,
            };
            let (a, b, c) = (l[p - 1].max(1e-20).ln(), l[*p].max(1e-20).ln(), l[p + 1].max(1e-20).ln());
            let bend = a - 2.0 * b + c;
            let off = if bend < -1e-6 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
            let by = (*p as f32 + off) * (ratio - 1.0);
            // the phase goes on from the peak that was here in the frame before
            let t = (self.turn[*p] + std::f32::consts::TAU * by * hop as f32 / self.n as f32).rem_euclid(std::f32::consts::TAU);
            turn[from..to].fill(t);
            moves.push((from, to, by.round() as isize, C32::from_polar(1.0, t)));
            from = to;
        }
        self.turn = turn;
        for s in &mut self.spectra {
            self.turned.fill(C32::default());
            for (from, to, by, t) in &moves {
                for k in *from..*to {
                    let at = k as isize + by;
                    if at > 0 && (at as usize) < bins {
                        self.turned[at as usize] += s[k] * t;
                    }
                }
            }
            s.copy_from_slice(&self.turned);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, n: usize) -> Vec<f32> {
        (0..n).flat_map(|i| [(i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * 0.5; 2]).collect()
    }

    fn through(x: &[f32], wish: impl Fn(usize) -> Wish<'static>) -> Vec<f32> {
        let mut s = Sound::new(2, 48_000);
        let mut x = x.to_vec();
        // (blocks of an odd size, as decoders give them)
        let mut at = 0;
        for b in x.chunks_mut(2 * 1111) {
            s.run(b, wish(at));
            at += b.len() / 2;
        }
        x
    }

    fn mask(value: u8) -> &'static Mask {
        Box::leak(Box::new(Mask::flat(400, value)))
    }

    #[test]
    fn nothing_changes_but_the_time_and_a_voice_goes_away() {
        let x = tone(440.0, 48_000);
        let n = window(48_000);
        assert_eq!(n, 8192);
        let same = through(&x, |_| Wish { voice: None, level: 0.0, key: 0 });
        for i in 2 * n..x.len() {
            assert!((same[i] - x[i - 2 * n]).abs() < 1e-3, "{i}");
        }
        let all = mask(255);
        let gone = through(&x, |at| Wish { voice: Some((all, at as f64 / 48_000.0)), level: 0.0, key: 0 });
        assert!(gone.iter().all(|v| v.abs() < 1e-3));
        let kept = through(&x, |at| Wish { voice: Some((all, at as f64 / 48_000.0)), level: 1.0, key: 0 });
        assert!((kept[30_000] - x[30_000 - 2 * n]).abs() < 1e-3);
    }

    #[test]
    fn the_key_changes_and_the_loudness_stays() {
        let x = tone(440.0, 96_000);
        for key in [-5, 3, 12] {
            let y = through(&x, |_| Wish { voice: None, level: 0.0, key });
            let left: Vec<f32> = y[60_000..160_000].iter().step_by(2).copied().collect();
            let up = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / (left.len() as f32 / 48_000.0);
            let want = 440.0 * 2f32.powf(key as f32 / 12.0);
            assert!((up - want).abs() < 2.5, "{key}: {up} Hz not {want}");
            let loud = (left.iter().map(|v| v * v).sum::<f32>() / left.len() as f32).sqrt();
            assert!((loud / 0.3536 - 1.0).abs() < 0.12, "{key}: {loud}");
        }
    }
}
