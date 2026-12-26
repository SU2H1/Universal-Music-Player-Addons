//! When each word of the lyrics is sung: Whisper (OpenAI, MIT licence), its "base" size, is
//! given a stretch of the singer's voice and the lines that are sung in it, once in words and
//! once letter by letter.  Where it looks in the sound while it reads them says how likely each
//! letter begins at each moment, and the best way through all of them, one after another, says
//! when (`way`).  It is not asked what is sung; the lyrics say that.  data/speech.bin holds its
//! weights and words (prepare.py).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use matrixmultiply::sgemm;
use realfft::RealFftPlanner;

use crate::melody::Sounds;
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
/// The heads of the word layers that look at the word being sung (layer, head), and how much each
/// counts.  OpenAI's list has eight for speech; in song these are better, chosen from all 48.
const LOOKING: [(usize, usize, f32); 3] = [(0, 5, 1.0), (3, 0, 1.0), (4, 2, 2.0)];
/// ... and those that look at the letter being sung when the text is given letter by letter.
const LETTERS: [(usize, usize, f32); 2] = [(0, 5, 1.0), (4, 2, 1.0)];
/// The longest stretch it hears at once, and what it hears before and after the lines in it.
const STRETCH: f64 = 28.0;
const AROUND: f64 = 0.5;
/// How bright the network's look at a letter, and at the word it is in, is from one moment to
/// another after the letter begins (before it, below 0), and how much each says that it begins
/// there.  From the 7,300 words of 28 songs: where a word begins, the look is at its brightest for
/// a tenth of a second and gone after three, however long its last sound is held.
const LETTER: [(isize, isize, f32); 2] = [(-8, -3, -0.5), (-1, 5, 1.7)];
const WORD: [(isize, isize, f32); 3] = [(-12, -4, -1.2), (-1, 5, 2.0), (5, 15, 0.75)];
/// ... and at a letter that is a syllable (kana, kanji, hangul), which is looked at later and for
/// longer: from the 5,100 of 23 Japanese songs.
const SYLLABLE: [(isize, isize, f32); 2] = [(-8, -1, -1.0), (1, 9, 1.3)];
const SYLLABLES: [(isize, isize, f32); 3] = [(-12, -1, -0.55), (1, 9, 1.05), (9, 20, 0.5)];
/// What a look at it says in each of its first moments, if it lasts so long.
const YOUNG: usize = 15;
const SUNG: f32 = 0.07;
/// A line is expected at the file's time: so many moments from it cost 1.
const NEAR: f32 = 8.0;
/// What each moment costs a letter while the voice is silent, a consonant, and a vowel (next to
/// nothing: it may be held).
const SILENCE: f32 = 0.2;
const SHORT: f32 = 0.05;
const HELD: f32 = 0.02;
/// What a pause between two words of a line costs, however long it is.
const PAUSE: f32 = 5.0;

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
}

/// A letter of a line as the network reads it when it gets them one by one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Letter {
    /// Its number to the network.
    word: usize,
    /// How many of the characters that are sung come before it (None: it is no letter, or the rest
    /// of one that is several of the network's words).
    at: Option<usize>,
    /// Whether a sound of its own begins with it: a word, a kana.
    begins: bool,
    /// Whether it is a syllable by itself: a kana, a kanji.
    syllable: bool,
    /// Whether it is over quickly, as most consonants are.
    short: bool,
}

/// What the way through the lyrics goes over, one after another.
#[derive(Clone, Debug)]
enum Step {
    /// Before each line and behind the last one, and with a `cost` before each word: it may be
    /// left out.
    Rest { cost: f32 },
    /// For each moment, what speaks for the letter beginning there, and for it being sung there
    /// (empty: that says nothing); and what each moment costs it.
    Letter { begins: Vec<f32>, sung: Vec<f32>, cost: f32 },
}

/// The moment at which each letter begins on the best way through all the steps (nothing where
/// they have no room); `quiet` is how quiet each moment is.
fn way(steps: &[Step], quiet: &[f32]) -> Vec<Option<usize>> {
    let moments = quiet.len();
    let sums = |x: &mut dyn Iterator<Item = f32>| -> Vec<f32> { std::iter::once(0.0).chain(x.scan(0.0, |s, v| { *s += v; Some(*s) })).collect() };
    // how good the best way is on which all steps so far are over at each moment, and where the
    // last of them began on it
    let mut over = vec![f32::NEG_INFINITY; moments + 1];
    over[0] = 0.0;
    let mut began: Vec<Vec<usize>> = Vec::with_capacity(steps.len());
    for step in steps {
        let mut from = vec![0; moments + 1];
        match step {
            Step::Rest { cost } => {
                let (mut best, mut of) = (f32::NEG_INFINITY, 0);
                for t in 0..=moments {
                    from[t] = t;
                    if best > over[t] {
                        (over[t], from[t]) = (best, of);
                    } else if over[t] - cost > best {
                        (best, of) = (over[t] - cost, t);
                    }
                }
            }
            Step::Letter { begins, sung, cost } => {
                let costs = sums(&mut quiet.iter().map(|q| SILENCE * q + cost));
                let says = sums(&mut (0..moments).map(|t| sung.get(t).copied().unwrap_or(0.0)));
                let young = if sung.is_empty() { 1 } else { YOUNG };
                let enters: Vec<f32> = (0..moments).map(|t| over[t] + begins[t] + costs[t] - says[t]).collect();
                let (mut old, mut of) = (f32::NEG_INFINITY, 0);
                over[0] = f32::NEG_INFINITY;
                for t in 1..=moments {
                    // (what is older says nothing more)
                    if let Some(e) = t.checked_sub(young).filter(|e| enters[*e] + says[t] > old) {
                        (old, of) = (enters[e] + says[t], e);
                    }
                    (over[t], from[t]) = (old, of);
                    for (e, enters) in enters.iter().enumerate().take(t).skip((t + 1).saturating_sub(young)) {
                        if enters + says[t] > over[t] {
                            (over[t], from[t]) = (enters + says[t], e);
                        }
                    }
                    over[t] -= costs[t];
                }
            }
        }
        began.push(from);
    }
    let mut out = vec![None; steps.len()];
    if over[moments] > f32::NEG_INFINITY {
        let mut t = moments;
        for ((step, from), out) in steps.iter().zip(&began).zip(&mut out).rev() {
            t = from[t];
            *out = matches!(step, Step::Letter { .. }).then_some(t);
        }
    }
    out
}

/// How much of a look there is at each moment: what is twice as bright says less than twice as much.
fn seen(row: &[f32]) -> Vec<f32> {
    row.iter().map(|v| v.signum() * (v.abs() / 2.0).ln_1p()).collect()
}

/// How much the looks at something say, at each moment, that it begins there.
fn begins(seen: &[f32], parts: &[(isize, isize, f32)]) -> Vec<f32> {
    let mut sum = vec![0.0f32];
    sum.extend(seen.iter().scan(0.0, |s, v| {
        *s += v;
        Some(*s)
    }));
    let at = |t: isize| sum[t.clamp(0, seen.len() as isize) as usize];
    (0..seen.len() as isize).map(|t| parts.iter().map(|(a, b, much)| much * (at(t + b) - at(t + a)) / (b - a) as f32).sum()).collect()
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
        let (mut words, mut at, mut before) = (vec![], vec![], 0);
        for p in parts(&whole) {
            for (n, i) in self.split(p) {
                words.push(n);
                at.push(whole.split_at_checked(before + i).map(|(before, word)| {
                    let spaces = word.chars().take_while(|c| *c == ' ').count();
                    (before.chars().count() + spaces).saturating_sub(1)
                }));
            }
            before += p.len();
        }
        Read { words, at }
    }

    /// The letters of what is sung in a line, for the network one by one.
    fn letters(&self, sung: impl Iterator<Item = char>) -> Vec<Letter> {
        let asian = |c: char| matches!(c, '\u{3041}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}');
        let mut out = vec![];
        let mut before = ' ';
        for (i, c) in sung.enumerate() {
            if !c.is_whitespace() {
                let letter = c.is_alphanumeric();
                let syllable = asian(c);
                let own = if syllable { !"ぁぃぅぇぉゃゅょゎァィゥェォャュョヮー".contains(c) } else { asian(before) || !(before.is_alphanumeric() || "'’".contains(before)) };
                let short = "bcdfghjklmnpqrstvwxzçñßбвгджзйклмнпрстфхцчшщъь".contains(c.to_lowercase().next().unwrap_or(c));
                // (a word has its space before it; Japanese has none between words)
                let space = before.is_whitespace() && (c.len_utf8() < 3 || i == 0);
                let cut = self.split(&if space { format!(" {c}") } else { c.to_string() });
                // (a space that is a word by itself is not the letter yet)
                let first = (space && cut.get(1).is_some_and(|w| w.1 == 1)) as usize;
                out.extend(cut.iter().enumerate().map(|(k, w)| Letter { word: w.0, at: (letter && k == first).then_some(i), begins: own, syllable, short }));
            }
            before = c;
        }
        out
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
    fn look(&self, words: &[usize], heard: &[f32], heads: &[(usize, usize, f32)]) -> Vec<f32> {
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
            let mut seen: Vec<(usize, f32, Vec<f32>)> = heads.iter().filter(|h| h.0 == l).map(|h| (h.1, h.2, vec![0.0; n * m])).collect();
            let y = sound.run(&norm.run(&x), heard, false, &mut |h, from, rows| {
                if let Some(o) = seen.iter_mut().find(|o| o.0 == h) {
                    o.2[from * m..][..rows.len()].copy_from_slice(rows);
                }
            });
            add(&mut x, &y);
            layer.rest(&mut x);
            for (_, counts, a) in seen {
                let a: Vec<f32> = a.chunks_exact(m).flat_map(calm).collect();
                for t in 0..m {
                    let of = |f: &dyn Fn(f32) -> f32| (0..n).map(|w| f(a[w * m + t])).sum::<f32>() / n as f32;
                    let mean = of(&|v| v);
                    let by = counts / (of(&|v| (v - mean) * (v - mean)).sqrt() + 1e-9);
                    (0..n).for_each(|w| out[w * m + t] += (a[w * m + t] - mean) * by);
                }
            }
        }
        out
    }

    /// When the letters of some lines are sung, for each line in their order: `voice` is the
    /// singer alone at `RATE`, `sounds` what it says about where words begin.  Lines are empty
    /// where nothing is known.
    pub fn words(&self, voice: &[f32], sounds: &Sounds, lines: &[Asked], stop: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Vec<Said> {
        let top = voice.iter().fold(1e-6f32, |a, v| a.max(v.abs()));
        let all: String = lines.iter().map(|l| l.text.as_str()).collect();
        let before = [START, language(&all), TRANSCRIBE, NO_TIMES];
        let read: Vec<Read> = lines.iter().map(|l| self.line(&l.text)).collect();
        let letters: Vec<Vec<Letter>> = lines.iter().map(|l| self.letters(l.sung.iter().map(|c| c.0))).collect();
        // the lines it hears together, and the first one of them that is asked for: where the line
        // before is sung in the same stretch it is among them, or its words would be taken for this one's
        struct Group {
            lines: std::ops::Range<usize>,
            own: usize,
            from: f64,
        }
        let long = |r: std::ops::Range<usize>| before.len() + r.map(|i| read[i].words.len().max(letters[i].len())).sum::<usize>();
        let mut groups: Vec<Group> = vec![];
        for (i, l) in lines.iter().enumerate() {
            match groups.last_mut() {
                Some(g) if l.to - g.from < STRETCH && long(g.lines.start..i + 1) < WORDS => g.lines.end = i + 1,
                _ => {
                    let known = i.checked_sub(1).filter(|k| lines[*k].to > l.from - AROUND && l.to - lines[*k].file < STRETCH && long(*k..i + 1) < WORDS);
                    let from = known.map_or(l.from, |k| lines[k].file);
                    groups.push(Group { lines: known.unwrap_or(i)..i + 1, own: i, from: (from - AROUND).max(0.0) });
                }
            }
        }
        let hear = |group: &Group| -> Option<Vec<Said>> {
            let (g, from) = (group.lines.clone(), group.from);
            let to = (lines[g.end - 1].to + AROUND).min(from + MOMENTS as f64 / PER_S);
            let moments = (((to - from) * PER_S) as usize).min(MOMENTS);
            let place = |t: f64| ((t * RATE as f64) as usize).min(voice.len());
            let x: Vec<f32> = voice[place(from)..place(to).max(place(from))].iter().map(|v| v / top).collect();
            let heard = self.hear(&x, stop)?;
            let full = |own: &mut dyn Iterator<Item = usize>| -> Vec<usize> { before.iter().copied().chain(own.take(WORDS - before.len() - 1)).chain([END]).collect() };
            let words = full(&mut read[g.clone()].iter().flat_map(|r| r.words.iter().copied()));
            let single = full(&mut letters[g.clone()].iter().flatten().map(|l| l.word));
            let (by_words, by_letters) = (self.look(&words, &heard, &LOOKING), self.look(&single, &heard, &LETTERS));
            // what the voice itself says, for each moment (the most of its steps)
            let most = |x: &[f32], a: usize, b: usize, least: f32| {
                let place = |t: usize| ((from + t as f64 / PER_S) / sounds.step).round() as usize;
                x.get(place(a)..place(b).min(x.len())).unwrap_or_default().iter().copied().fold(least, f32::max)
            };
            let new: Vec<f32> = (0..moments).map(|t| most(&sounds.begin, t.saturating_sub(1), t + 2, -3.0)).collect();
            let quiet: Vec<f32> = (0..moments).map(|t| most(&sounds.quiet, t, t + 1, 0.0)).collect();
            // the way: a rest, the letters of the first line, a rest, those of the second ...
            let (mut steps, mut found) = (vec![], vec![]);
            let (mut word, mut letter) = (before.len(), before.len());
            for i in g.clone() {
                steps.push(Step::Rest { cost: 0.0 });
                found.push(None);
                let mut last = None;
                for l in &letters[i] {
                    if let Some(at) = l.at.filter(|_| letter + 1 < single.len()) {
                        // (the word it is in, which speaks for its first letter)
                        let of = read[i].at.iter().rposition(|a| a.is_some_and(|a| a <= lines[i].sung[at].1)).filter(|of| word + of + 1 < words.len());
                        let (alone, whole) = if l.syllable { (&SYLLABLE[..], &SYLLABLES[..]) } else { (&LETTER[..], &WORD[..]) };
                        let mut sung = seen(&by_letters[letter * MOMENTS..][..moments]);
                        let mut row = begins(&sung, alone);
                        if let Some(of) = of {
                            let of_word = seen(&by_words[(word + of) * MOMENTS..][..moments]);
                            if last != Some(of) || l.begins && !l.syllable {
                                add(&mut row, &begins(&of_word, whole));
                            }
                            add(&mut sung, &of_word);
                        }
                        if l.begins {
                            add(&mut row, &new);
                        }
                        if last.is_none() {
                            let want = ((lines[i].file - from) * PER_S) as f32;
                            row.iter_mut().enumerate().for_each(|(t, r)| *r -= (t as f32 - want).abs() / NEAR);
                        } else if l.begins {
                            steps.push(Step::Rest { cost: PAUSE });
                            found.push(None);
                        }
                        // (a line's first is not held to what comes after its beginning)
                        if l.syllable && last.is_some() {
                            sung.iter_mut().for_each(|v| *v *= SUNG);
                        } else {
                            sung.clear();
                        }
                        last = of.or(Some(usize::MAX));
                        steps.push(Step::Letter { begins: row, sung, cost: if l.short { SHORT } else if l.syllable { 0.0 } else { HELD } });
                        found.push(Some((i, at)));
                    }
                    letter += 1;
                }
                word += read[i].words.len();
            }
            steps.push(Step::Rest { cost: 0.0 });
            let mut out = vec![Said::new(); g.len()];
            for (t, (i, at)) in way(&steps, &quiet).into_iter().zip(found).filter_map(|(t, f)| Some((t?, f?))) {
                out[i - g.start].push((at, from + t as f64 / PER_S));
            }
            Some(out.split_off(group.own - g.start))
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
                            f[g.own..g.lines.end].clone_from_slice(&said);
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

    /// What speaks for a letter at some moments of 200, and nothing at the others.
    fn letter(says: &[(usize, f32)], cost: f32) -> Step {
        let mut begins = vec![0.0; 200];
        says.iter().for_each(|(t, v)| begins[*t] = *v);
        Step::Letter { begins, sung: vec![], cost }
    }

    #[test]
    fn the_letters_of_a_line_keep_their_order() {
        let rest = || Step::Rest { cost: 0.0 };
        let steps = [rest(), letter(&[(5, 3.0), (60, 4.0)], 0.0), letter(&[(20, 3.0)], 0.0), letter(&[(12, 2.0), (30, 1.5)], 0.0), rest()];
        // (the first one is heard best at 60, and the third at 12, but the second is sung at 20)
        assert_eq!(way(&steps, &[0.0; 200]), [None, Some(5), Some(20), Some(30), None]);
        // more letters than moments
        assert_eq!(way(&[letter(&[], 0.0), letter(&[], 0.0), letter(&[], 0.0)], &[0.0; 2]), [None, None, None]);
    }

    #[test]
    fn a_word_may_wait_for_its_time() {
        // "you ... yes": a second and a half of silence between them; what may be the second word
        // right after the first is not as clear as the one after it
        let mut quiet = [0.0; 200];
        quiet[20..95].fill(1.0);
        let words = |pause: Option<f32>| {
            let rest = |cost| Step::Rest { cost };
            let steps: Vec<Step> = [rest(0.0), letter(&[(3, 5.0)], HELD)].into_iter().chain(pause.map(rest)).chain([letter(&[(14, 1.0), (96, 7.5)], HELD), rest(0.0)]).collect();
            way(&steps, &quiet).into_iter().flatten().collect::<Vec<_>>()
        };
        assert_eq!(words(Some(PAUSE)), [3, 96]);
        // (without the rest between them it pulls the first one along)
        assert_eq!(words(None), [95, 96]);
    }

    #[test]
    fn a_syllable_is_where_it_is_looked_at() {
        // two moments speak for it; at the second one the network goes on looking at it
        let mut sung = vec![-0.5; 200];
        sung[80..92].fill(1.0);
        let mut begins = vec![0.0; 200];
        (begins[30], begins[80]) = (1.0, 1.0);
        let steps = [Step::Rest { cost: 0.0 }, Step::Letter { begins, sung, cost: 0.0 }, Step::Rest { cost: 0.0 }];
        assert_eq!(way(&steps, &[0.0; 200]), [None, Some(80), None]);
    }

    #[test]
    fn a_letter_begins_where_the_look_at_it_begins() {
        let mut look = vec![-0.3; 100];
        look[40..45].fill(6.0);
        look[45..70].fill(1.0);
        let seen = seen(&look);
        assert!(seen[40] < 6.0 && seen[40] > seen[50] && seen[10] < 0.0, "{seen:?}");
        for (parts, least, most) in [(&LETTER[..], 39, 42), (&WORD[..], 39, 42), (&SYLLABLE[..], 36, 41), (&SYLLABLES[..], 36, 41)] {
            let says = begins(&seen, parts);
            let best = (0..100).max_by(|a, b| says[*a].total_cmp(&says[*b])).unwrap();
            assert!((least..=most).contains(&best), "{best}");
        }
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
        assert!(speech.pieces.len() == TEXT);
        // letter by letter: which of them begin a word or a syllable, and which are soon over
        let letters = speech.letters("it's きょう!".chars());
        let of = |what: &dyn Fn(&Letter) -> bool| letters.iter().filter(|l| what(l)).filter_map(|l| l.at).collect::<Vec<_>>();
        assert_eq!(of(&|_| true), [0, 1, 3, 5, 6, 7]);
        assert_eq!((of(&|l| l.begins), of(&|l| l.syllable), of(&|l| l.short)), (vec![0, 5, 7], vec![5, 6, 7], vec![1, 3]));
        // stopped, it says nothing; a line without letters gets no words
        let line = |from, to, text: &str| Asked { from, file: from, to, text: text.to_string(), sung: text.chars().zip(0..).collect() };
        let lines = [line(1.0, 3.0, "Hello there"), line(4.0, 6.0, "")];
        let sounds = Sounds { begin: vec![], quiet: vec![], step: 0.01 };
        assert_eq!(speech.words(&x, &sounds, &lines, &AtomicBool::new(true), &|_| {}), [vec![], vec![]]);
        // each letter has a moment, one after another, around the line's time
        let said = speech.words(&x, &sounds, &lines, &AtomicBool::new(false), &|_| {});
        assert_eq!(said[0].iter().map(|s| s.0).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 6, 7, 8, 9, 10]);
        assert!(said[0].windows(2).all(|w| w[0].1 < w[1].1) && said[0][0].1 >= 0.5 && said[0][9].1 <= 3.5, "{said:?}");
        assert!(said[1].is_empty());
    }
}
