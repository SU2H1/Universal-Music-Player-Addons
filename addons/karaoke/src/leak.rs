//! A phone's loudspeakers are a hand's breadth from its microphone: without headphones it hears
//! the song far louder than the singer, and what the instruments play would be taken for
//! singing.  What the player is given to play is known, so it can be taken out again: `Played`
//! keeps it, and `Leak` finds how much later it arrives, learns for every frequency how it
//! sounds in the microphone, takes it away, and tells of a height that was heard whether it can
//! be the rest of the song.  With headphones it finds no song in the microphone and changes
//! nothing.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use realfft::num_complex::Complex;

use crate::mic::RATE;
use crate::pitch::{Heard, Live};
use crate::wave::{hann, Fft, Resampler, C32};

type C64 = Complex<f64>;

/// The length of a transform (93 ms) and the way to the next one.
const N: usize = 2048;
const HOP: usize = 512;
const BINS: usize = N / 2 + 1;
/// So many transforms of what is played, of each side, make up one of the microphone's: the
/// room goes on sounding.
const BACK: usize = 6;
const WAYS: usize = 2 * BACK;
/// The lower half of a square of that size.
const HALF: usize = WAYS * (WAYS + 1) / 2;
/// What is played is taken from this much earlier than it arrives (20 ms), so the first sound is
/// never missed.
const EARLY: i64 = 441;
/// How long something that was learned counts, in seconds.
const KEEP_S: f32 = 4.0;
/// What follows from it is worked out anew every so many transforms.
const EVERY: usize = 8;

/// Seconds as a number of samples.
const fn samples(ms: usize) -> usize {
    RATE as usize * ms / 1000
}

/// What the player was given to play in the last seconds, at the microphone's rate.
#[derive(Default)]
pub struct Played {
    /// counts the stretches without a gap
    run: u64,
    /// where this stretch begins in the song, in the player's seconds, and how much later than
    /// that its sound belongs (`sound::late`)
    second: f64,
    late: f64,
    /// where it goes on
    next: f64,
    /// how much later than the song's clock says it is heard by the microphone, in seconds
    /// (None: it is not heard)
    pub found: Option<f64>,
    /// the two sides, from the sample with this number in the stretch on
    first: usize,
    sound: [Vec<f32>; 2],
    down: Option<(u32, [Resampler; 2])>,
}

impl Played {
    /// A block of the sound as it goes to the speakers; `second`: where it is in the song.
    pub fn put(&mut self, x: &[f32], channels: usize, rate: u32, second: f64, late: f64) {
        let channels = channels.max(1);
        if self.down.as_ref().is_none_or(|d| d.0 != rate) || (second - self.next).abs() > 0.05 {
            self.run += 1;
            (self.second, self.first) = (second, 0);
            self.sound.iter_mut().for_each(Vec::clear);
            self.down = Some((rate, [Resampler::new(rate, RATE), Resampler::new(rate, RATE)]));
        }
        (self.late, self.next) = (late, second + (x.len() / channels) as f64 / rate.max(1) as f64);
        let Some((_, down)) = &mut self.down else { return };
        for (side, (d, s)) in down.iter_mut().zip(&mut self.sound).enumerate() {
            x.chunks_exact(channels).for_each(|f| d.put(f[side.min(channels - 1)], s));
        }
        // (the player is some seconds ahead of what is heard, and the last seconds are looked at)
        if self.sound[0].len() > samples(30_000) {
            self.sound.iter_mut().for_each(|s| drop(s.drain(..samples(10_000))));
            self.first += samples(10_000);
        }
    }

    /// The samples of one side from a number on, where they are there.
    fn from(&self, side: usize, at: i64, many: usize) -> Option<&[f32]> {
        let at = usize::try_from(at - self.first as i64).ok()?;
        self.sound[side].get(at..at + many)
    }
}

/// How the two sides sound in the microphone at one frequency.
#[derive(Clone)]
struct Way {
    /// what was gathered in the last seconds: each played sound with each other one, and with
    /// what the microphone heard
    both: [C64; HALF],
    with: [C64; WAYS],
    /// `both` as the product of a triangle and its mirror image
    root: [C64; HALF],
    /// what follows: how much of each played sound the microphone hears
    much: [C32; WAYS],
}

const fn at(row: usize, column: usize) -> usize {
    row * (row + 1) / 2 + column
}

impl Way {
    const NEW: Way = Way { both: [C64::new(0.0, 0.0); HALF], with: [C64::new(0.0, 0.0); WAYS], root: [C64::new(0.0, 0.0); HALF], much: [C32::new(0.0, 0.0); WAYS] };

    /// What the microphone hears of the played sounds `u`.
    fn hears(&self, u: &[C32; WAYS]) -> C32 {
        self.much.iter().zip(u).map(|(h, u)| h.conj() * u).sum()
    }

    /// How far that may be off, as a power: much where nothing like it was played before.
    fn unsure(&self, u: &[C32; WAYS]) -> f32 {
        let mut z = [C64::default(); WAYS];
        let mut sum = 0.0;
        for i in 0..WAYS {
            let row = &self.root[at(i, 0)..=at(i, i)];
            let known: C64 = row[..i].iter().zip(&z).map(|(l, z)| l * z).sum();
            z[i] = (C64::new(u[i].re as f64, u[i].im as f64) - known) / row[i].re.max(1e-6);
            sum += z[i].norm_sqr();
        }
        sum as f32
    }

    /// The microphone heard `x` while `u` was played; `counts`: how much this moment tells.
    fn learn(&mut self, u: &[C32; WAYS], x: C32, counts: f64, fade: f64) {
        let u: [C64; WAYS] = std::array::from_fn(|i| C64::new(u[i].re as f64, u[i].im as f64));
        let x = C64::new(x.re as f64, -x.im as f64) * counts;
        for i in 0..WAYS {
            let mine = u[i] * counts;
            for (b, u) in self.both[at(i, 0)..=at(i, i)].iter_mut().zip(&u) {
                *b = *b * fade + mine * u.conj();
            }
            self.with[i] = self.with[i] * fade + u[i] * x;
        }
    }

    /// Works out what follows from it.  `loud`: how much of a sound may get through at all, as a
    /// power, which counts where nothing better is known.
    fn settle(&mut self, loud: f64) {
        // (later sounds of the room are weaker)
        const LESS: [f64; BACK] = [1.0, 1.0, 0.3, 0.1, 0.05, 0.03];
        for i in 0..WAYS {
            for j in 0..=i {
                let mut s = self.both[at(i, j)];
                for k in 0..j {
                    s -= self.root[at(i, k)] * self.root[at(j, k)].conj();
                }
                self.root[at(i, j)] = if i == j {
                    let s = s.re + 1.0 / (loud * LESS[i % BACK]);
                    C64::new(s.max(1e-12).sqrt(), 0.0)
                } else {
                    s / self.root[at(j, j)].re
                };
            }
        }
        let mut z = self.with;
        for i in 0..WAYS {
            let known: C64 = (0..i).map(|k| self.root[at(i, k)] * z[k]).sum();
            z[i] = (z[i] - known) / self.root[at(i, i)].re;
        }
        for i in (0..WAYS).rev() {
            let known: C64 = (i + 1..WAYS).map(|k| self.root[at(k, i)].conj() * z[k]).sum();
            z[i] = (z[i] - known) / self.root[at(i, i)].re;
        }
        self.much = std::array::from_fn(|i| C32::new(z[i].re as f32, z[i].im as f32));
    }
}

/// The last moments of a few numbers, to ask for the value that a share of them is below.
struct Lately<const B: usize> {
    rows: VecDeque<[f32; B]>,
    most: usize,
}

impl<const B: usize> Lately<B> {
    fn new(ms: usize) -> Lately<B> {
        Lately { rows: VecDeque::new(), most: samples(ms) / HOP }
    }

    fn put(&mut self, row: [f32; B]) {
        if self.rows.len() == self.most {
            self.rows.pop_front();
        }
        self.rows.push_back(row);
    }

    fn below(&self, share: f32) -> [f32; B] {
        let mut column = vec![];
        std::array::from_fn(|b| {
            column.clear();
            column.extend(self.rows.iter().map(|r| r[b]));
            let i = (column.len() as f32 * share) as usize;
            if column.is_empty() { 0.0 } else { *column.select_nth_unstable_by(i, f32::total_cmp).1 }
        })
    }
}

/// Parts of the spectrum, for what is told of a whole part: 125 Hz wide, from 1,000 Hz on a
/// quarter of an octave.
const BANDS: usize = 22;

fn band(bin: usize) -> usize {
    let hz = bin as f32 * RATE as f32 / N as f32;
    let b = if hz < 1000.0 { hz / 125.0 } else { 8.0 + (hz / 1000.0).log2() * 4.0 };
    (b as usize).min(BANDS - 1)
}

/// What is known of a transform after the song was taken away.
struct Rest {
    /// the number of its first sample
    start: usize,
    /// what there is at each frequency, and how much of that may still be the song or the room
    heard: Vec<f32>,
    song: Vec<f32>,
}

/// Where the microphone's samples are among the played ones.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    run: u64,
    /// the played sample for one of the microphone's: its number and this
    by: i64,
}

/// See above.
pub struct Leak {
    played: Arc<Mutex<Played>>,
    fft: Fft,
    window: Vec<f32>,
    frame: Vec<f32>,
    ways: Vec<Way>,
    bands: Vec<usize>,
    /// the microphone's last seconds, from the sample with this number on
    heard: Vec<f32>,
    first: usize,
    /// the first sample of the next transform, and of the stretch without a gap
    next: usize,
    since: usize,
    /// where the song's clock says that the microphone is, lately
    clock: VecDeque<i64>,
    odd: usize,
    run: u64,
    place: Option<Place>,
    /// how much earlier than the clock says, in samples, when it was found last
    usual: Option<i64>,
    /// the number of samples at which it is looked for again
    look: usize,
    /// nothing is told until it is found again (or until this number of samples)
    holds: Option<usize>,
    /// the spectra of what was played, the newest first
    sides: VecDeque<[Vec<C32>; 2]>,
    /// for each frequency: what was left just now, and how loud the microphone and the player
    /// are over some seconds
    left: Vec<f32>,
    loud: Vec<(f32, f32)>,
    /// the way's own loudness: turned up or down since it was learned
    turned: (f32, f32),
    echoes: VecDeque<Vec<f32>>,
    ratios: Lately<BANDS>,
    rests: Lately<BANDS>,
    steps: usize,
    /// transforms before this sample were learned from already
    learned: usize,
    after: Vec<f32>,
    past: VecDeque<Rest>,
    open: Option<f32>,
    waiting: Vec<(f64, Heard)>,
}

/// So long a stretch is looked through for the song: at first, then with more to be surer.
const LOOK: [usize; 3] = [samples(750), samples(1500), 1 << 16];
/// It arrives at most so much later or earlier than the clock says.
const LATER: i64 = samples(600) as i64;
const EARLIER: i64 = samples(300) as i64;
/// ... and this much later or earlier than the last time.
const NEAR: i64 = samples(120) as i64;

/// It is there when it fits so many times better than it usually does somewhere: by chance about 10
/// times, a loudspeaker's song from 20 times (0.75 s, with a singer over it) to 1,000 times.
const CLEAR: f32 = 25.0;

/// A height counts as sung from this many dB above what may be left of the song, and until it is
/// down here.  (A voice that is on its way in or out is not held against what it was.)
const OPENS_DB: f32 = 6.0;
const CLOSES_DB: f32 = 2.0;
/// A shorter stretch is nobody's singing (35 ms).
const LEAST: usize = 3;

impl Leak {
    pub fn new(played: Arc<Mutex<Played>>) -> Leak {
        Leak {
            played,
            fft: Fft::new(N),
            window: hann(N),
            frame: vec![0.0; N],
            ways: vec![Way::NEW; BINS],
            bands: (0..BINS).map(band).collect(),
            heard: vec![],
            first: 0,
            next: 0,
            since: 0,
            clock: VecDeque::new(),
            odd: 0,
            run: 0,
            place: None,
            usual: None,
            look: LOOK[1],
            holds: None,
            sides: VecDeque::new(),
            left: vec![0.0; BINS],
            loud: vec![(0.0, 0.0); BINS],
            turned: (0.0, 0.0),
            echoes: VecDeque::new(),
            ratios: Lately::new(4000),
            rests: Lately::new(8000),
            steps: 0,
            learned: 0,
            after: vec![0.0; N],
            past: VecDeque::new(),
            open: None,
            waiting: vec![],
        }
    }

    /// More of the microphone's sound; `second`: where the song is at its end (None: it stands
    /// still).  `out` gets every frame of the singer's line with its second of the song.  Where
    /// something is heard anew, the seconds go back.
    pub fn hear(&mut self, x: &[f32], second: Option<f64>, live: &mut Live, out: &mut dyn FnMut(f64, Heard)) {
        self.heard.extend_from_slice(x);
        let end = self.first + self.heard.len();
        if self.follow(end, second) {
            if end >= self.look {
                self.search(end, live);
            }
            if self.holds.is_none_or(|h| end >= h) {
                self.holds = None;
                while self.next + N <= end {
                    let ready = self.step(false);
                    self.tell(&ready, live, out);
                }
            }
        }
        // (what was heard before it was found is heard anew then)
        if self.heard.len() > samples(6000) {
            let gone = self.heard.len() - samples(4000);
            self.heard.drain(..gone);
            self.first += gone;
        }
    }

    /// Follows the song's clock; whether it runs.
    fn follow(&mut self, end: usize, second: Option<f64>) -> bool {
        let Some(second) = second else {
            self.lose(end);
            self.next = end;
            return false;
        };
        let (run, by) = {
            let p = self.played.lock().unwrap_or_else(PoisonError::into_inner);
            (p.run, ((second + p.late - p.second) * RATE as f64).round() as i64 - end as i64)
        };
        // (the clock is told in steps, so only a jump that stays is one)
        let far = self.clock.len() > 3 && (by - self.by_clock()).abs() > samples(50) as i64;
        self.odd = if far { self.odd + 1 } else { 0 };
        if run != self.run || self.odd > 3 {
            self.run = run;
            self.lose(end);
        }
        if self.odd == 0 {
            if self.clock.len() == 64 {
                self.clock.pop_front();
            }
            self.clock.push_back(by);
        }
        true
    }

    /// The played sample that the clock says is heard, for the microphone's sample 0.
    fn by_clock(&self) -> i64 {
        let mut all: Vec<i64> = self.clock.iter().copied().collect();
        let half = all.len() / 2;
        if all.is_empty() { 0 } else { *all.select_nth_unstable(half).1 }
    }

    /// The song stopped, jumped or is another one: where it is has to be found anew.
    fn lose(&mut self, end: usize) {
        self.clock.clear();
        self.odd = 0;
        if self.place.take().is_some() || self.holds.is_some() {
            self.holds = Some(end + LOOK[2] + N);
        }
        (self.since, self.next) = (end, end);
        self.after.fill(0.0);
        self.look = end + if self.usual.is_some() { LOOK[0] } else { LOOK[1] };
    }

    /// Looks for the song in what the microphone heard.
    fn search(&mut self, end: usize, live: &mut Live) {
        let from = self.since.max(self.first).max(end.saturating_sub(LOOK[2]));
        let many = end - from;
        // (once it is found: whether it is still there)
        self.look = end + match many {
            _ if self.place.is_some() => samples(4000),
            m if m < LOOK[1] => LOOK[1] - m,
            m if m < LOOK[2] => (LOOK[2] - m).min(samples(1000)),
            _ => samples(1000),
        };
        let expected = self.by_clock();
        let among = |low: i64, high: i64| {
            let start = from as i64 + expected + low;
            let reach = (high - low) as usize;
            let song: Vec<f32> = {
                let p = self.played.lock().unwrap_or_else(PoisonError::into_inner);
                // (what was before the stretch is silence)
                let quiet = (p.first as i64 - start).clamp(0, (many + reach) as i64) as usize;
                let side = |s| p.from(s, start + quiet as i64, many + reach - quiet);
                let (l, r) = side(0).zip(side(1))?;
                std::iter::repeat_n(0.0, quiet).chain(l.iter().zip(r).map(|(l, r)| l + r)).collect()
            };
            arrives(&self.heard[from - self.first..], &song).map(|found| low + found as i64)
        };
        // near where it was; anywhere where it is not there (other speakers), or not yet
        let last = self.place.map(|p| p.by - EARLY - expected).or(self.usual);
        let near = last.and_then(|l| among(l - NEAR, l + NEAR));
        let anywhere = last.is_none() || many >= LOOK[2];
        let Some(found) = near.or_else(|| if anywhere { among(-LATER, EARLIER) } else { None }) else { return };
        let place = Place { run: self.run, by: expected + found + EARLY };
        // (which of two sounds from nearly the same way is louder does not matter)
        if self.place.is_some_and(|p| (p.by - place.by).abs() < EARLY / 2) {
            return;
        }
        // from now on it is taken away, and out of what was already heard as well
        self.usual = Some(found);
        self.place = Some(place);
        self.holds = None;
        self.begin(self.since.max(self.first), end);
        *live = Live::new(RATE, crate::heights());
        self.played.lock().unwrap_or_else(PoisonError::into_inner).found = Some(-found as f64 / RATE as f64);
    }

    /// Learns from what was heard from sample `from` on, to go through it once more after that.
    fn begin(&mut self, from: usize, end: usize) {
        self.next = from;
        let keeps = self.turn(end);
        for w in &mut self.ways {
            w.both.iter_mut().chain(&mut w.with).for_each(|v| *v *= keeps);
        }
        self.sides.clear();
        self.next = from;
        while self.next + N <= end {
            self.step(true);
        }
        self.learned = self.next;
        self.sides.clear();
        self.next = from;
        self.after.fill(0.0);
        self.echoes.clear();
        self.past.clear();
        (self.open, self.steps) = (None, 0);
        self.waiting.clear();
    }

    /// The way that was learned before a jump or for the last song is still the same, but where the
    /// song arrives is found anew, and never to the sample: turns the way by the difference.  How
    /// much of what was learned is worth keeping.
    fn turn(&mut self, end: usize) -> f64 {
        self.sides.clear();
        let mut fits = vec![C32::default(); BINS];
        let mut many = 0;
        while self.next + N <= end {
            let (_, x) = self.hears();
            let now = self.now();
            for ((f, w), (x, u)) in fits.iter_mut().zip(&self.ways).zip(x.iter().zip(&now)) {
                let c = w.hears(u).conj() * x;
                *f += c / (c.norm() + 1e-12);
            }
            many += 1;
        }
        let bins = 300 * N / RATE as usize..6000 * N / RATE as usize;
        let turned = |k: usize, by: f32| C32::from_polar(1.0, std::f32::consts::TAU * k as f32 * by / N as f32);
        let fit = |by: f32| bins.clone().map(|k| (fits[k] * turned(k, by)).re).sum::<f32>() / (bins.len() * many.max(1)) as f32;
        let (best, by) = (-88..=88).map(|i| i as f32 / 2.0).map(|by| (fit(by), by)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
        // (or it is another way: the phone was moved, or there was none yet)
        if best < 0.3 {
            return 0.02;
        }
        for (k, w) in self.ways.iter_mut().enumerate() {
            let t = turned(k, by);
            w.much.iter_mut().for_each(|v| *v *= t);
            w.with.iter_mut().for_each(|v| *v *= C64::new(t.re as f64, t.im as f64));
        }
        0.3
    }

    /// The spectra of both sides of what was played from sample `start` on.
    fn played(&mut self, start: i64) -> [Vec<C32>; 2] {
        std::array::from_fn(|side| {
            let mut out = vec![C32::default(); BINS];
            let there = {
                let p = self.played.lock().unwrap_or_else(PoisonError::into_inner);
                let s = p.from(side, start, N).filter(|_| p.run == self.run);
                if let Some(s) = s {
                    self.frame.iter_mut().zip(s).zip(&self.window).for_each(|((f, s), w)| *f = s * w);
                }
                s.is_some()
            };
            if there {
                self.fft.forward(&mut self.frame, &mut out);
            }
            out
        })
    }

    /// The spectrum of the microphone's next piece with where it begins; what was played for it is
    /// in `sides` then.
    fn hears(&mut self) -> (usize, Vec<C32>) {
        let start = self.next;
        self.next += HOP;
        let mut x = vec![C32::default(); BINS];
        let sound = &self.heard[start - self.first..][..N];
        self.frame.iter_mut().zip(sound).zip(&self.window).for_each(|((f, s), w)| *f = s * w);
        self.fft.forward(&mut self.frame, &mut x);
        if let Some(place) = self.place {
            let of = start as i64 + place.by;
            while self.sides.len() < BACK - 1 {
                let before = self.played(of - ((BACK - 1 - self.sides.len()) * HOP) as i64);
                self.sides.push_front(before);
            }
            let now = self.played(of);
            self.sides.push_front(now);
            self.sides.truncate(BACK);
        }
        (start, x)
    }

    /// `sides` for each frequency.
    fn now(&self) -> Vec<[C32; WAYS]> {
        (0..BINS).map(|k| std::array::from_fn(|i| self.sides[i % BACK][i / BACK][k])).collect()
    }

    /// The next transform: the song is taken away.  What is ready after it (`HOP` samples).
    /// `only`: only to learn from it.
    fn step(&mut self, only: bool) -> Vec<f32> {
        let (start, mut x) = self.hears();
        if self.place.is_some() {
            self.take_away(start, &mut x, only);
        }
        if only {
            return vec![];
        }
        self.fft.inverse(&mut x, &mut self.frame);
        for ((a, f), w) in self.after.iter_mut().zip(&self.frame).zip(&self.window) {
            *a += f * w / (1.5 * N as f32);
        }
        let ready = self.after[..HOP].to_vec();
        self.after.copy_within(HOP.., 0);
        self.after[N - HOP..].fill(0.0);
        ready
    }

    fn take_away(&mut self, start: usize, x: &mut [C32], only: bool) {
        let fade = (-(HOP as f32) / RATE as f32 / KEEP_S).exp();
        let slow = (-(HOP as f32) / RATE as f32 / 6.0).exp();
        let now = self.now();
        let mut song: Vec<C32> = self.ways.iter().zip(&now).map(|(w, u)| w.hears(u)).collect();
        // the player may be turned up or down, and a phone's amplifier does so by itself: one
        // factor for all, from where little else is heard
        let (mut with, mut own) = (0.0f32, 0.0f32);
        for ((x, y), left) in x.iter().zip(&song).zip(&self.left) {
            let counts = 1.0 / (left + 0.02 * y.norm_sqr() + 1e-7);
            with += counts * (y.conj() * x).re;
            own += counts * y.norm_sqr();
        }
        self.turned = (self.turned.0 * 0.8 + with, self.turned.1 * 0.8 + own);
        let turned = ((self.turned.0 + 20.0) / (self.turned.1 + 20.0)).clamp(0.02, 4.0);
        song.iter_mut().for_each(|y| *y *= turned);
        let rest: Vec<C32> = x.iter().zip(&song).map(|(x, y)| x - y).collect();
        let power: Vec<f32> = rest.iter().map(|e| e.norm_sqr()).collect();
        let unsure: Vec<f32> = if only { vec![] } else { self.ways.iter().zip(&now).map(|(w, u)| w.unsure(u)).collect() };
        // a moment with much of something else (the voice) tells little about the way
        let learns = start + N > self.learned;
        for k in 0..BINS {
            let (a, b) = (power[k.saturating_sub(1)], power[(k + 1).min(BINS - 1)]);
            self.left[k] = (0.25 * a + 0.5 * power[k] + 0.25 * b).max(0.3 * self.left[k]);
            if learns {
                // (as loud as it is played now, so what was learned before a change still holds)
                self.ways[k].learn(&now[k].map(|u| u * turned), x[k], 1.0 / (self.left[k] as f64 + 1e-6), fade as f64);
                let l = &mut self.loud[k];
                *l = (l.0 * slow + x[k].norm_sqr(), l.1 * slow + now[k][0].norm_sqr() + now[k][BACK].norm_sqr());
            }
        }
        self.steps += 1;
        if learns && self.steps.is_multiple_of(EVERY) {
            // (as loud as the microphone is against the player around each frequency)
            const WIDE: usize = 16;
            let mut sums = vec![(0.0f64, 0.0f64); BINS + 1];
            for k in 0..BINS {
                sums[k + 1] = (sums[k].0 + self.loud[k].0 as f64, sums[k].1 + self.loud[k].1 as f64);
            }
            // (over some seconds the factor becomes a part of the way, or it could go anywhere)
            let part = if turned > 0.1 { turned.powf(0.015) } else { 1.0 };
            self.turned.0 /= part;
            for (k, w) in self.ways.iter_mut().enumerate() {
                w.with.iter_mut().for_each(|v| *v *= part as f64);
                let (a, b) = (sums[k.saturating_sub(WIDE)], sums[(k + WIDE + 1).min(BINS)]);
                w.settle((b.0 - a.0) / (b.1 - a.1 + 1e-9) + 1e-12);
            }
        }
        if only {
            return;
        }
        // what is still left of it: the loudspeakers bend the sound, which no such way describes
        let p = |k: isize| song[k.clamp(0, BINS as isize - 1) as usize].norm_sqr();
        let echo: Vec<f32> = (0..BINS as isize).map(|k| 0.4 * p(k) + 0.2 * (p(k - 1) + p(k + 1)) + 0.1 * (p(k - 2) + p(k + 2))).collect();
        self.echoes.push_front(echo);
        self.echoes.truncate(3);
        let echo: Vec<f32> = (0..BINS).map(|k| self.echoes.iter().zip([1.0, 0.6, 0.35]).map(|(e, m)| e[k] * m).fold(0.0, f32::max)).collect();
        let (mut mine, mut its, mut many) = ([0.0f32; BANDS], [1e-9f32; BANDS], [0.0f32; BANDS]);
        for (k, b) in self.bands.iter().enumerate() {
            mine[*b] += power[k];
            its[*b] += echo[k];
            many[*b] += 1.0;
        }
        self.ratios.put(std::array::from_fn(|b| mine[b] / its[b]));
        self.rests.put(std::array::from_fn(|b| mine[b] / many[b]));
        let (stays, room) = (self.ratios.below(0.2), self.rests.below(0.05));
        let song: Vec<f32> = echo.iter().zip(&self.bands).map(|(e, b)| e * (stays[*b] * 1.6).clamp(1e-4, 1.0)).collect();
        for ((x, e), (p, s)) in x.iter_mut().zip(&rest).zip(power.iter().zip(&song)) {
            *x = e * (1.0 - s / (p + 1e-12)).max(0.09).sqrt();
        }
        let around = |v: &[f32], k: usize| v[k] + 0.5 * (v[k.saturating_sub(1)] + v[(k + 1).min(BINS - 1)]);
        // (and part of it is where the song itself has nothing)
        let mut wide = [0.0f32; BANDS];
        song.iter().zip(&self.bands).for_each(|(s, b)| wide[*b] += s / many[*b]);
        let may: Vec<f32> = song.iter().zip(&unsure).zip(&self.bands).map(|((s, u), b)| s * 0.8 + wide[*b] * 0.3 + u + room[*b] * 1.5 + 1e-7).collect();
        if self.past.len() == 24 {
            self.past.pop_front();
        }
        self.past.push_back(Rest { start, heard: (0..BINS).map(|k| around(&power, k)).collect(), song: (0..BINS).map(|k| around(&may, k)).collect() });
    }

    /// By how many dB there is more at a height and its overtones than may be left of the song.
    fn beyond(&self, middle: usize, height: f32) -> f32 {
        let Some(r) = self.past.iter().min_by_key(|r| (r.start + N / 2).abs_diff(middle)) else { return f32::MAX };
        let hz = 440.0 * 2f32.powf((height - 69.0) / 12.0);
        let bins = (1..=12).map(|h| h as f32 * hz).take_while(|f| *f < 5000.0).map(|f| (f * N as f32 / RATE as f32).round() as usize);
        let (heard, song) = bins.fold((0.0, 1e-12), |(a, b), k| (a + r.heard[k], b + r.song[k]));
        10.0 * (heard / song).max(1e-9).log10()
    }

    /// Hears the singer's line in what is ready, up to the beginning of the next transform.
    fn tell(&mut self, ready: &[f32], live: &mut Live, out: &mut dyn FnMut(f64, Heard)) {
        let (begins, by) = {
            let p = self.played.lock().unwrap_or_else(PoisonError::into_inner);
            (p.second - p.late, self.by_clock())
        };
        for mut h in live.hear(ready) {
            let middle = self.next.saturating_sub(h.ago);
            if self.place.is_some_and(|p| (middle as i64) + p.by < N as i64 / 2) {
                // (what was played before a jump still arrives, or the end of the last song)
                (h.pitch, h.other, self.open) = (None, None, None);
            } else if self.place.is_some() {
                let sung = |p: f32, least: f32| self.beyond(middle, p) > least;
                h.other = h.other.filter(|p| sung(*p, OPENS_DB));
                let goes_on = self.open.zip(h.pitch).is_some_and(|(o, p)| (o - p).abs() < 1.5);
                h.pitch = h.pitch.filter(|p| sung(*p, if goes_on { CLOSES_DB } else { OPENS_DB }));
                self.open = h.pitch;
            }
            let second = begins + (middle as i64 + by) as f64 / RATE as f64;
            // (the first moments of a stretch wait until it is long enough)
            match self.waiting.len() {
                n if n < LEAST && h.pitch.is_some() && self.place.is_some() => {
                    self.waiting.push((second, h));
                    if n + 1 == LEAST {
                        self.waiting.iter().for_each(|w| out(w.0, w.1));
                    }
                }
                n => {
                    if h.pitch.is_none() {
                        if n < LEAST {
                            self.waiting.iter().for_each(|w| out(w.0, Heard { pitch: None, other: None, ..w.1 }));
                        }
                        self.waiting.clear();
                    }
                    out(second, h);
                }
            }
        }
    }
}

/// How many samples after the beginning of `song` the microphone's sound `heard` fits it best
/// (None: it is not in there).
fn arrives(heard: &[f32], song: &[f32]) -> Option<usize> {
    let reach = song.len().checked_sub(heard.len())?;
    let n = song.len().next_power_of_two();
    let mut fft = Fft::new(n);
    let (mut a, mut b) = (vec![C32::default(); n / 2 + 1], vec![C32::default(); n / 2 + 1]);
    let mut x = vec![0.0; n];
    x[..heard.len()].copy_from_slice(heard);
    fft.forward(&mut x, &mut a);
    x.fill(0.0);
    x[..song.len()].copy_from_slice(song);
    fft.forward(&mut x, &mut b);
    // every frequency that small loudspeakers play well counts the same
    let bin = |hz: usize| hz * n / RATE as usize;
    for (k, (b, a)) in b.iter_mut().zip(&a).enumerate() {
        let c = *b * a.conj();
        let much = c.norm();
        *b = if (bin(300)..bin(6000)).contains(&k) && much > 0.0 { c / much } else { C32::default() };
    }
    fft.inverse(&mut b, &mut x);
    // (their own colour spreads it over half a millisecond)
    const SPREAD: usize = 11;
    let mut all: Vec<f32> = Vec::with_capacity(reach + 1);
    let mut sum: f32 = x[..SPREAD.min(reach + 1)].iter().map(|v| v * v).sum();
    for i in 0..=reach {
        all.push(sum);
        sum += x.get(i + SPREAD).filter(|_| i + SPREAD <= reach).map_or(0.0, |v| v * v) - x[i] * x[i];
    }
    let mean = all.iter().sum::<f32>() / all.len() as f32;
    let (best, most) = all.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    (*most > CLEAR * mean).then_some(best + SPREAD / 2)
}

#[cfg(all(test, karaoke_data))]
mod tests {
    use super::*;
    use crate::mic::Clock;
    use crate::pitch::tests::sing;
    use std::time::{Duration, Instant};

    /// (as `sound::late`)
    const LATE_S: f64 = 0.0929;
    /// The song is heard so much later than the clock says.
    const WAY_S: f64 = 0.21;

    fn dice(mut seed: u32) -> impl FnMut() -> f32 {
        move || {
            (seed, _) = seed.wrapping_mul(1_664_525).overflowing_add(1_013_904_223);
            seed as f32 / u32::MAX as f32 - 0.5
        }
    }

    /// A song: three instruments that are plucked, a drum, and the air around them.
    fn song(seconds: f64) -> [Vec<f32>; 2] {
        let line = |notes: [f32; 5], beat: f64| {
            let x = sing(RATE, seconds, move |t| Some(notes[(t / beat) as usize % 5] + 0.1 * (t * 31.0).sin() as f32));
            x.iter().enumerate().map(|(i, v)| v * 2.0 * (-(i as f64 / RATE as f64 % beat) / 0.3).exp() as f32).collect::<Vec<f32>>()
        };
        let (high, low, bass) = (line([67.0, 71.0, 74.0, 72.0, 69.0], 0.43), line([55.0, 59.0, 52.0, 57.0, 62.0], 0.71), line([31.0, 35.0, 28.0, 33.0, 38.0], 0.94));
        let mut dice = dice(7);
        let drum: Vec<f32> = (0..high.len()).map(|i| dice() * (0.03 + 0.6 * (-((i % samples(330)) as f32) / 1500.0).exp())).collect();
        let side = |a: f32, b: f32| (0..high.len()).map(|i| a * high[i] + b * low[i] + bass[i] + drum[i]).collect();
        [side(1.0, 0.3), side(0.2, 1.0)]
    }

    /// What a phone's microphone gets of it: small speakers, one nearer than the other, that bend
    /// it a little, and the table.
    fn leaks(song: &[Vec<f32>; 2]) -> Vec<f32> {
        let way = samples((WAY_S * 1000.0) as usize);
        let bent = |x: f32| (x * 0.6).tanh() / 0.6;
        let mut last = [0.0f32; 2];
        let near: Vec<f32> = (0..song[0].len())
            .map(|i| {
                (0..2).map(|s| {
                    let v = bent(song[s][i]);
                    // (no bass)
                    last[s] += (v - last[s]) * 0.12;
                    (v - last[s]) * [0.8, 1.6][s]
                }).sum()
            })
            .collect();
        let get = |i: usize, by: usize| i.checked_sub(by).map_or(0.0, |i| near[i]);
        (0..near.len()).map(|i| get(i, way) + 0.3 * get(i, way + 31) - 0.2 * get(i, way + 77) + 0.1 * get(i, way + 610)).collect()
    }

    fn tune(t: f64) -> Option<f32> {
        // (three notes and a breath, on none of the song's heights)
        [Some(60.5), Some(64.5), Some(62.5), None][(t / 0.6) as usize % 4]
    }

    /// The line that is heard, with its second of the song.
    fn line(song: &[Vec<f32>; 2], mic: &[f32], jump: Option<f64>) -> (Vec<(f64, Option<f32>)>, Option<f64>) {
        line_by(song, mic, jump, &mut |now| Some(now))
    }

    /// ... where `clock` says at which second the song is.
    fn line_by(song: &[Vec<f32>; 2], mic: &[f32], jump: Option<f64>, clock: &mut dyn FnMut(f64) -> Option<f64>) -> (Vec<(f64, Option<f32>)>, Option<f64>) {
        let played: Arc<Mutex<Played>> = Arc::default();
        let mut leak = Leak::new(played.clone());
        let mut live = Live::new(RATE, crate::heights());
        let mut out: Vec<(f64, Option<f32>)> = vec![];
        let (mut given, mut by) = (0, 0.0);
        let seconds = |n: usize| n as f64 / RATE as f64;
        for (i, x) in mic.chunks(441).enumerate() {
            let now = seconds((i + 1) * 441);
            if by == 0.0 && jump.is_some_and(|j| now >= j) {
                // the song goes on from 100 seconds later, and what was given ahead is not heard
                (by, given) = (100.0, i * 441);
            }
            // the player gives it a second ahead
            while given < song[0].len() && seconds(given) < now + 1.0 {
                let end = (given + 4096).min(song[0].len());
                let both: Vec<f32> = (given..end).flat_map(|i| [song[0][i], song[1][i]]).collect();
                played.lock().unwrap().put(&both, 2, RATE, seconds(given) + by, LATE_S);
                given = end;
            }
            leak.hear(x, clock(now).map(|s| s - LATE_S + by), &mut live, &mut |at, h| {
                while out.last().is_some_and(|o| o.0 >= at) {
                    out.pop();
                }
                out.push((at, h.pitch));
            });
        }
        let found = played.lock().unwrap().found;
        (out.into_iter().map(|(at, p)| (at + LATE_S - if at > 90.0 { 100.0 } else { 0.0 }, p)).collect(), found)
    }

    /// How much of the voice is heard right, and how often anything is heard in its pauses.
    fn right(line: &[(f64, Option<f32>)], from: f64) -> (f32, f32) {
        let share = |all: Vec<bool>| all.iter().filter(|b| **b).count() as f32 / all.len().max(1) as f32;
        // (not where a note begins or ends)
        let clear = |t: f64| (0.12..0.48).contains(&(t % 0.6)) && t > from;
        let sung = line.iter().filter(|l| clear(l.0)).filter_map(|l| tune(l.0).map(|p| l.1.is_some_and(|h| (h - p).abs() < 0.4)));
        let still = line.iter().filter(|l| clear(l.0) && tune(l.0).is_none()).map(|l| l.1.is_some());
        (share(sung.collect()), share(still.collect()))
    }

    /// The microphone hears both, in a quiet room.
    fn with(a: &[f32], b: &[f32]) -> Vec<f32> {
        let mut dice = dice(11);
        a.iter().zip(b).map(|(a, b)| a + b + dice() * 0.002).collect()
    }

    #[test]
    fn the_song_from_the_phones_own_speakers_is_not_singing() {
        let song = song(12.0);
        let leak = leaks(&song);
        let (voice, nobody) = (sing(RATE, 12.0, tune), vec![0.0; song[0].len()]);
        // (the song is far louder in the microphone than the singer)
        let loud = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
        assert!(loud(&leak) > 3.5 * loud(&voice), "{}", loud(&leak) / loud(&voice));
        let voiced = |l: &[(f64, Option<f32>)]| l.iter().filter(|l| l.1.is_some()).count() as f32 / l.len() as f32;
        // nobody sings: as it is, the song would be taken for singing
        let (raw, none) = line(&[nobody.clone(), nobody.clone()], &with(&leak, &nobody), None);
        assert!(voiced(&raw) > 0.5 && none.is_none(), "{} {none:?}", voiced(&raw));
        let (heard, found) = line(&song, &with(&leak, &nobody), None);
        assert!(voiced(&heard) < 0.03, "{}", voiced(&heard));
        assert!(found.is_some_and(|f| (f - WAY_S).abs() < 0.005), "{found:?}");
        // somebody sings, from the first second on
        let (heard, _) = line(&song, &with(&leak, &voice), None);
        let (sung, still) = right(&heard, 0.5);
        assert!(sung > 0.85 && still < 0.05, "{sung} {still}");
        // the song goes on somewhere else, and nothing of it has to be learned anew
        let (heard, _) = line(&song, &with(&leak, &voice), Some(7.2));
        let after: Vec<_> = heard.iter().filter(|h| h.0 > 7.2 + WAY_S && h.0 < 10.0).copied().collect();
        let (sung, still) = right(&after, 0.0);
        assert!(after.len() > 200 && sung > 0.85 && still < 0.05, "{} {sung} {still}", after.len());
        assert!(heard.windows(2).all(|w| w[1].0 > w[0].0));
    }

    /// Wireless headphones, and some phones' own speakers, take the song in large pieces, and the
    /// player only knows of those.
    #[test]
    fn the_singer_is_heard_where_the_speakers_take_large_pieces() {
        let song = song(8.0);
        let voice = sing(RATE, 8.0, tune);
        let loud = leaks(&song);
        for (piece, mic) in [(0.3, with(&voice, &vec![0.0; voice.len()])), (0.2, with(&loud, &voice))] {
            let began = Instant::now();
            let mut told = Clock::new();
            let mut pictures = 0;
            let mut clock = |now: f64| {
                while pictures as f64 * 0.033 <= now {
                    let t = pictures as f64 * 0.033;
                    told.tell(((t / piece).floor() + 0.5) * piece, began + Duration::from_secs_f64(t), true);
                    pictures += 1;
                }
                told.song(began + Duration::from_secs_f64(now))
            };
            let (heard, _) = line_by(&song, &mic, None, &mut clock);
            let (sung, still) = right(&heard, 1.0);
            let many = heard.iter().filter(|h| h.0 > 1.0).count();
            assert!(many > 550 && sung > 0.9 && still < 0.1, "{piece}: {many} {sung} {still}");
        }
    }

    #[test]
    fn with_headphones_the_microphone_is_left_as_it_is() {
        let song = song(8.0);
        let voice = sing(RATE, 8.0, tune);
        let alone = with(&voice, &vec![0.0; voice.len()]);
        let (heard, found) = line(&song, &alone, None);
        let (sung, still) = right(&heard, 0.0);
        assert!(found.is_none() && sung > 0.95 && still < 0.05, "{found:?} {sung} {still}");
        // plugged in while the song plays: what was learned takes nothing away from the voice
        let leak = leaks(&song);
        let mut mic = with(&leak, &voice);
        mic[samples(4000)..].copy_from_slice(&alone[samples(4000)..]);
        let (heard, _) = line(&song, &mic, None);
        let (sung, still) = right(&heard, 4.6);
        assert!(sung > 0.9 && still < 0.05, "{sung} {still}");
    }
}
