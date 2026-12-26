//! The lyrics on the screen: the lines of an .lrc file with their readings, each cut into
//! pieces that have a time of their own, so they fill with colour as they are sung.  Word
//! times in the file (`<01:02.34>`) are used where there are any; otherwise each word is
//! looked for in the voice (`speech.rs`), and a line's pieces are laid over the time its voice
//! is heard: where their words were found, and else at the beginnings of sounds near where
//! each piece should be.
//! Lines whose times are wrong in the file are put right first (`align.rs`).

use crate::align::{self, Timed};
use crate::melody::{Melody, Note};
use crate::pitch;
use crate::readings::{is_kana, is_kanji, plain, Dictionary, Run};

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    /// the small reading above it ("" without one)
    pub ruby: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub pieces: Vec<Piece>,
    /// when its syllables begin, in their order (none: only guessed)
    pub syllables: Vec<f64>,
}

/// A line of the file: its second, and its text in parts with a time of their own (one part
/// at the line's time without word times).
#[derive(Clone, Debug, PartialEq)]
struct Stamped {
    at: f64,
    parts: Vec<(f64, String)>,
}

/// `mm:ss.xx` in seconds.
fn clock(s: &str) -> Option<f64> {
    let (m, s) = s.split_once(':')?;
    let (m, s) = (m.trim().parse::<u32>().ok()?, s.trim().replace([':', ','], "."));
    (s.starts_with(|c: char| c.is_ascii_digit())).then(|| s.parse::<f64>().ok())?.map(|s| m as f64 * 60.0 + s)
}

/// The lines of an .lrc file in order (empty ones too: they end the line before).
fn stamped(lrc: &str) -> Vec<Stamped> {
    let mut out: Vec<Stamped> = vec![];
    let mut offset = 0.0;
    for raw in lrc.lines() {
        let mut rest = raw.trim();
        let mut times = vec![];
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = clock(tag) {
                times.push(t);
            } else if let Some(o) = tag.strip_prefix("offset:") {
                // (positive: the lyrics come earlier)
                offset = o.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
            } else {
                break;
            }
            rest = after.trim_start();
        }
        for at in &times {
            let mut parts: Vec<(f64, String)> = vec![(*at, String::new())];
            let mut r = rest;
            while let Some(i) = r.find('<') {
                match r[i + 1..].split_once('>').and_then(|(t, after)| clock(t).map(|t| (t, after))) {
                    Some((t, after)) => {
                        parts.last_mut().unwrap_or(&mut (0.0, String::new())).1 += &r[..i];
                        parts.push((t, String::new()));
                        r = after;
                    }
                    None => break,
                }
            }
            if let Some(l) = parts.last_mut() {
                l.1 += r;
            }
            if let Some(p) = parts.first_mut() {
                p.1 = p.1.trim_start().to_string();
            }
            // (a time after the last word is that word's end: an empty part)
            if parts.len() > 1 && parts[0].1.trim().is_empty() {
                parts.remove(0);
            }
            out.push(Stamped { at: *at, parts });
        }
    }
    for l in &mut out {
        l.at = (l.at - offset).max(0.0);
        l.parts.iter_mut().for_each(|p| p.0 = (p.0 - offset).max(0.0));
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

/// Whether a line only says who made the song, as many files do at their beginning (作詞：…).
fn credit(line: &str) -> bool {
    const ASIAN: [&str; 14] = ["作詞", "作词", "作曲", "編曲", "编曲", "詞曲", "词曲", "作詞作曲", "作词作曲", "作詞・作曲", "作詞/作曲", "詞", "词", "曲"];
    const WESTERN: [&str; 9] = ["lyrics", "lyricist", "music", "composer", "composed", "written", "writer", "arranged", "arranger"];
    let line = line.trim().to_lowercase();
    let Some((who, name)) = line.split_once([':', '：']).or_else(|| line.split_once(" by ")) else { return false };
    let who = who.trim().trim_end_matches(" by").trim_end();
    !name.trim().is_empty() && (ASIAN.contains(&who) || WESTERN.contains(&who))
}

/// How long a reading is sung for, in beats: a small ゃ belongs to the kana before it.
fn beats(kana: &str) -> usize {
    kana.chars().filter(|c| is_kana(*c) && !"ぁぃぅぇぉゃゅょゎァィゥェォャュョヮ".contains(*c)).count()
}

/// About how many syllables a word of letters has: its groups of vowels.
fn syllables(word: &str) -> usize {
    let w: Vec<char> = word.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect();
    let vowel = |c: char| VOWELS.contains(c);
    let mut n = w.iter().enumerate().filter(|(i, c)| vowel(**c) && (*i == 0 || !vowel(w[i - 1]))).count();
    // (a silent e at the end: "time", but not "the" or "little")
    if n > 1 && w.last() == Some(&'e') && !w.ends_with(&['l', 'e']) {
        n -= 1;
    }
    n.max(1)
}

/// One piece with its weight in beats, before it has a time.
struct Beat {
    text: String,
    ruby: String,
    weight: f64,
}

impl Beat {
    /// What is sung: the reading where there is one.
    fn sung(&self) -> &str {
        if self.ruby.is_empty() { &self.text } else { &self.ruby }
    }
}

/// The pieces of a run: each beat of kana, each word of letters, and kanji under one reading.
fn split(run: &Run) -> Vec<Beat> {
    if run.ruby {
        return vec![Beat { text: run.text.clone(), ruby: run.reading.clone(), weight: beats(&run.reading).max(1) as f64 }];
    }
    let mut out: Vec<Beat> = vec![];
    let mut letters = String::new();
    let flush = |letters: &mut String, out: &mut Vec<Beat>| {
        if !letters.is_empty() {
            let w = syllables(letters) as f64;
            out.push(Beat { text: std::mem::take(letters), ruby: String::new(), weight: w });
        }
    };
    for c in run.text.chars() {
        let small = "ぁぃぅぇぉゃゅょゎァィゥェォャュョヮ".contains(c);
        let alone = is_kana(c) || is_kanji(c) || matches!(c, '\u{ac00}'..='\u{d7a3}');
        if alone {
            flush(&mut letters, &mut out);
            match out.last_mut() {
                Some(l) if small && l.weight > 0.0 => l.text.push(c),
                // (a kanji nobody could read, and Chinese: one beat, or two in a Japanese line)
                _ => out.push(Beat { text: c.to_string(), ruby: String::new(), weight: 1.0 }),
            }
        } else if c.is_alphanumeric() || "'’-".contains(c) && !letters.is_empty() {
            letters.push(c);
        } else {
            // spaces and marks go with what is before them, and take no time
            flush(&mut letters, &mut out);
            match out.last_mut() {
                Some(l) => l.text.push(c),
                None => out.push(Beat { text: c.to_string(), ruby: String::new(), weight: 0.0 }),
            }
        }
    }
    flush(&mut letters, &mut out);
    out
}

/// When the letters of a line were heard: how many of `Asked::sung` come before each, and its
/// second.
pub type Said = Vec<(usize, f64)>;
/// A line whose words are listened for.
#[derive(Debug)]
pub struct Asked {
    /// From when to when it may be sung.
    pub from: f64,
    pub to: f64,
    /// The file's time for it.
    pub file: f64,
    pub text: String,
    /// The characters that are sung, readings instead of kanji, each with how many characters
    /// of the text come before the one it belongs to.
    pub sung: Vec<(char, usize)>,
}

/// Listens for the words of some lines, as `speech.rs` does; one answer for each, empty where
/// nothing is known.
pub type Listen<'a> = dyn Fn(&[Asked]) -> Vec<Said> + 'a;

/// When each beat of a line begins by what was heard: the second of the part it is in, a little
/// later when it is not the part's beginning.
fn said_at(beats: &[Beat], said: &Said) -> Vec<Option<f64>> {
    let mut before = 0;
    beats
        .iter()
        .map(|b| {
            let at = before;
            before += b.sung().chars().count();
            let i = said.partition_point(|s| s.0 <= at).checked_sub(1)?;
            let (from, start) = said[i];
            Some(match said.get(i + 1) {
                Some((to, end)) if at > from => start + (end - start) * (at - from) as f64 / (to - from) as f64,
                None if at > from => return None,
                _ => start,
            })
        })
        .collect()
}

const VOWELS: &str = "aeiouyàáâãäåèéêëìíîïòóôõöùúûüýœæаеёиоуыэюя";

/// When the syllables of a line begin, whose characters were heard at `said`: each kana or kanji,
/// each word of letters, and in a word the consonant before each further vowel.
fn heard_syllables(sung: &[char], said: &Said) -> Vec<f64> {
    let letter = |i: usize| sung.get(i).copied().filter(|c| c.is_alphanumeric());
    let vowel = |i: usize| letter(i).is_some_and(|c| c.to_lowercase().any(|c| VOWELS.contains(c)));
    let mut out: Vec<f64> = vec![];
    for (k, (i, at)) in said.iter().enumerate() {
        let Some(c) = letter(*i) else { continue };
        let begins = if c > '\u{2E80}' {
            !"ぁぃぅぇぉゃゅょゎァィゥェォャュョヮーっッん".contains(c)
        } else {
            let first = i.checked_sub(1).is_none_or(|b| letter(b).is_none_or(|b| b > '\u{2E80}'));
            // (not the e at the end of "time")
            let last = letter(i + 1).is_none() && c.eq_ignore_ascii_case(&'e');
            first || vowel(*i) && !vowel(i - 1) && !last && (0..i - 1).rev().take_while(|b| letter(*b).is_some_and(|b| b <= '\u{2E80}')).any(vowel)
        };
        if begins {
            // a consonant before the vowel belongs to it
            let from = k.checked_sub(1).filter(|b| c <= '\u{2E80}' && vowel(*i) && said[*b].0 + 1 == *i && letter(i - 1).is_some_and(|b| b <= '\u{2E80}')).map_or(*at, |b| said[b].1);
            if out.last().is_none_or(|l| from > *l) {
                out.push(from);
            }
        }
    }
    out
}

/// How near a piece stays to the second its word was heard at: so many seconds away costs half
/// of what a clear beginning of a sound gives.
const NEAR: f64 = 0.1;
/// A line of the file so many seconds from where the voice has it is moved there before its
/// words are listened for; nearer than that, they say better where it begins.
const GROSS: f64 = 0.75;
/// How late a line of the file may be, in seconds, to be looked for in the phrase before its time.
const LATE: f64 = 2.5;

/// The voice of a song as the timing needs it.
struct Voice<'a>(&'a Melody);

impl Voice<'_> {
    fn frame(&self, at: f64) -> usize {
        ((at / self.0.step).round().max(0.0) as usize).min(self.0.active.len())
    }

    /// Where the voice begins near a line's time in the file.
    fn begins(&self, at: f64) -> f64 {
        let (a, b) = (self.frame(at - 0.25), self.frame(at + 0.4));
        let best = (a..b).filter(|f| self.0.onset[*f] > 0.35).map(|f| {
            // (a beginning after silence is worth more)
            let quiet = self.0.active[f.saturating_sub(9)..f].iter().filter(|a| **a).count() < 3;
            let t = f as f64 * self.0.step;
            (t, self.0.onset[f] as f64 + if quiet { 0.5 } else { 0.0 } - (t - at).abs() * 1.6)
        });
        best.max_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 > 0.0).map_or(at, |b| b.0)
    }

    /// The last moment the voice is heard in a stretch (its beginning when it never is).
    fn ends(&self, from: f64, to: f64) -> f64 {
        let (a, b) = (self.frame(from), self.frame(to));
        (a..b).rev().find(|f| self.0.active[*f]).map_or(from, |f| (f + 1) as f64 * self.0.step)
    }

    /// Where the sound that begins about here ends, at the latest at `to`: at the first silence
    /// that is longer than a consonant.
    fn stops(&self, from: f64, to: f64) -> f64 {
        const PAUSE_S: f64 = 0.5;
        let (a, b) = (self.frame(from), self.frame(to));
        let mut last = from + 0.3;
        for f in a..b {
            let t = f as f64 * self.0.step;
            if self.0.active[f] {
                last = last.max(t + self.0.step);
            } else if t - last > PAUSE_S {
                return last.min(to);
            }
        }
        to
    }

    fn heard(&self, from: f64, to: f64) -> f64 {
        self.0.active[self.frame(from).min(self.frame(to))..self.frame(to)].iter().filter(|a| **a).count() as f64 * self.0.step
    }

    /// Lays the beats over a stretch of the voice: the ends of all but the last.  `pace`: how
    /// long a beat usually is in this song; `said`: when each beat was heard, where that is known.
    fn lay(&self, beats: &[Beat], from: f64, to: f64, pace: f64, said: &[Option<f64>]) -> Vec<f64> {
        let all: f64 = beats.iter().map(|b| b.weight).sum();
        let even = |beats: &[Beat]| {
            let mut sum = 0.0;
            beats[..beats.len().saturating_sub(1)]
                .iter()
                .map(|b| {
                    sum += b.weight;
                    from + (to - from) * sum / all.max(1e-9)
                })
                .collect()
        };
        let (a, b) = (self.frame(from), self.frame(to));
        if all <= 0.0 || beats.len() < 2 || b < a + beats.len() * 2 {
            return even(beats);
        }
        // the time of the voice only (silence counts a little, so everything keeps an order)
        let mut time = vec![0.0f64; b - a + 1];
        for f in a..b {
            time[f - a + 1] = time[f - a] + if self.0.active[f] { 1.0 } else { 0.08 };
        }
        let n = time.len();
        // (a line that is longer than usual mostly holds its last sound: spread evenly, all the
        // words before it would come late)
        let mean = time[n - 1] / all;
        let usual = pace / self.0.step;
        let beat = if mean > usual { (mean * usual).sqrt() } else { mean };
        let near = NEAR / self.0.step;
        // the cheapest boundaries: each piece about as long as its beats, each at a beginning
        let mut cost = vec![f64::MAX; n];
        cost[0] = 0.0;
        let mut from_: Vec<Vec<u32>> = vec![];
        for (k, p) in beats.iter().enumerate() {
            let want = (p.weight * beat).max(1.0);
            let last = k + 1 == beats.len();
            let next = said.get(k + 1).copied().flatten().map(|t| (t - from) / self.0.step);
            let mut now = vec![f64::MAX; n];
            let mut back = vec![0u32; n];
            for (i, c) in cost.iter().enumerate().filter(|c| *c.1 < f64::MAX) {
                if p.weight == 0.0 {
                    if *c < now[i] {
                        (now[i], back[i]) = (*c, i as u32);
                    }
                    continue;
                }
                for j in i + 1..n {
                    let long = time[j] - time[i];
                    if long > want * 4.0 && !last && next.is_none() {
                        break;
                    }
                    if last && j + 1 != n {
                        continue;
                    }
                    let off = (long / want).max(0.05).ln();
                    let weight = if last && off > 0.0 { 0.02 } else { 0.4 };
                    let gain = if last { 0.0 } else { self.0.onset.get(a + j).copied().unwrap_or(0.0) as f64 };
                    let far = next.map_or(0.0, |t| (1.0 + ((j as f64 - t) / near).powi(2)).ln());
                    let v = c + off * off * weight * p.weight.sqrt() - gain * 1.4 + far;
                    if v < now[j] {
                        (now[j], back[j]) = (v, i as u32);
                    }
                }
            }
            cost = now;
            from_.push(back);
        }
        if cost[n - 1] == f64::MAX {
            return even(beats);
        }
        let mut at = n - 1;
        let mut ends: Vec<f64> = from_
            .iter()
            .rev()
            .map(|back| {
                at = back[at] as usize;
                from + at as f64 * self.0.step
            })
            .collect();
        ends.reverse();
        ends.remove(0);
        ends
    }
}

/// The lyrics' lines with their times: `melody` is the voice they are sung with, `heard`
/// whether the singer is heard at all, for each of its steps.
pub fn lines(lrc: &str, dictionary: Option<&Dictionary>, melody: &Melody, heard: &[bool], length: f64, listen: Option<&Listen>) -> Vec<Line> {
    let voice = Voice(melody);
    let mut file = stamped(lrc);
    file.retain(|l| !credit(&l.parts.iter().map(|p| p.1.as_str()).collect::<String>()));
    // Japanese readings only where the song is in Japanese: kana in its lyrics
    let japanese = file.iter().flat_map(|l| &l.parts).any(|p| p.1.chars().any(is_kana));
    let dictionary = dictionary.filter(|_| japanese);
    let cut = |text: &str| -> Vec<Beat> {
        let runs = dictionary.map_or_else(|| vec![plain(text)], |d| d.line(text));
        let mut out: Vec<Beat> = vec![];
        for b in runs.iter().flat_map(split) {
            match out.last_mut() {
                // (marks at the beginning of a run go with the piece before)
                Some(l) if b.weight == 0.0 && l.ruby.is_empty() => l.text += &b.text,
                _ => out.push(b),
            }
        }
        out
    };
    // what the file has wrong: lines nobody sings, and lines that are early or late
    let sung = |l: &Stamped| l.parts.iter().any(|p| p.1.chars().any(char::is_alphanumeric));
    let timed = |l: &Stamped| {
        let letters = l.parts.iter().flat_map(|p| p.1.chars()).filter(|c| c.is_alphanumeric()).map(|c| 1 + (c > '\u{2E80}') as usize).sum();
        let beats = l.parts.iter().flat_map(|p| cut(&p.1)).map(|b| b.weight).sum::<f64>();
        Timed { at: l.at, letters, beats: beats.max(1.0) }
    };
    let mut right = align::right(&file.iter().filter(|l| sung(l)).map(timed).collect::<Vec<_>>(), heard, melody.step).into_iter();
    let (mut shift, mut last, mut squeezed) = (Some(0.0), 0.0f64, false);
    file.retain_mut(|l| {
        // (an empty line is the end of the one before it, and moves with it; after a squeezed
        // run it says nothing, and the voice alone says where a line ends)
        if sung(l) {
            shift = right.next().flatten();
            squeezed |= shift.is_none();
        } else if squeezed {
            return false;
        }
        let Some(by) = shift else { return false };
        // (the voice shows roughly where a line is; how it is sung is heard word by word)
        let by = if listen.is_some() && by.abs() < GROSS { 0.0 } else { by };
        let at = (l.at + by).max(last);
        l.parts.iter_mut().for_each(|p| p.0 += at - l.at);
        (l.at, last) = (at, at);
        true
    });
    struct Draft {
        start: f64,
        limit: f64,
        parts: Vec<(f64, Vec<Beat>)>,
        weight: f64,
    }
    impl Draft {
        /// The latest it can end: a line is not longer than its words need.
        fn most(&self, pace: f64) -> f64 {
            self.limit.min(self.start + self.weight * pace * 2.2 + 1.5)
        }
    }
    let mut drafts: Vec<Draft> = vec![];
    for (i, l) in file.iter().enumerate() {
        let text: String = l.parts.iter().map(|p| p.1.as_str()).collect();
        if !text.chars().any(char::is_alphanumeric) {
            continue;
        }
        let limit = file[i + 1..].iter().find(|n| n.at > l.at + 0.05).map_or(length, |n| n.at).min(length.max(l.at + 0.5));
        let parts: Vec<(f64, Vec<Beat>)> = l.parts.iter().map(|p| (p.0, cut(&p.1))).collect();
        let weight = parts.iter().flat_map(|p| &p.1).map(|b| b.weight).sum::<f64>().max(1.0);
        drafts.push(Draft { start: l.at, limit, parts, weight });
    }
    // puts a line's beginning at another second; the line before ends there
    let begin = |drafts: &mut [Draft], i: usize, at: f64| {
        let old = drafts[i].start;
        drafts[i].start = at.min(drafts[i].limit - 0.2).max(0.0);
        if let Some(b) = i.checked_sub(1).and_then(|b| drafts.get_mut(b)).filter(|b| (b.limit - old).abs() < 0.01) {
            b.limit = at.max(b.start + 0.2);
        }
    };
    for i in 0..drafts.len() {
        if drafts[i].parts.len() == 1 && listen.is_none() {
            let at = voice.begins(drafts[i].start);
            begin(&mut drafts, i, at);
        }
    }
    // how long a beat usually is here (most lines hold their last sound, so `usual` is a little
    // less than the middle)
    let mut paces: Vec<f64> = drafts.iter().map(|d| voice.heard(d.start, d.limit) / d.weight).filter(|p| *p > 0.03).collect();
    paces.sort_by(f64::total_cmp);
    let of = |share: f64| paces.get((paces.len() as f64 * share) as usize).copied().unwrap_or(0.25);
    let (pace, usual) = (of(0.5), of(0.35));
    // the lines without word times of their own are listened to: the file may be late
    let (known, asked): (Vec<usize>, Vec<_>) = (0..drafts.len()).filter(|i| drafts[*i].parts.len() == 1).map(|i| {
        let d = &drafts[i];
        let (mut text, mut sung, mut before) = (String::new(), vec![], 0);
        for b in &d.parts[0].1 {
            sung.extend(b.sung().chars().enumerate().map(|(k, c)| (c, before + if b.ruby.is_empty() { k } else { 0 })));
            before += b.text.chars().count();
            text += &b.text;
        }
        (i, Asked { from: (d.start - LATE).max(0.0), to: d.most(pace), file: d.start, text, sung })
    }).unzip();
    let mut said = vec![Said::new(); drafts.len()];
    if let Some(listen) = listen {
        // (from the last one on: each ends where the next one begins)
        for (i, s) in known.into_iter().zip(listen(&asked)).rev() {
            let at = s.first().map_or_else(|| voice.begins(drafts[i].start), |f| f.1);
            begin(&mut drafts, i, at);
            said[i] = s;
        }
    }
    drafts
        .into_iter()
        .zip(said)
        .map(|(d, said)| {
            // (its last word is there, whether or not it is known for the singer's)
            let last = said.last().map_or(0.0, |s| (s.1 + usual).min(d.limit));
            let most = d.most(pace).max(last);
            let mut end = voice.ends(d.start, most).max(last);
            if end < d.start + 0.3 {
                end = most.min(d.start + d.weight * pace);
            }
            let end = end.max(d.start + 0.2);
            let mut pieces = vec![];
            for (i, (at, beats)) in d.parts.iter().enumerate() {
                let from = if d.parts.len() == 1 { d.start } else { *at };
                let to = d.parts.get(i + 1).map_or(end.max(from + 0.15), |p| p.0.max(from));
                let known = said_at(beats, &said);
                let ends = if known.len() > 1 && known.iter().skip(1).all(Option::is_some) {
                    known.iter().skip(1).flatten().map(|t| t.clamp(from, to)).collect()
                } else {
                    voice.lay(beats, from, to, usual, &known)
                };
                let mut start = from;
                for (k, b) in beats.iter().enumerate() {
                    let e = ends.get(k).copied().unwrap_or(to);
                    pieces.push(Piece { text: b.text.clone(), ruby: b.ruby.clone(), start, end: e });
                    start = e;
                }
            }
            // (what is heard after a pause behind the last word is not this line any more: a choir,
            // an instrument)
            if let Some(p) = pieces.last_mut() {
                p.end = voice.stops(p.start, p.end);
            }
            let end = pieces.last().map_or(end, |p| p.end);
            let start = pieces.first().map_or(d.start, |p| p.start);
            // (word times of the file's own say where words begin, guessed ones nothing)
            let syllables = if d.parts.len() > 1 {
                pieces.iter().map(|p| p.start).collect()
            } else {
                heard_syllables(&d.parts.iter().flat_map(|p| p.1.iter().flat_map(|b| b.sung().chars())).collect::<Vec<char>>(), &said)
            };
            Line { start, end, pieces, syllables }
        })
        .collect()
}

/// The notes of the words that have none because their height moves too quickly for one: each at
/// the height where it is heard best.
pub fn missing(lines: &[Line], melody: &Melody, voice: &pitch::Line) -> Vec<Note> {
    /// for how many seconds a word is heard at least, with what silence in it, and how surely
    const LEAST: f64 = 0.1;
    const GAP: f64 = 0.05;
    const SURE: f32 = 0.4;
    let step = melody.step;
    let frame = |t: f64| ((t / step).round().max(0.0) as usize).min(voice.pitch.len());
    let of = |p: &Piece| {
        if melody.sung(p.start, p.end) >= 0.06 {
            return None;
        }
        // the longest sound in it, up to the next note
        let after = melody.notes.get(melody.notes.partition_point(|n| n.start < p.start)).map_or(p.end, |n| n.start.min(p.end));
        let (mut best, mut now) = (0..0, 0..0);
        for f in (frame(p.start)..frame(after)).filter(|f| voice.pitch[*f].is_some()) {
            let goes_on = !now.is_empty() && (f - now.end) as f64 * step <= GAP;
            now = if goes_on { now.start..f + 1 } else { f..f + 1 };
            if now.len() > best.len() {
                best = now.clone();
            }
        }
        let (mut sum, mut all, mut n) = (0.0f32, 0.0f32, 0.0f32);
        for (p, f) in best.clone().filter_map(|f| Some((voice.pitch[f]?, f))) {
            let sure = voice.sure.get(f).copied().unwrap_or(1.0);
            (sum, all, n) = (sum + p * sure, all + sure, n + 1.0);
        }
        let mut note = Note { start: best.start as f64 * step, end: best.end as f64 * step, semitone: (sum / all - melody.tuning).round() as i32, sure: 1.0 };
        note.sure = note.heard(voice, melody.tuning, step);
        (note.length() >= LEAST && all >= SURE * n).then_some(note)
    };
    lines.iter().flat_map(|l| &l.pieces).filter_map(of).collect()
}

/// Another note belongs to the last word of a line when it begins so many seconds after it;
const SOON: f64 = 0.4;
/// when it begins so long after it, but follows the note before closely or is held this long;
const WORD: f64 = 1.0;
const CLOSE: f64 = 0.15;
const LONG: f64 = 0.5;
/// and when it goes on from the note before without a break, but not for ever.
const JOINED: f64 = 0.02;
const BREAK: f64 = 0.3;
const HELD: f64 = 2.5;

/// How long the first of these notes is held, when its height moves by no more than a tone.
fn held(notes: &[Note], unbroken: impl Fn(f64, f64) -> bool) -> f64 {
    let mut end = notes[0].end;
    for n in &notes[1..] {
        if n.start - end > JOINED && !unbroken(end, n.start) || (n.semitone - notes[0].semitone).abs() > 2 {
            break;
        }
        end = n.end;
    }
    end - notes[0].start
}

/// Ends each line with its last word: what is heard after that (a choir, an instrument, an "ooh"
/// that is not in the lyrics) is nothing to sing.  A held sound goes on without a break, and may
/// change its height on the way.
pub fn finish(lines: &mut [Line], melody: &mut Melody) {
    let next: Vec<f64> = lines.iter().skip(1).map(|l| l.start - 0.15).chain([f64::MAX]).collect();
    for (l, next) in lines.iter_mut().zip(next) {
        let Some(last) = l.pieces.last_mut() else { continue };
        let Melody { notes, active, step, .. } = &mut *melody;
        // whether the voice goes on from one note to the next, only not at a clear height
        let unbroken = |a: f64, b: f64| {
            let frame = |t: f64| ((t / *step).round() as usize).min(active.len());
            b - a < BREAK && active[frame(a)..frame(b).max(frame(a))].iter().filter(|a| !**a).count() <= 2
        };
        let first = notes.partition_point(|n| n.end <= last.start + 0.1);
        let after = notes.partition_point(|n| n.start < next);
        // (a word of several syllables is longer)
        let beats = if last.ruby.is_empty() { syllables(&last.text) } else { beats(&last.ruby) };
        let more = beats.saturating_sub(1) as f64 * 0.25;
        let mut end = None;
        for i in first..after {
            let n = &notes[i];
            let since = n.start - last.start - more;
            let on = since <= SOON || end.is_none_or(|e| {
                let gap = n.start - e;
                (gap <= JOINED || unbroken(e, n.start)) && since <= HELD || since <= WORD && (gap <= CLOSE || held(&notes[i..after], unbroken) > LONG)
            });
            if !on {
                notes.drain(i..after);
                break;
            }
            end = Some(n.end);
        }
        if let Some(e) = end.map(|e| e.min(next)).filter(|e| *e > last.start + 0.2) {
            (l.end, last.end) = (e, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice with a beginning at each of `at` and sound until `end`.
    fn voice(at: &[f64], end: f64, length: f64) -> Melody {
        let step = 0.0116;
        let n = (length / step) as usize;
        let mut m = Melody { step, onset: vec![0.0; n], active: vec![false; n], level: vec![-20.0; n], ..Default::default() };
        for a in at {
            m.onset[(a / step).round() as usize] = 1.0;
        }
        for f in (at[0] / step).round() as usize..(end / step) as usize {
            m.active[f] = true;
        }
        m
    }

    #[test]
    fn files_are_read() {
        let l = stamped("[ti:Song]\n[offset:500]\n[00:12.50][00:40.00]Again\n[00:10.00]First line\n[00:14.5]\n[01:02:50]<01:02.50>One <01:03.10>two<01:04.00>\nno time");
        let at: Vec<f64> = l.iter().map(|l| l.at).collect();
        assert_eq!(at, [9.5, 12.0, 14.0, 39.5, 62.0]);
        assert_eq!(l[4].parts, [(62.0, "One ".to_string()), (62.6, "two".to_string()), (63.5, String::new())]);
    }

    #[test]
    fn lines_about_who_made_the_song_are_not_sung() {
        for l in ["作詞：三浦徳子 作曲：林哲司", "作曲 : 林哲司", "编曲: A", "Lyrics by: Somebody", "Written by Somebody", " Composer：B "] {
            assert!(credit(l), "{l}");
        }
        for l in ["曲がり角で会おう", "作詞：", "written in the stars: you", "Stand by me", "music: ", "Lyrics", "詞を書いて：君に"] {
            assert!(!credit(l), "{l}");
        }
        let l = lines("[00:00.00]作詞：A 作曲：B\n[00:01.00]Sing it to me now", None, &voice(&[1.0], 3.0, 6.0), &[true; 517], 6.0, None);
        assert_eq!(l.iter().map(|l| l.pieces[0].text.as_str()).collect::<Vec<_>>(), ["Sing "]);
    }

    #[test]
    fn a_line_that_is_late_in_the_file_is_looked_for_before_its_time() {
        // the voice sings from 1 to 4 seconds; the file has the line at 2.9
        let m = voice(&[1.0, 1.5, 2.0, 2.5], 4.0, 8.0);
        let asked = std::cell::RefCell::new(vec![]);
        let listen = |l: &[Asked]| {
            asked.borrow_mut().extend(l.iter().map(|l| l.from));
            l.iter().map(|_| vec![(0, 1.0), (4, 1.5)]).collect()
        };
        let l = lines("[00:02.90]Four little words here", None, &m, &m.active, 8.0, Some(&listen));
        assert!((asked.borrow()[0] - 0.4).abs() < 0.01, "{asked:?}");
        assert!((l[0].start - 1.0).abs() < 0.05, "{l:?}");
    }

    #[test]
    fn beats_and_syllables_are_counted() {
        assert_eq!(beats("きょう"), 2);
        assert_eq!(beats("がっこう"), 4);
        assert_eq!(["time", "little", "the", "beautiful", "hmm", "yesterday"].map(syllables), [1, 2, 1, 3, 1, 3]);
    }

    #[test]
    fn pieces_begin_where_sounds_begin() {
        // "さくら": the second beat is long; the line's time in the file is a little early
        let m = voice(&[1.1, 1.4, 2.2], 2.6, 6.0);
        let l = lines("[00:01.00]さくら\n[00:05.00]", None, &m, &[], 6.0, None);
        assert_eq!(l.len(), 1);
        let p: Vec<_> = l[0].pieces.iter().map(|p| (p.text.as_str(), (p.start * 10.0).round() / 10.0)).collect();
        assert_eq!(p, [("さ", 1.1), ("く", 1.4), ("ら", 2.2)]);
        assert!((l[0].end - 2.6).abs() < 0.05, "{}", l[0].end);
    }

    #[test]
    fn word_times_of_the_file_are_kept() {
        let m = voice(&[1.0], 3.0, 6.0);
        let l = lines("[00:01.00]<00:01.00>Hello <00:02.00>there<00:02.50>", None, &m, &[], 6.0, None);
        let p: Vec<_> = l[0].pieces.iter().map(|p| (p.text.as_str(), p.start, p.end)).collect();
        assert_eq!(p, [("Hello ", 1.0, 2.0), ("there", 2.0, 2.5)]);
    }

    #[test]
    fn words_begin_where_they_were_heard() {
        // a voice without a break, so only listening tells the words apart; the second line's
        // time in the file is 0.8 seconds early
        let m = voice(&[1.0], 9.0, 10.0);
        let lrc = "[00:01.00]Hello my friend\n[00:05.00]Good night\n[00:09.00]<00:09.00>Bye <00:09.40>now";
        let heard = |asked: &[Asked]| {
            let texts: Vec<&str> = asked.iter().map(|a| a.text.as_str()).collect();
            // (a line with word times of its own is not asked for)
            assert_eq!(texts, ["Hello my friend", "Good night"]);
            assert!(asked.iter().all(|a| a.from < a.to));
            vec![vec![(0, 1.05), (6, 3.0), (9, 3.4)], vec![(0, 5.8), (5, 7.0)]]
        };
        let l = lines(lrc, None, &m, &[], 10.0, Some(&heard));
        let at = |l: &Line, word: &str| l.pieces.iter().find(|p| p.text.starts_with(word)).map(|p| p.start).unwrap();
        for (line, word, t) in [(0, "Hello", 1.05), (0, "my", 3.0), (0, "friend", 3.4), (1, "Good", 5.8), (1, "night", 7.0), (2, "Bye", 9.0), (2, "now", 9.4)] {
            assert!((at(&l[line], word) - t).abs() < 0.01, "{word}: {:?}", l[line].pieces);
        }
        // only what was heard or stands in the file says where notes begin
        assert_eq!((&l[0].syllables[..], &l[2].syllables[..]), (&[1.05, 3.0, 3.4][..], &[9.0, 9.4][..]));
        assert!(l.windows(2).all(|w| w[0].end <= w[1].start + 1e-9), "{l:?}");
        // where nothing was heard the words are laid out as before
        let nothing = |asked: &[Asked]| vec![vec![]; asked.len()];
        let (l, before) = (lines(lrc, None, &m, &[], 10.0, Some(&nothing)), lines(lrc, None, &m, &[], 10.0, None));
        assert!(l.iter().zip(&before).all(|(a, b)| a.pieces.iter().zip(&b.pieces).all(|(a, b)| a.text == b.text && (a.start - b.start).abs() < 0.05)), "{l:?} {before:?}");
        assert!(l[..2].iter().chain(&before[..2]).all(|l| l.syllables.is_empty()));
    }

    #[test]
    fn a_line_heard_before_its_time_begins_there() {
        // "To you... yes, my love": the singer rests after "you", so there is room for both words
        // after the file's time as well, but they are sung before it
        let mut m = voice(&[0.65, 0.9, 3.1, 3.7], 5.0, 8.0);
        let rest = m.active.len() * 9 / 32..m.active.len() * 12 / 32;
        m.active[rest].fill(false);
        let heard = |_: &[Asked]| vec![vec![(0, 0.65), (3, 0.9), (10, 3.1), (15, 3.7), (18, 3.97)]];
        let l = lines("[00:02.07]To you... yes, my love", None, &m, &m.active, 8.0, Some(&heard));
        let at = |word: &str| l[0].pieces.iter().find(|p| p.text.starts_with(word)).map(|p| p.start).unwrap();
        for (word, t) in [("To", 0.65), ("you", 0.9), ("yes", 3.1), ("my", 3.7)] {
            assert!((at(word) - t).abs() < 0.01, "{word}: {:?}", l[0].pieces);
        }
        // the line ends no sooner than its last word is heard
        assert!(l[0].end > 4.0, "{l:?}");
    }

    #[test]
    fn syllables_are_known_from_their_letters() {
        // each letter a tenth of a second after the one before
        let of = |text: &str| {
            let sung: Vec<char> = text.chars().collect();
            let said: Said = (0..sung.len()).filter(|i| sung[*i].is_alphanumeric()).map(|i| (i, i as f64)).collect();
            heard_syllables(&sung, &said).iter().map(|t| *t as usize).collect::<Vec<_>>()
        };
        // (small kana, a long one, っ and ん belong to the one before)
        assert_eq!(of("きょうがっこうへ"), [0, 2, 3, 5, 6, 7]);
        assert_eq!(of("らーんら"), [0, 3]);
        // no-tice, but time; you; beau-ti-ful; a-way
        assert_eq!(of("notice time you"), [0, 2, 7, 12]);
        assert_eq!(of("beautiful away"), [0, 4, 6, 10, 11]);
        assert_eq!(of("Hello, 光る"), [0, 3, 7, 8]);
    }

    #[test]
    fn a_word_whose_height_only_slides_has_a_note_too() {
        let step = 0.01;
        let piece = |start: f64, end: f64| Piece { text: "Don't ".into(), ruby: String::new(), start, end };
        let line = Line { start: 1.0, end: 2.0, pieces: vec![piece(1.0, 1.5), piece(1.5, 2.0)], syllables: vec![] };
        // from 58 to 62 in three tenths of a second, clearest in the middle
        let slide = |sure: f32| pitch::Line {
            pitch: (0..300).map(|f| (110..140).contains(&f).then(|| 58.0 + (f - 110) as f32 / 7.5)).collect(),
            sure: (0..300).map(|f| if (120..130).contains(&f) { sure } else { sure / 2.0 }).collect(),
            ..Default::default()
        };
        let melody = |start: f64| Melody { notes: vec![Note { start, end: start + 0.4, semitone: 60, sure: 1.0 }], step, ..Default::default() };
        let more = missing(std::slice::from_ref(&line), &melody(1.5), &slide(0.9));
        assert_eq!(more.iter().map(|n| ((n.start * 100.0).round(), (n.end * 100.0).round(), n.semitone)).collect::<Vec<_>>(), [(110.0, 140.0, 60)]);
        // not where it is hardly heard, nor where the word has a note
        assert!(missing(std::slice::from_ref(&line), &melody(1.5), &slide(0.4)).is_empty());
        assert!(missing(std::slice::from_ref(&line), &melody(1.2), &slide(0.9)).is_empty());
    }

    #[test]
    fn a_line_ends_with_its_last_word() {
        let line = |start: f64, word: &str| Line { start, end: start + 6.0, pieces: vec![Piece { text: word.into(), ruby: String::new(), start, end: start + 6.0 }], syllables: vec![] };
        let ends = |word: &str, notes: &[(f64, f64, i32)]| {
            let mut m = Melody { notes: notes.iter().map(|n| Note { start: n.0, end: n.1, semitone: n.2, sure: 1.0 }).collect(), ..Default::default() };
            let mut l = vec![line(1.0, word), line(9.0, "next")];
            finish(&mut l, &mut m);
            assert_eq!(l[0].end, l[0].pieces[0].end);
            (m.notes.len(), l[0].end)
        };
        // a choir two seconds after the word is not in the lyrics; the next line keeps its notes
        assert_eq!(ends("me", &[(1.0, 1.6, 60), (3.0, 3.8, 64), (4.0, 4.5, 65), (9.0, 9.5, 60)]), (2, 1.6));
        // a held word goes on through its turns
        assert_eq!(ends("me", &[(1.0, 1.6, 60), (1.6, 2.2, 62), (2.2, 3.4, 60)]), (3, 3.4));
        // a word of three syllables has a note for each
        assert_eq!(ends("beautiful", &[(1.0, 1.3, 60), (1.45, 1.7, 62), (1.85, 2.2, 60), (4.0, 4.5, 60)]), (3, 2.2));
        // where no note was found the line stays as it was
        assert_eq!(ends("me", &[(9.0, 9.5, 60)]), (1, 7.0));
        // a held sound goes on where its height is not clear for a moment, but not after a silence
        for (sounds, end) in [(true, 4.0), (false, 2.6)] {
            let notes = [(1.0, 2.6), (2.8, 4.0)].map(|n| Note { start: n.0, end: n.1, semitone: 60, sure: 1.0 });
            let mut m = Melody { notes: notes.to_vec(), step: 0.01, active: (0..500).map(|f| sounds || !(260..280).contains(&f)).collect(), ..Default::default() };
            let mut l = vec![line(1.0, "me")];
            finish(&mut l, &mut m);
            assert_eq!(l[0].end, end);
        }
    }

    #[test]
    fn a_beat_inside_a_word_has_its_share_of_it() {
        let beats: Vec<Beat> = ["さ", "く", "ら", "の"].iter().map(|t| Beat { text: t.to_string(), ruby: String::new(), weight: 1.0 }).collect();
        let at = said_at(&beats, &vec![(0, 1.0), (3, 2.5)]);
        assert_eq!(at, [Some(1.0), Some(1.5), Some(2.0), Some(2.5)]);
        // (after the beginning of the last word nothing is known, nor before the first)
        assert_eq!(said_at(&beats, &vec![(1, 1.0)]), [None, Some(1.0), None, None]);
    }

    #[cfg(karaoke_data)]
    #[test]
    fn a_japanese_line_has_readings_and_keeps_its_text() {
        let d = Dictionary::read(crate::READINGS).expect("the readings");
        let m = voice(&[1.0], 5.0, 8.0);
        let l = lines("[00:01.00]「きっと、桜」 が咲く Baby!", Some(&d), &m, &[], 8.0, None);
        let text: String = l[0].pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(text, "「きっと、桜」 が咲く Baby!");
        assert!(l[0].pieces.iter().any(|p| p.text == "桜" && p.ruby == "さくら"), "{:?}", l[0].pieces);
        assert!(l[0].pieces.windows(2).all(|w| w[0].end <= w[1].start + 1e-9 && w[0].start <= w[0].end));
        // Chinese lyrics get no Japanese readings
        let l = lines("[00:01.00]我的天空", Some(&d), &m, &[], 8.0, None);
        assert!(l[0].pieces.iter().all(|p| p.ruby.is_empty()));
    }
}
