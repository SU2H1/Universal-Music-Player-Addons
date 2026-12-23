//! How Japanese lyrics are read: the words of a line are found with mecab-ipadic's words and
//! costs (the cheapest way through the line, as MeCab does it), and their readings give the
//! small kana above the kanji (furigana) and the number of beats a word is sung with.

use std::io::Read;

/// A piece of a line: its text and how it is read (in hiragana; "" when nobody knows).
/// `ruby` says that the reading belongs above it.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub reading: String,
    pub ruby: bool,
}

pub struct Dictionary {
    n_left: usize,
    costs: Vec<i16>,
    /// for each kind of character: (left, right, cost) of an unknown word
    unknown: Vec<Vec<(u16, u16, i16)>>,
    left: Vec<u16>,
    right: Vec<u16>,
    cost: Vec<i16>,
    /// where each word's text and reading begin in `text` and `sound`
    word: Vec<u32>,
    read: Vec<u32>,
    text: Vec<u8>,
    sound: Vec<u8>,
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }

    fn u16s(&mut self, n: usize) -> Option<Vec<u16>> {
        Some(self.take(n * 2)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect())
    }

    fn i16s(&mut self, n: usize) -> Option<Vec<i16>> {
        Some(self.u16s(n)?.into_iter().map(|v| v as i16).collect())
    }

    fn u32(&mut self) -> Option<usize> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
}

const KINDS: usize = 7;

fn kind(c: char) -> usize {
    match c {
        c if is_kanji(c) => 1,
        '\u{3041}'..='\u{309f}' => 2,
        '\u{30a0}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}' => 3,
        c if c.is_numeric() => 5,
        c if c.is_alphabetic() => 4,
        _ => 6,
    }
}

pub fn is_kanji(c: char) -> bool {
    matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{2ffff}' | '々' | '〆' | '〇')
}

pub fn is_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}' | 'ー')
}

pub fn hiragana(c: char) -> char {
    match c {
        '\u{30a1}'..='\u{30f6}' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        c => c,
    }
}

impl Dictionary {
    /// `packed`: what prepare.py made.
    pub fn read(packed: &[u8]) -> Option<Dictionary> {
        let mut b = Bytes(packed.strip_prefix(b"UMPKDIC1")?);
        let size = b.u32()?;
        let mut raw = Vec::with_capacity(size);
        flate2::read::DeflateDecoder::new(b.0).take(size as u64 + 1).read_to_end(&mut raw).ok()?;
        if raw.len() != size {
            return None;
        }
        let mut b = Bytes(&raw);
        let ids = b.u16s(2)?;
        let (n_right, n_left) = (ids[0] as usize, ids[1] as usize);
        let costs = b.i16s(n_right * n_left)?;
        let mut unknown = vec![vec![]; KINDS];
        for _ in 0..b.u32()? {
            let r = b.u16s(4)?;
            unknown.get_mut(r[0] as usize)?.push((r[1], r[2], r[3] as i16));
        }
        let n = b.u32()?;
        let (left, right, cost) = (b.u16s(n)?, b.u16s(n)?, b.i16s(n)?);
        let begins = |lengths: &[u8]| {
            let mut at = 0u32;
            let mut v = Vec::with_capacity(lengths.len() + 1);
            v.push(0);
            v.extend(lengths.iter().map(|l| {
                at += *l as u32;
                at
            }));
            v
        };
        let word = begins(b.take(n)?);
        let read = begins(b.take(n)?);
        let text = b.take(*word.last()? as usize)?.to_vec();
        let sound = b.take(*read.last()? as usize)?.to_vec();
        if left.iter().any(|l| *l as usize >= n_left) || right.iter().any(|r| *r as usize >= n_right) {
            return None;
        }
        Some(Dictionary { n_left, costs, unknown, left, right, cost, word, read, text, sound })
    }

    fn surface(&self, i: usize) -> &[u8] {
        &self.text[self.word[i] as usize..self.word[i + 1] as usize]
    }

    /// The words of a text without spaces: (text, reading or "").
    fn words(&self, text: &str) -> Vec<(String, String)> {
        struct Node {
            start: usize,
            left: u16,
            right: u16,
            cost: i32,
            word: Option<usize>,
            before: usize,
        }
        let bytes = text.as_bytes();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        // the ways that end at each byte
        let mut ends: Vec<Vec<usize>> = vec![vec![]; bytes.len() + 1];
        let mut nodes = vec![Node { start: 0, left: 0, right: 0, cost: 0, word: None, before: 0 }];
        ends[0].push(0);
        let link = |r: u16, l: u16| self.costs[r as usize * self.n_left + l as usize] as i32;
        for (n, (at, c)) in chars.iter().enumerate() {
            if ends[*at].is_empty() {
                continue;
            }
            // (end, left, right, cost, word)
            let mut found: Vec<(usize, u16, u16, i32, Option<usize>)> = vec![];
            let (mut lo, mut hi) = (0, self.left.len());
            for end in chars[n..].iter().map(|(i, c)| i + c.len_utf8()) {
                let part = &bytes[*at..end];
                lo += partition(hi - lo, |i| self.surface(lo + i) < part);
                hi = lo + partition(hi - lo, |i| self.surface(lo + i).starts_with(part));
                if lo == hi {
                    break;
                }
                found.extend((lo..hi).take_while(|i| self.surface(*i) == part).map(|i| (end, self.left[i], self.right[i], self.cost[i] as i32, Some(i))));
            }
            let k = kind(*c);
            let same = chars[n..].iter().take_while(|(_, c)| kind(*c) == k).count();
            let lengths: Vec<usize> = match k {
                1 | 2 if !found.is_empty() => vec![],
                1 | 2 => (1..=same.min(2)).collect(),
                _ => vec![same],
            };
            for len in lengths {
                let end = chars.get(n + len).map_or(bytes.len(), |c| c.0);
                let rows = if self.unknown[k].is_empty() { &self.unknown[0] } else { &self.unknown[k] };
                found.extend(rows.iter().map(|(l, r, c)| (end, *l, *r, *c as i32, None)));
            }
            if found.is_empty() {
                found.push((*at + c.len_utf8(), 0, 0, 20_000, None));
            }
            for (end, left, right, cost, word) in found {
                let (before, c) = ends[*at].iter().map(|b| (*b, nodes[*b].cost + link(nodes[*b].right, left))).min_by_key(|b| b.1).unwrap_or((0, 0));
                ends[end].push(nodes.len());
                nodes.push(Node { start: *at, left, right, cost: c + cost, word, before });
            }
        }
        let mut out = vec![];
        let mut end = bytes.len();
        let mut at = ends[end].iter().copied().min_by_key(|n| nodes[*n].cost + link(nodes[*n].right, 0));
        while let Some(i) = at.filter(|i| *i > 0) {
            let node = &nodes[i];
            debug_assert!((node.left as usize) < self.n_left);
            let reading = node.word.map(|w| &self.sound[self.read[w] as usize..self.read[w + 1] as usize]).unwrap_or_default();
            out.push((text[node.start..end].to_string(), String::from_utf8_lossy(reading).into_owned()));
            end = node.start;
            at = Some(node.before);
        }
        out.reverse();
        out
    }

    /// A line of lyrics in pieces, kanji with their readings.
    pub fn line(&self, line: &str) -> Vec<Run> {
        let mut out: Vec<Run> = vec![];
        for part in line.split_inclusive(char::is_whitespace) {
            let word = part.trim_end();
            if !word.is_empty() {
                for (text, reading) in as_sung(self.words(word)) {
                    out.extend(over(&text, &reading));
                }
            }
            if part.len() > word.len() {
                out.push(plain(&part[word.len()..]));
            }
        }
        // kana and letters that follow each other are one piece
        let mut joined: Vec<Run> = vec![];
        for r in out {
            match joined.last_mut() {
                Some(l) if !l.ruby && !r.ruby && !l.text.chars().any(is_kanji) && !r.text.chars().any(is_kanji) => {
                    l.text += &r.text;
                    l.reading += &r.reading;
                }
                _ => joined.push(r),
            }
        }
        joined
    }
}

/// Words that songs read otherwise than the dictionary's cheapest way does.
const SUNG: [(&str, &str); 7] = [
    ("一人", "ひとり"),
    ("二人", "ふたり"),
    ("身体", "からだ"),
    ("他", "ほか"),
    ("微笑み", "ほほえみ"),
    ("微笑む", "ほほえむ"),
    ("微笑ん", "ほほえん"),
];

/// The words of a line with `SUNG` in place (not in 十二人, whose 二 belongs to the number).
fn as_sung(words: Vec<(String, String)>) -> Vec<(String, String)> {
    let number = |s: &str| s.chars().next_back().is_some_and(|c| c.is_numeric() || "一二三四五六七八九十百千万".contains(c));
    let mut out: Vec<(String, String)> = vec![];
    let mut i = 0;
    while i < words.len() {
        let mut text = String::new();
        let found = words[i..].iter().take(3).enumerate().find_map(|(k, w)| {
            text += &w.0;
            SUNG.iter().find(|s| s.0 == text).map(|s| (k + 1, s))
        });
        let counts = out.last().is_some_and(|l| number(&l.0));
        match found.filter(|_| !counts) {
            Some((n, (text, reading))) => {
                out.push((text.to_string(), reading.to_string()));
                i += n;
            }
            None => {
                out.push(words[i].clone());
                i += 1;
            }
        }
    }
    out
}

/// How many of `n` things `f` holds for (it holds for the first ones only).
fn partition(n: usize, f: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let m = (lo + hi) / 2;
        if f(m) {
            lo = m + 1;
        } else {
            hi = m;
        }
    }
    lo
}

pub fn plain(text: &str) -> Run {
    Run { text: text.to_string(), reading: text.chars().map(hiragana).collect(), ruby: false }
}

/// A word's reading put over its kanji only: 食べる / たべる gives 食(た) べる.
fn over(text: &str, reading: &str) -> Vec<Run> {
    if !text.chars().any(is_kanji) {
        return vec![plain(text)];
    }
    if reading.is_empty() {
        return vec![Run { text: text.to_string(), reading: String::new(), ruby: false }];
    }
    // the word as runs of kanji and of everything else
    let mut runs: Vec<(bool, String)> = vec![];
    for c in text.chars() {
        match runs.last_mut() {
            Some((k, s)) if *k == is_kanji(c) => s.push(c),
            _ => runs.push((is_kanji(c), c.to_string())),
        }
    }
    fn fit(runs: &[(bool, String)], reading: &[char]) -> Option<Vec<Run>> {
        let Some(((kanji, text), rest)) = runs.split_first() else { return reading.is_empty().then(Vec::new) };
        let with = |run: Run, mut rest: Vec<Run>| {
            rest.insert(0, run);
            rest
        };
        if !kanji {
            let same: Vec<char> = text.chars().map(hiragana).collect();
            return reading.strip_prefix(&same[..]).and_then(|r| fit(rest, r)).map(|r| with(plain(text), r));
        }
        // (at least a kana for each kanji)
        (text.chars().count()..=reading.len())
            .chain(1..text.chars().count().min(reading.len() + 1))
            .find_map(|n| fit(rest, &reading[n..]).map(|r| with(Run { text: text.clone(), reading: reading[..n].iter().collect(), ruby: true }, r)))
    }
    let kana: Vec<char> = reading.chars().map(hiragana).collect();
    fit(&runs, &kana).unwrap_or_else(|| vec![Run { text: text.to_string(), reading: kana.iter().collect(), ruby: true }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(runs: &[Run]) -> String {
        runs.iter().map(|r| if r.ruby { format!("{}({})", r.text, r.reading) } else { r.text.clone() }).collect()
    }

    #[test]
    fn readings_stand_over_the_kanji_only() {
        assert_eq!(shown(&over("食べる", "たべる")), "食(た)べる");
        assert_eq!(shown(&over("取り消し", "とりけし")), "取(と)り消(け)し");
        assert_eq!(shown(&over("明日", "あした")), "明日(あした)");
        assert_eq!(shown(&over("サビ", "さび")), "サビ");
        assert_eq!(shown(&over("一ヶ月", "いっかげつ")), "一ヶ月(いっかげつ)");
        assert_eq!(shown(&over("謎", "")), "謎");
    }

    #[cfg(karaoke_data)]
    #[test]
    fn lines_are_read() {
        let d = Dictionary::read(crate::READINGS).expect("the readings");
        let read = |s: &str| shown(&d.line(s));
        assert_eq!(read("桜の花が静かに散る"), "桜(さくら)の花(はな)が静(しず)かに散(ち)る");
        assert_eq!(read("今日は東京へ行きます"), "今日(きょう)は東京(とうきょう)へ行(い)きます");
        assert_eq!(read("君を 見つめてる Baby"), "君(きみ)を 見(み)つめてる Baby");
        assert_eq!(read("夜空に光る星"), "夜空(よぞら)に光(ひか)る星(ほし)");
        assert_eq!(read("ラーメン"), "ラーメン");
        assert_eq!(read("二人で微笑みながら"), "二人(ふたり)で微笑(ほほえ)みながら");
        assert_eq!(read("十二人の身体"), "十(じゅう)二(に)人(にん)の身体(からだ)");
        assert_eq!(read(""), "");
        assert_eq!(read("🎵 ~♪"), "🎵 ~♪");
    }
}
