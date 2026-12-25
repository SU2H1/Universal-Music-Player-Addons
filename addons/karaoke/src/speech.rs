//! When each word of the lyrics is sung: Whisper (OpenAI, MIT licence), its "base" size, is
//! given a stretch of the singer's voice and the words that are sung in it, and where it looks
//! in the sound while it reads each word says when that word is sung.  It is not asked what is
//! sung; the lyrics say that.  data/speech.bin holds its weights and words (prepare.py).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use matrixmultiply::sgemm;
use realfft::RealFftPlanner;

use crate::words::{Asked, Said};

/// The network hears mono sound at this rate.
pub const RATE: usize = 16_000;
const MAGIC: &[u8] = b"UMPKSPE1";
/// Its spectrum: samples of a transform and between two of them, and bands.
const FFT: usize = 400;
const HOP: usize = 160;
const BANDS: usize = 80;
/// The numbers it keeps for each moment or word, and the heads that share them.
const DEEP: usize = 512;
const HEADS: usize = 8;
const EACH: usize = DEEP / HEADS;
const WIDE: usize = 4 * DEEP;
/// Its layers for the sound, those for the words that are needed (of six), and the moments
/// and words it can hold.
const HEARS: usize = 6;
const READS: usize = 5;
const MOMENTS: usize = 1500;
const WORDS: usize = 448;
/// Moments in a second.
const PER_S: f64 = 50.0;
/// Its words, of which the first `TEXT` are pieces of text.
const VOCABULARY: usize = 51_865;
const TEXT: usize = 50_257;
const TOGETHER: usize = 32;
const END: usize = 50_257;
const START: usize = 50_258;
const TRANSCRIBE: usize = 50_359;
const NO_TIMES: usize = 50_363;
/// The heads of the word layers that look at the word being sung (layer, head).  OpenAI's list
/// has eight for speech; in song these two are better: chosen from all 48 on 17 songs, they
/// put 90 % of the words of 29 other songs (11 of them Japanese) within 0.2 s, where those
/// eight put 78 %, and they are neither early nor late.
const LOOKING: [(usize, usize); 2] = [(3, 0), (4, 2)];
/// The longest stretch it hears at once, and what it hears before and after the lines in it.
const STRETCH: f64 = 28.0;
const AROUND: f64 = 0.5;
/// A line may begin this much before its time.
const EARLY: f64 = 0.5;
/// Each word that is missing at its beginning may be this much before the next one, and not
/// sooner than this after the last word of the line before.
const WORD: f64 = 0.7;
const BETWEEN: f64 = 0.2;
/// Words heard sooner than this before the file's time are looked for at that time too, and
/// belong there when they are heard this much as clearly.
const NEAR: f64 = 0.25;
const CLEAR: f32 = 0.8;
/// For a comma the network looks at the pause after a word, or at any other pause: that tells
/// where the words are, but counts for so much less than they do.
const COMMA: f32 = 0.5;

/// Weights in one byte each: `rows` (one for each number that comes out) by `columns`.
struct Grid {
    rows: usize,
    columns: usize,
    scales: Vec<f32>,
    q: &'static [u8],
}

impl Grid {
    fn floats(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.q.len());
        for (row, s) in self.q.chunks_exact(self.columns).zip(&self.scales) {
            out.extend(row.iter().map(|q| (*q as f32 - 128.0) * s));
        }
        out
    }
}

struct Dense {
    weights: Grid,
    bias: Vec<f32>,
}

impl Dense {
    /// `x`: a row of `columns` for each moment.
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let (rows, columns) = (self.weights.rows, self.weights.columns);
        let n = x.len() / columns;
        let w = self.weights.floats();
        let mut out = vec![0.0f32; n * rows];
        if !self.bias.is_empty() {
            out.chunks_exact_mut(rows).for_each(|r| r.copy_from_slice(&self.bias));
        }
        // SAFETY: x is n × columns, w rows × columns (read across), out n × rows
        unsafe {
            sgemm(n, columns, rows, 1.0, x.as_ptr(), columns as isize, 1, w.as_ptr(), 1, columns as isize, 1.0, out.as_mut_ptr(), rows as isize, 1);
        }
        out
    }
}

struct Norm {
    scale: Vec<f32>,
    bias: Vec<f32>,
}

impl Norm {
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let mut out = x.to_vec();
        for r in out.chunks_exact_mut(DEEP) {
            let mean = sum(r, |v| v) / DEEP as f32;
            let by = 1.0 / (sum(r, |v| (v - mean) * (v - mean)) / DEEP as f32 + 1e-5).sqrt();
            for ((v, s), b) in r.iter_mut().zip(&self.scale).zip(&self.bias) {
                *v = (*v - mean) * by * s + b;
            }
        }
        out
    }
}

struct Attention {
    query: Dense,
    key: Dense,
    /// the values and what is made of them (not in the last layer: only where it looks counts)
    value: Option<(Dense, Dense)>,
}

struct Layer {
    before: Norm,
    own: Attention,
    /// the words' layers look at the sound too
    sound: Option<(Norm, Attention)>,
    /// (not in the last layer)
    rest: Option<(Norm, Dense, Dense)>,
}

pub struct Speech {
    first: Dense,
    second: Dense,
    hears: Vec<Layer>,
    heard: Norm,
    /// what each word is to the network: half a byte for each number, and a scale for each
    /// `TOGETHER` of them
    known: (Vec<f32>, &'static [u8]),
    /// what each place in the text is to it
    places: Grid,
    reads: Vec<Layer>,
    /// the number of each piece of text
    pieces: HashMap<&'static [u8], usize>,
}

/// The sum of `f` of each number, eight at a time.
fn sum(x: &[f32], f: impl Fn(f32) -> f32) -> f32 {
    let mut eight = [0.0f32; 8];
    let (whole, rest) = x.as_chunks::<8>();
    for c in whole {
        for (e, v) in eight.iter_mut().zip(c) {
            *e += f(*v);
        }
    }
    eight.iter().sum::<f32>() + rest.iter().map(|v| f(*v)).sum::<f32>()
}

/// e to the power of `x` (not above 0), to about six digits; written so that many are worked
/// out at once.  Never less than e^-50: with numbers next to nothing the processor is slow.
#[inline(always)]
fn exp(x: f32) -> f32 {
    const ROUND: f32 = 12_582_912.0;
    let z = x.max(-50.0) * std::f32::consts::LOG2_E;
    let whole = z + ROUND;
    let f = z - (whole - ROUND);
    let p = 1.0 + f * (std::f32::consts::LN_2 + f * (0.240_226_5 + f * (0.055_504_11 + f * (0.009_618_13 + f * 0.001_333_36))));
    f32::from_bits((whole.to_bits() << 23).wrapping_add(127 << 23)) * p
}

/// The gate between the two halves of a layer (x times how likely a normal number is below x).
#[inline(always)]
fn gelu(x: f32) -> f32 {
    let a = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * a);
    let above = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4)))) * exp(-a * a) * 0.5;
    x * if x >= 0.0 { 1.0 - above } else { above }
}

fn softmax(x: &mut [f32]) {
    let mut eight = [f32::MIN; 8];
    for c in x.as_chunks::<8>().0 {
        for (e, v) in eight.iter_mut().zip(c) {
            *e = if *v > *e { *v } else { *e };
        }
    }
    let most = eight.iter().chain(x.as_chunks::<8>().1).fold(f32::MIN, |a, b| a.max(*b));
    x.iter_mut().for_each(|v| *v = exp(*v - most));
    let by = 1.0 / sum(x, |v| v);
    x.iter_mut().for_each(|v| *v *= by);
}

impl Attention {
    /// What each row of `x` makes of the rows of `y`; `so_far`: only of those up to its own.
    /// `look` is told where each head looks (head, first row, its rows by those of `y`).
    fn run(&self, x: &[f32], y: &[f32], so_far: bool, look: &mut dyn FnMut(usize, usize, &[f32])) -> Vec<f32> {
        let (n, m) = (x.len() / DEEP, y.len() / DEEP);
        let (q, k) = (self.query.run(x), self.key.run(y));
        let v = self.value.as_ref().map(|v| v.0.run(y));
        let mut out = vec![0.0f32; if v.is_some() { n * DEEP } else { 0 }];
        const ROWS: usize = 96;
        let mut at = vec![0.0f32; ROWS * m];
        for h in 0..HEADS {
            for from in (0..n).step_by(ROWS) {
                let rows = ROWS.min(n - from);
                let at = &mut at[..rows * m];
                // SAFETY: rows of q and k hold DEEP numbers, those of head h begin at h × EACH
                unsafe {
                    let q = q.as_ptr().add(from * DEEP + h * EACH);
                    let k = k.as_ptr().add(h * EACH);
                    sgemm(rows, EACH, m, 1.0 / (EACH as f32).sqrt(), q, DEEP as isize, 1, k, 1, DEEP as isize, 0.0, at.as_mut_ptr(), m as isize, 1);
                }
                for (i, r) in at.chunks_exact_mut(m).enumerate() {
                    let seen = if so_far { from + i + 1 } else { m };
                    softmax(&mut r[..seen]);
                    r[seen..].fill(0.0);
                }
                look(h, from, at);
                if let Some(v) = &v {
                    // SAFETY: as above, and out has n rows of DEEP
                    unsafe {
                        let v = v.as_ptr().add(h * EACH);
                        let out = out.as_mut_ptr().add(from * DEEP + h * EACH);
                        sgemm(rows, m, EACH, 1.0, at.as_ptr(), m as isize, 1, v, DEEP as isize, 1, 0.0, out, DEEP as isize, 1);
                    }
                }
            }
        }
        self.value.as_ref().map_or(vec![], |v| v.1.run(&out))
    }
}

fn add(x: &mut [f32], y: &[f32]) {
    x.iter_mut().zip(y).for_each(|(x, y)| *x += y);
}

impl Layer {
    fn rest(&self, x: &mut [f32]) {
        if let Some((norm, up, down)) = &self.rest {
            let mut wide = up.run(&norm.run(x));
            wide.iter_mut().for_each(|v| *v = gelu(*v));
            add(x, &down.run(&wide));
        }
    }
}

/// The bands of the spectrum: for each, a weight for each bin (Slaney's scale: even up to
/// 1 kHz, then ever wider).
fn bands() -> Vec<f32> {
    let hz = |m: f64| if m < 15.0 { m * 200.0 / 3.0 } else { 1000.0 * ((m - 15.0) * 6.4f64.ln() / 27.0).exp() };
    let top = 15.0 + 27.0 * 8f64.ln() / 6.4f64.ln();
    let p: Vec<f64> = (0..BANDS + 2).map(|i| hz(top * i as f64 / (BANDS + 1) as f64)).collect();
    let bins = FFT / 2 + 1;
    let mut out = vec![0.0; BANDS * bins];
    for (i, b) in out.chunks_exact_mut(bins).enumerate() {
        for (k, b) in b.iter_mut().enumerate() {
            let f = k as f64 * RATE as f64 / FFT as f64;
            let w = ((f - p[i]) / (p[i + 1] - p[i])).min((p[i + 2] - f) / (p[i + 2] - p[i + 1])).max(0.0);
            *b = (w * 2.0 / (p[i + 2] - p[i])) as f32;
        }
    }
    out
}

/// The spectrum of some sound as the network wants it: `BANDS` for each `HOP` samples of
/// `MOMENTS` moments (two for each), silence after its end.
fn spectrum(x: &[f32]) -> Vec<f32> {
    let frames = 2 * MOMENTS;
    let bands = bands();
    let bins = FFT / 2 + 1;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> = (0..FFT).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / FFT as f64).cos()) as f32).collect();
    let (mut input, mut out, mut scratch) = (fft.make_input_vec(), fft.make_output_vec(), fft.make_scratch_vec());
    let half = (FFT / 2) as isize;
    let mut all = vec![1e-10f32.log10(); frames * BANDS];
    for (t, r) in all.chunks_exact_mut(BANDS).enumerate().take(x.len() / HOP + 2) {
        for (i, (v, w)) in input.iter_mut().zip(&window).enumerate() {
            // (the sound before its beginning is its beginning, mirrored)
            let at = ((t * HOP + i) as isize - half).unsigned_abs();
            *v = x.get(at).copied().unwrap_or(0.0) * w;
        }
        let _ = fft.process_with_scratch(&mut input, &mut out, &mut scratch);
        for (v, b) in r.iter_mut().zip(bands.chunks_exact(bins)) {
            let power: f32 = out.iter().zip(b).map(|(c, w)| c.norm_sqr() * w).sum();
            *v = power.max(1e-10).log10();
        }
    }
    let top = all.iter().fold(f32::MIN, |a, b| a.max(*b)) - 8.0;
    all.iter_mut().for_each(|v| *v = (v.max(top) + 4.0) / 4.0);
    all
}

/// Three moments beside each other for each `step`th one, as the first two layers read them:
/// `x` has `deep` numbers for each moment.
fn threes(x: &[f32], deep: usize, step: usize) -> Vec<f32> {
    let n = x.len() / deep;
    let mut out = vec![0.0f32; n.div_ceil(step) * deep * 3];
    for (t, o) in out.chunks_exact_mut(deep * 3).enumerate() {
        for i in 0..3 {
            if let Some(from) = (t * step + i).checked_sub(1).filter(|f| *f < n) {
                // (the weights are by input, then moment)
                for (o, v) in o[i..].iter_mut().step_by(3).zip(&x[from * deep..][..deep]) {
                    *o = *v;
                }
            }
        }
    }
    out
}

/// The middle one of each seven numbers in a row (the ends count as going on as they are).
fn calm(x: &[f32]) -> Vec<f32> {
    let n = x.len() as isize;
    (0..n)
        .map(|i| {
            let mut w: [f32; 7] = std::array::from_fn(|k| x[(i + k as isize - 3).clamp(0, n - 1) as usize]);
            w.sort_by(f32::total_cmp);
            w[3]
        })
        .collect()
}

/// The moment each row begins at, when each takes a run of moments and all together take all
/// of them, one after another, where `x` (rows by `moments`) is largest.
fn follow(x: &[f32], moments: usize) -> Vec<usize> {
    let rows = x.len() / moments;
    let mut best = vec![f32::MIN; rows];
    let mut new = vec![false; rows * moments];
    for t in 0..moments {
        for r in (0..rows.min(t + 1)).rev() {
            let stays = best[r];
            let comes = if r > 0 { best[r - 1] } else if t == 0 { 0.0 } else { f32::MIN };
            new[r * moments + t] = comes >= stays;
            best[r] = comes.max(stays) + x[r * moments + t];
        }
    }
    let mut out = vec![0; rows];
    let mut r = rows;
    for t in (0..moments).rev() {
        if new[(r - 1) * moments + t] {
            r -= 1;
            out[r] = t;
            if r == 0 {
                break;
            }
        }
    }
    out
}

/// The parts of a text that the network's words are made of by themselves: words, numbers and
/// marks, each with the space before it.
fn parts(text: &str) -> Vec<&str> {
    let kind = |c: char| if c.is_whitespace() { 0 } else if c.is_alphabetic() { 1 } else if c.is_numeric() { 2 } else { 3 };
    // (the bytes of the characters of one kind that a text begins with)
    let run = |s: &str| {
        let k = s.chars().next().map(kind);
        s.chars().take_while(|c| Some(kind(*c)) == k).map(char::len_utf8).sum::<usize>()
    };
    let mut out = vec![];
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let short = ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"].into_iter().find(|s| rest.starts_with(s));
        let first = run(rest);
        let n = if let Some(s) = short {
            s.len()
        } else if kind(c) != 0 || first == rest.len() {
            first
        } else if first == 1 && c == ' ' {
            1 + run(&rest[1..])
        } else {
            // of several spaces, the last belongs to what follows
            match rest[..first].chars().next_back().map_or(0, char::len_utf8) {
                last if last < first => first - last,
                _ => first,
            }
        };
        let (a, b) = rest.split_at(n);
        out.push(a);
        rest = b;
    }
    out
}

/// One line as the network reads it: its words' numbers, and how many characters of the line
/// come before each (None: it begins inside a character).
struct Read {
    words: Vec<usize>,
    at: Vec<Option<usize>>,
    /// Whether it is sung (a comma is not).
    sung: Vec<bool>,
}

/// A word where one reading of its line has it.
#[derive(Clone, Debug)]
struct Heard {
    /// How many characters of the line come before it.
    at: usize,
    /// The moment it begins at.
    start: usize,
    /// (not the blank that the network reads before a Japanese line)
    sung: bool,
    /// How clearly the network looks at it there.
    clear: f32,
    /// It begins at the very beginning of where the line was looked for, so it is not there, or
    /// it began before.
    crowded: bool,
}

/// A line as the network reads it from the moment `a` to `b`, by where it looks: a row of
/// `MOMENTS` for the word before the line and for each of its own.  How clear its words are is
/// asked `until` a moment.
fn reading(looks: &[f32], line: &Read, a: usize, b: usize, until: usize) -> Vec<Heard> {
    let n = line.words.len();
    if b < a + n + 1 {
        return vec![];
    }
    let row = |(w, row): (usize, &[f32])| -> Vec<f32> {
        let by = if w == 0 || line.sung[w - 1] { 1.0 } else { COMMA };
        row[a..b].iter().map(|v| v * by).collect()
    };
    let begins = follow(&looks.chunks_exact(MOMENTS).take(n + 1).enumerate().flat_map(row).collect::<Vec<f32>>(), b - a);
    let word = |(at, w): (&Option<usize>, usize)| {
        // (words crowded at the very end are not there)
        (begins[w] + n + 1 < b - a + w).then_some(())?;
        let start = a + begins[w];
        let to = begins.get(w + 1).map_or(b, |t| a + t).min(until);
        let clear = looks[w * MOMENTS..][..to].iter().skip(start).fold(f32::MIN, |m, v| m.max(*v));
        Some(Heard { at: (*at)?, start, sung: line.sung[w - 1], clear, crowded: begins[w] <= w })
    };
    line.at.iter().zip(1..).filter_map(word).collect()
}

/// Whether a line belongs at the file's time, although words of it are heard before: `early` has
/// them (heard until that time), and `later` is the line as it is read from that time on.  They
/// do when each is heard there about as clearly, as a sound of its own: what was heard before was
/// something else then (the end of the line before, a choir).
fn is_later(early: &[Heard], later: &[Heard]) -> bool {
    let mut words = early.iter().filter(|e| e.sung).peekable();
    words.peek().is_some() && words.all(|e| {
        let there = later.iter().find(|l| l.sung && l.at == e.at);
        there.is_some_and(|l| l.clear >= CLEAR * e.clear && (!l.crowded || e.clear < CLEAR * l.clear))
    })
}

/// The number of a language the network knows, by how the lyrics are written.
fn language(text: &str) -> usize {
    let any = |r: std::ops::RangeInclusive<char>| text.chars().any(|c| r.contains(&c));
    let of = |i: usize| START + 1 + i;
    if any('\u{3041}'..='\u{30ff}') {
        of(7)
    } else if any('\u{ac00}'..='\u{d7a3}') {
        of(5)
    } else if any('\u{4e00}'..='\u{9fff}') {
        of(1)
    } else if any('\u{0400}'..='\u{04ff}') {
        of(4)
    } else {
        of(0)
    }
}

impl Speech {
    pub fn read(data: &'static [u8]) -> Option<Speech> {
        let mut file = File(data.strip_prefix(MAGIC)?);
        let first = file.dense(DEEP, 3 * BANDS, true)?;
        let second = file.dense(DEEP, 3 * DEEP, true)?;
        let hears = (0..HEARS).map(|_| file.layer(false, false)).collect::<Option<Vec<_>>>()?;
        let heard = file.norm()?;
        let known = (file.floats(VOCABULARY * DEEP / TOGETHER)?, file.take(VOCABULARY * DEEP / 2)?);
        let places = file.grid(WORDS, DEEP)?;
        let reads = (0..READS).map(|i| file.layer(true, i + 1 == READS)).collect::<Option<Vec<_>>>()?;
        let sizes = file.take(TEXT)?;
        let mut pieces = HashMap::with_capacity(TEXT);
        for (i, n) in sizes.iter().enumerate() {
            pieces.insert(file.take(*n as usize)?, i);
        }
        file.0.is_empty().then_some(Speech { first, second, hears, heard, known, places, reads, pieces })
    }

    /// The network's words for one part of a text: its bytes, joined by twos for as long as
    /// there is a word for two together, the most usual first.
    fn split(&self, part: &str) -> Vec<(usize, usize)> {
        let b = part.as_bytes();
        let mut cuts: Vec<usize> = (0..=b.len()).collect();
        let of = |a: usize, z: usize| self.pieces.get(&b[a..z]).copied();
        while let Some((_, i)) = cuts.windows(3).enumerate().filter_map(|(i, w)| of(w[0], w[2]).map(|n| (n, i))).min() {
            cuts.remove(i + 1);
        }
        cuts.windows(2).filter_map(|w| of(w[0], w[1]).map(|n| (n, w[0]))).collect()
    }

    fn line(&self, text: &str) -> Read {
        // (a word in the middle of a text has its space before it)
        let whole = if text.trim().is_empty() { String::new() } else { format!(" {text}") };
        let (mut words, mut at, mut sung, mut before) = (vec![], vec![], vec![], 0);
        for p in parts(&whole) {
            let cut = self.split(p);
            for (k, &(n, i)) in cut.iter().enumerate() {
                let to = cut.get(k + 1).map_or(p.len(), |c| c.1);
                sung.push(p.get(i..to).is_none_or(|t| t.chars().any(char::is_alphanumeric)));
                let i = before + i;
                words.push(n);
                at.push(whole.split_at_checked(i).map(|(before, word)| {
                    let spaces = word.chars().take_while(|c| *c == ' ').count();
                    (before.chars().count() + spaces).saturating_sub(1)
                }));
            }
            before += p.len();
        }
        Read { words, at, sung }
    }

    /// What the network makes of a stretch of sound: `DEEP` numbers for each moment.
    fn hear(&self, x: &[f32], stop: &AtomicBool) -> Option<Vec<f32>> {
        let mut x = self.first.run(&threes(&spectrum(x), BANDS, 1));
        x.iter_mut().for_each(|v| *v = gelu(*v));
        let mut x = self.second.run(&threes(&x, DEEP, 2));
        x.iter_mut().for_each(|v| *v = gelu(*v));
        for (t, r) in x.chunks_exact_mut(DEEP).enumerate() {
            for (i, v) in r.iter_mut().enumerate() {
                let turn = t as f64 * (-(10_000f64.ln()) * (i % (DEEP / 2)) as f64 / (DEEP / 2 - 1) as f64).exp();
                *v += if i < DEEP / 2 { turn.sin() } else { turn.cos() } as f32;
            }
        }
        for l in &self.hears {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let y = l.before.run(&x);
            add(&mut x, &l.own.run(&y, &y, false, &mut |_, _, _| {}));
            l.rest(&mut x);
        }
        Some(self.heard.run(&x))
    }

    /// Where the network looks in what it `heard` while it reads each of `words`: a row of
    /// moments for each, evened out over its heads.
    fn look(&self, words: &[usize], heard: &[f32]) -> Vec<f32> {
        let (n, m) = (words.len(), heard.len() / DEEP);
        let mut x = vec![0.0f32; n * DEEP];
        let places = self.places.floats();
        for ((r, w), p) in x.chunks_exact_mut(DEEP).zip(words).zip(places.chunks_exact(DEEP)) {
            let of = w * DEEP..(w + 1) * DEEP;
            for ((v, p), i) in r.iter_mut().zip(p).zip(of) {
                let q = self.known.1[i / 2] >> (4 * (i % 2)) & 15;
                *v = (q as f32 - 8.0) * self.known.0[i / TOGETHER] + p;
            }
        }
        let mut out = vec![0.0f32; n * m];
        for (l, layer) in self.reads.iter().enumerate() {
            let y = layer.before.run(&x);
            add(&mut x, &layer.own.run(&y, &y, true, &mut |_, _, _| {}));
            let Some((norm, sound)) = &layer.sound else { continue };
            let mut heads: Vec<(usize, Vec<f32>)> = LOOKING.iter().filter(|h| h.0 == l).map(|h| (h.1, vec![0.0; n * m])).collect();
            let y = sound.run(&norm.run(&x), heard, false, &mut |h, from, rows| {
                if let Some(o) = heads.iter_mut().find(|o| o.0 == h) {
                    o.1[from * m..][..rows.len()].copy_from_slice(rows);
                }
            });
            add(&mut x, &y);
            layer.rest(&mut x);
            for (_, a) in heads {
                let a: Vec<f32> = a.chunks_exact(m).flat_map(calm).collect();
                for t in 0..m {
                    let of = |f: &dyn Fn(f32) -> f32| (0..n).map(|w| f(a[w * m + t])).sum::<f32>() / n as f32;
                    let mean = of(&|v| v);
                    let by = 1.0 / (of(&|v| (v - mean) * (v - mean)).sqrt() + 1e-9);
                    (0..n).for_each(|w| out[w * m + t] += (a[w * m + t] - mean) * by);
                }
            }
        }
        out
    }

    /// When the words of some lines are sung, for each line in their order; `voice` is the singer
    /// alone at `RATE`.  Lines are empty where it is not known.
    pub fn words(&self, voice: &[f32], lines: &[Asked], stop: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Vec<Said> {
        let top = voice.iter().fold(1e-6f32, |a, v| a.max(v.abs()));
        let all: String = lines.iter().map(|l| l.text.as_str()).collect();
        let before = [START, language(&all), TRANSCRIBE, NO_TIMES];
        let read: Vec<Read> = lines.iter().map(|l| self.line(&l.text)).collect();
        // the lines it hears together
        let mut groups: Vec<std::ops::Range<usize>> = vec![];
        let mut words = 0;
        for (i, l) in lines.iter().enumerate() {
            words += read[i].words.len();
            match groups.last_mut() {
                Some(g) if l.to - lines[g.start].from < STRETCH && words + before.len() < WORDS => g.end = i + 1,
                _ => {
                    groups.push(i..i + 1);
                    words = read[i].words.len();
                }
            }
        }
        let hear = |g: &std::ops::Range<usize>| -> Option<Vec<Said>> {
            let from = (lines[g.start].from - AROUND).max(0.0);
            let to = (lines[g.end - 1].to + AROUND).min(from + MOMENTS as f64 / PER_S);
            let place = |t: f64| ((t * RATE as f64) as usize).min(voice.len());
            let x: Vec<f32> = voice[place(from)..place(to).max(place(from))].iter().map(|v| v / top).collect();
            let mut words = before.to_vec();
            words.extend(read[g.clone()].iter().flat_map(|r| r.words.iter().copied()).take(WORDS - before.len() - 1));
            words.push(END);
            let looks = self.look(&words, &self.hear(&x, stop)?);
            let moment = |t: f64| (((t - from).max(0.0) * PER_S) as usize).min(MOMENTS);
            let mut first = before.len();
            let mut out: Vec<Said> = vec![];
            for i in g.clone() {
                let (l, r) = (&lines[i], &read[i]);
                let n = r.words.len();
                // (what is before the line is the word before it)
                let rows = first - 1..first + n;
                first += n;
                if n == 0 || rows.end >= words.len() {
                    out.push(vec![]);
                    continue;
                }
                let b = moment(l.to);
                let within = |a: usize, until: usize| reading(&looks[rows.start * MOMENTS..], r, a, b, until);
                // (words crowded at the beginning were not found)
                let found = |a: usize, until: usize| -> Vec<Heard> { within(a, until).into_iter().filter(|w| !w.crowded).collect() };
                let second = |w: &Heard| from + w.start as f64 / PER_S;
                let (near, file) = (moment(l.file - NEAR), moment(l.file));
                let mut said = found(moment(l.from - EARLY), file);
                // a line whose first words are not there is late in the file: they are looked for a
                // little before the first one that is, but not in the line before
                let missing = said.first().map_or(0, |s| r.at.iter().flatten().filter(|at| **at < s.at).count());
                if missing > 0 {
                    let least = out.last().and_then(|o: &Said| o.last()).map_or(0.0, |s| s.1 + BETWEEN);
                    let earlier = found(moment(least.max(second(&said[0]) - WORD * missing as f64)), file);
                    if earlier.len() > said.len() {
                        said = earlier;
                    }
                }
                let early = said.partition_point(|w| w.start < near);
                let later = if early > 0 { within(near, b) } else { vec![] };
                if is_later(&said[..early], &later) {
                    said = later;
                }
                out.push(said.iter().map(|w| (w.at, second(w))).collect());
            }
            Some(out)
        };
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let found: Mutex<Vec<Said>> = Mutex::new(vec![vec![]; lines.len()]);
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let threads = (cores.saturating_sub(1)).clamp(1, 6).min(groups.len());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while let Some(g) = groups.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let Some(said) = hear(g) else { return };
                        if let Ok(mut f) = found.lock() {
                            f[g.clone()].clone_from_slice(&said);
                        }
                        progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f32 / groups.len() as f32);
                    }
                });
            }
        });
        found.into_inner().unwrap_or_default()
    }
}

/// Reads the file from its beginning.
struct File(&'static [u8]);

impl File {
    fn take(&mut self, n: usize) -> Option<&'static [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn floats(&mut self, n: usize) -> Option<Vec<f32>> {
        Some(self.take(4 * n)?.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect())
    }

    fn grid(&mut self, rows: usize, columns: usize) -> Option<Grid> {
        Some(Grid { rows, columns, scales: self.floats(rows)?, q: self.take(rows * columns)? })
    }

    fn dense(&mut self, rows: usize, columns: usize, bias: bool) -> Option<Dense> {
        Some(Dense { weights: self.grid(rows, columns)?, bias: self.floats(if bias { rows } else { 0 })? })
    }

    fn norm(&mut self) -> Option<Norm> {
        Some(Norm { scale: self.floats(DEEP)?, bias: self.floats(DEEP)? })
    }

    fn attention(&mut self, last: bool) -> Option<Attention> {
        let (query, key) = (self.dense(DEEP, DEEP, true)?, self.dense(DEEP, DEEP, false)?);
        let value = if last { None } else { Some((self.dense(DEEP, DEEP, true)?, self.dense(DEEP, DEEP, true)?)) };
        Some(Attention { query, key, value })
    }

    fn layer(&mut self, words: bool, last: bool) -> Option<Layer> {
        let (before, own) = (self.norm()?, self.attention(false)?);
        let sound = if words { Some((self.norm()?, self.attention(last)?)) } else { None };
        let rest = if last { None } else { Some((self.norm()?, self.dense(WIDE, DEEP, true)?, self.dense(DEEP, WIDE, true)?)) };
        Some(Layer { before, own, sound, rest })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_cut_as_the_network_learned_them() {
        assert_eq!(parts(" I'm here, it's 25 o'clock!"), [" I", "'m", " here", ",", " it", "'s", " 25", " o", "'", "clock", "!"]);
        assert_eq!(parts("  two   spaces "), [" ", " two", "  ", " spaces", " "]);
        assert_eq!(parts(" 光る海に、霞む"), [" 光る海に", "、", "霞む"]);
        assert_eq!(parts("a\u{3000}à b"), ["a", "\u{3000}", "à", " b"]);
        assert!(parts("").is_empty());
    }

    #[test]
    fn languages_are_known_by_their_letters() {
        assert_eq!(["Hello", "空へ", "天空", "하늘", "небо"].map(language), [50_259, 50_266, 50_260, 50_264, 50_263]);
    }

    #[test]
    fn the_quick_ways_are_right() {
        for i in 0..400 {
            let x = -(i as f32) / 10.0;
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-5, "{x}");
        }
        for (x, y) in [(-3.0, -0.004_049_7), (-1.0, -0.158_655_3), (0.0, 0.0), (0.5, 0.345_731_2), (2.0, 1.954_499_7)] {
            assert!((gelu(x) - y).abs() < 1e-5, "{x}: {}", gelu(x));
        }
        let mut x: Vec<f32> = (0..19).map(|i| (i * 7 % 19) as f32 / 4.0).collect();
        let all: f32 = x.iter().map(|v| v.exp()).sum();
        let right: Vec<f32> = x.iter().map(|v| v.exp() / all).collect();
        softmax(&mut x);
        assert!(x.iter().zip(&right).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    /// Where the network would look: each row bright from one moment to another, or nowhere.
    fn looks(rows: &[(usize, usize)]) -> Vec<f32> {
        rows.iter().flat_map(|r| (0..MOMENTS).map(|t| if (r.0..r.1).contains(&t) { 9.0 } else { -0.3 })).collect()
    }

    fn a_line(sung: &[bool]) -> Read {
        Read { words: vec![0; sung.len()], at: (0..sung.len()).map(Some).collect(), sung: sung.to_vec() }
    }

    #[test]
    fn words_that_are_not_there_are_not_heard() {
        let starts = |rows: &[(usize, usize)], sung: &[bool]| -> Vec<(usize, usize)> { reading(&looks(rows), &a_line(sung), 10, 200, 200).iter().map(|w| (w.at, w.start)).collect() };
        assert_eq!(starts(&[(0, 20), (40, 50), (90, 95)], &[true; 2]), [(0, 40), (1, 90)]);
        // the last one is sung after what is listened to
        assert_eq!(starts(&[(0, 20), (40, 50), (90, 95), (300, 310)], &[true; 3]), [(0, 40), (1, 90)]);
        // for a comma the network looks at the pause behind the line too, which must not take
        // the last word there
        let mut looks = looks(&[(0, 20), (40, 50), (50, 60), (90, 100)]);
        looks[2 * MOMENTS..][100..112].fill(9.0);
        let said = reading(&looks, &a_line(&[true, false, true]), 10, 200, 200);
        assert_eq!(said.iter().filter(|w| w.sung).map(|w| (w.at, w.start)).collect::<Vec<_>>(), [(0, 40), (2, 90)]);
    }

    #[test]
    fn a_line_begins_before_its_time_only_where_it_is_heard_better() {
        let word = |at, start, clear| Heard { at, start, sung: true, clear, crowded: false };
        // "To you... yes": sung at 0.6, 1.4 seconds before the file's time; nobody sings it there
        let early = [word(0, 30, 9.46), word(3, 42, 9.53)];
        assert!(!is_later(&early, &[word(10, 157, 4.46)]));
        assert!(!is_later(&early, &[Heard { crowded: true, ..word(0, 101, -0.5) }, word(3, 102, 4.32), word(10, 157, 4.46)]));
        // a choir sings before the line, which is as clear at its own time
        assert!(is_later(&[word(0, 100, 9.1), word(5, 120, 9.3)], &[word(0, 190, 9.4), word(5, 205, 9.2)]));
        // a word that began before the file's time and goes on after it began there ...
        let on = [Heard { crowded: true, ..word(0, 100, 9.5) }];
        assert!(!is_later(&[word(0, 80, 9.4)], &on));
        // ... unless nothing of it was heard before
        assert!(is_later(&[word(0, 62, 2.1)], &on));
        // the blank before a Japanese line says nothing here
        let blank = Heard { sung: false, ..word(0, 60, 9.0) };
        assert!(!is_later(std::slice::from_ref(&blank), &[blank.clone(), word(0, 110, 9.0)]));
    }

    #[test]
    fn rows_follow_the_brightest_way() {
        // three words over eight moments, the second one long
        let x = [[2., 1., 0., 0., 0., 0., 0., 0.], [0., 0., 2., 1., 1., 1., 0., 0.], [0., 0., 0., 0., 0., 0., 2., 2.]].concat();
        assert_eq!(follow(&x, 8), [0, 2, 6]);
        // as many moments as words
        assert_eq!(follow(&[0.0; 9], 3), [0, 1, 2]);
        assert_eq!(calm(&[0., 9., 0., 0., 1., 1., 1., 1., 9.]), [0., 0., 0., 1., 1., 1., 1., 1., 9.]);
    }

    /// The numbers OpenAI's own weights give, worked out with NumPy.
    #[cfg(karaoke_data)]
    #[test]
    fn the_network_hears_and_reads() {
        let speech = Speech::read(include_bytes!("../data/speech.bin")).unwrap();
        let near = |a: f32, b: f32, off: f32| assert!((a - b).abs() < off, "{a} is not {b}");
        let x: Vec<f32> = (0..10 * RATE)
            .map(|i| {
                let t = std::f64::consts::TAU * i as f64 / RATE as f64;
                if (i * 2 / RATE).is_multiple_of(2) { (0.5 * (220.0 * t).sin() + 0.25 * (660.0 * t).sin()) as f32 } else { 0.0 }
            })
            .collect();
        let s = spectrum(&x);
        for (t, b, v) in [(10, 5, 1.4128), (10, 60, -0.5872), (40, 14, 0.5043), (2000, 3, -0.5872)] {
            near(s[t * BANDS + b], v, 0.001);
        }
        let heard = speech.hear(&x, &AtomicBool::new(false)).unwrap();
        for (t, i, v) in [(3, 7, -1.9945), (100, 200, -0.6046), (400, 511, 0.1205), (1400, 0, -0.6192)] {
            near(heard[t * DEEP + i], v, 0.1);
        }
        // "Hello there" → the network's own numbers for it, and where they begin
        let read = speech.line("Hello there, 光る");
        assert_eq!(read.words[..3], [2425, 456, 11]);
        assert_eq!(read.at.first(), Some(&Some(0)));
        assert_eq!(read.at[1..3], [Some(6), Some(11)]);
        assert_eq!(read.at.last(), Some(&Some(14)));
        assert_eq!(read.sung[..3], [true, true, false]);
        assert_eq!(read.sung.last(), Some(&true));
        assert!(speech.pieces.len() == TEXT);
        // stopped, it says nothing; a line without letters gets no words
        let line = |from, to, text: &str| Asked { from, file: from, to, text: text.to_string() };
        let lines = [line(0.0, 3.0, "Hello there"), line(4.0, 6.0, "")];
        assert_eq!(speech.words(&x, &lines, &AtomicBool::new(true), &|_| {}), [vec![], vec![]]);
        // (nobody says "Hello there" in this sound)
        assert_eq!(speech.words(&x, &lines, &AtomicBool::new(false), &|_| {}), [vec![], vec![]]);
    }
}
