//! Karaoke on a phone: the list of songs, a song while it is sung, its score, the reservations and
//! the settings, laid out for a small screen and a finger, upright or lying on its side.  What is
//! tapped has the key it has on a computer (`look`), so `Karaoke::input()` knows it.  (`remote` is
//! something else: there a phone works the Karaoke of a computer.)

use std::ops::Range;

use crate::look::{clock, list_key, wide, Entry, Found, Icon, Steering, CARD, DARK, OFF, ON, PILL, SHEET};
use crate::queue::Reserved;
use crate::remote::ROW;
use crate::score::{Judged, SECTIONS, TECHNIQUES};
use crate::scores::{best, Score};
use crate::screen::{num, s, shown, Area, Beside, Paint, Plan, FILLED, GOOD, SOFT, WHITE};
use crate::text::T;
use crate::words::{Line, Piece};
use ump_addon::json::Value;

/// The heights of the bar at the top and of what works the song below the lyrics: upright, and
/// lying on its side.  (All lengths here are points of a phone 412 wide, times `Phone::k`.)
const TOP: [f64; 2] = [52.0, 44.0];
const BELOW: [f64; 2] = [152.0, 54.0];
const EDGE: f64 = 12.0;
const TABS: f64 = 46.0;
const STRIP: f64 = 72.0;
/// The display goes on around the screen, below the phone's own bars.
pub const MORE: f64 = 200.0;
/// What lies over the cover behind everything.
const SHADE: &str = "#0b1020a0";
/// A row of lyrics is so many letters high, and with readings above them.
const HIGH: [f64; 2] = [1.3, 1.62];

/// How a phone's screen is divided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phone {
    w: f64,
    h: f64,
    k: f64,
    /// it lies on its side
    lies: bool,
}

/// How the parts lie while a song is sung.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub plan: Plan,
    /// there is room for the counters below the notes (not beside another app, or above the
    /// keyboard)
    pub counted: bool,
    /// the two lines of lyrics, one above the other
    lyrics: Area,
    k: f64,
}

/// What the page with the songs shows.
pub struct Library<'a> {
    /// what there is to announce, in place of the name
    pub says: Option<&'a str>,
    /// the box to search in: its key, and the words in it
    pub field: &'a str,
    pub query: &'a str,
    pub found: Option<&'a Found>,
    /// the song below the list, with the key and the name of its button
    pub waiting: Option<(&'a Entry, &'a str, T)>,
    pub reserved: &'a [Reserved],
    /// the reservations are shown, not the songs
    pub queued: bool,
}

impl Phone {
    pub fn of(w: f64, h: f64) -> Phone {
        // (one held upright is never this wide, but with the keyboard on it lower than wide)
        let lies = w > h && w >= 560.0;
        let k = (if lies { h } else { w } / 412.0).clamp(0.85, 1.5);
        Phone { w, h, k, lies }
    }

    fn of_two(&self, two: [f64; 2]) -> f64 {
        two[self.lies as usize] * self.k
    }

    pub fn page(&self) -> Page {
        let (w, h, k) = (self.w, self.h, self.k);
        let (edge, gap) = (8.0 * k, 5.0 * k);
        let room = w - 2.0 * edge;
        let bar = (edge, self.of_two(TOP) + 4.0 * k, room, h * if self.lies { 0.35 } else { 0.26 });
        let y = bar.1 + bar.3 + gap;
        // the counters in a row, the sections and the expression below them or beside them
        let (each, tall, y2, tall2, from, sections) = if self.lies {
            let each = (room * 0.56 - 4.0 * gap) / 4.0;
            (each, 32.0 * k, y, 32.0 * k, edge + room * 0.56, room * 0.26)
        } else {
            let tall = 34.0 * k;
            ((room - 3.0 * gap) / 4.0, tall, y + tall + gap, 42.0 * k, edge, room * 0.6)
        };
        let of = |i: usize| (edge + i as f64 * (each + gap), y, each, tall);
        let right = from + sections + gap;
        // letters as large as leaves room for two rows of each line (one on its side)
        let rows = if self.lies { 1.0 } else { 2.0 };
        let below = h - self.of_two(BELOW) - gap;
        let letters = |top: f64| ((below - top) / (2.0 * rows * HIGH[1])).min(32.0 * k);
        let mut top = y2 + tall2 + gap;
        let counted = letters(top) >= 16.0 * k;
        if !counted {
            top = y;
        }
        let letters = letters(top).max(10.0);
        let lyrics = (EDGE * k, top, w - 2.0 * EDGE * k, (below - top).max(40.0));
        let half = lyrics.1 + lyrics.3 / 2.0;
        let size = if self.lies { 30.0 } else { 38.0 } * k;
        let plan = Plan {
            bar,
            counts: [of(0), of(1), of(2), of(3), (from, y2, sections, tall2), (right, y2, edge + room - right, tall2)],
            small: 12.0 * k,
            video: None,
            lines: [half - lyrics.3 / 4.0, half + lyrics.3 / 4.0],
            letters,
            title: [half - size * 0.6, half + size * 0.4],
            hint: (bar.1 + bar.3 / 2.0, 0.0),
            words: half,
            count: bar.1 + bar.3 / 2.0,
        };
        Page { plan, counted, lyrics, k }
    }
}

/// How bad it is to end a row between two pieces of a line (None: a row never ends there).
fn cut(before: &str, after: &str) -> Option<f64> {
    /// What may not begin a row, and what may not end one.
    const FIRST: &str = "、。，．・：；！？!?,.:;)]}）」』】〕〉》”’ー～…‥々ゝゞぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ";
    const LAST: &str = "（「『【〔〈《“‘([{";
    let (b, a) = (before.chars().next_back()?, after.chars().next()?);
    if FIRST.contains(a) || LAST.contains(b) {
        return None;
    }
    if !b.is_alphanumeric() {
        return Some(if b.is_whitespace() { 0.02 } else { 0.0 });
    }
    let full = |c: char| c >= '\u{2E80}';
    if !full(a) && !full(b) {
        return None; // inside a word
    }
    // (a word of Japanese mostly begins where the hiragana before it ends)
    let hiragana = |c: char| ('\u{3041}'..='\u{309F}').contains(&c);
    Some(if hiragana(b) && !hiragana(a) { 0.02 } else { 0.1 })
}

/// The pieces of a line in rows of about the same length, none wider than `room` if it can be.
fn rows(pieces: &[Piece], letters: f64, room: f64) -> Vec<Range<usize>> {
    const MOST: usize = 8;
    let n = pieces.len();
    let mut until = vec![0.0; n + 1];
    for (i, p) in pieces.iter().enumerate() {
        until[i + 1] = until[i] + wide(&p.text, letters).max(wide(&p.ruby, letters * 0.42));
    }
    let long = |r: &Range<usize>| until[r.end] - until[r.start];
    let fits = |all: &[Range<usize>]| all.iter().all(|r| long(r) <= room);
    let cuts: Vec<Option<f64>> = (0..=n).map(|i| if i == 0 || i == n { Some(0.0) } else { cut(&pieces[i - 1].text, &pieces[i].text) }).collect();
    let whole = vec![0..n];
    if fits(&whole) {
        return whole;
    }
    let least = ((until[n] / room).ceil() as usize).clamp(2, MOST);
    let mut widest = whole;
    for many in least..=MOST {
        // the cheapest way to lay the first `i` pieces into so many rows, and where the last begins
        let mean = until[n] / many as f64;
        let mut best = vec![vec![(f64::MAX, 0usize); n + 1]; many + 1];
        best[0][0] = (0.0, 0);
        for row in 1..=many {
            for i in 1..=n {
                let Some(price) = cuts[i] else { continue };
                for from in 0..i {
                    let (before, wide) = (best[row - 1][from].0, until[i] - until[from]);
                    if before == f64::MAX {
                        continue;
                    }
                    let over = if wide > room { 100.0 * wide / room } else { 0.0 };
                    let cost = before + price + ((wide - mean) / room).powi(2) + over;
                    if cost < best[row][i].0 {
                        best[row][i] = (cost, from);
                    }
                }
            }
        }
        if best[many][n].0 == f64::MAX {
            break; // (there are not so many places to cut it)
        }
        let mut out = vec![];
        let mut end = n;
        for row in (1..=many).rev() {
            let from = best[row][end].1;
            out.insert(0, from..end);
            end = from;
        }
        widest = out;
        if fits(&widest) {
            break;
        }
    }
    widest
}

impl Paint {
    /// The bar at the top: the way to the list (`choose`), what is on the screen, and on the right the
    /// reservations, the settings while a song is sung, and the way back to the player.
    pub fn head(&mut self, f: &Phone, choose: bool, says: (&str, &str, &str), reserved: usize, settings: bool) {
        self.within(0.0, self.full.1);
        let (k, tall) = (f.k, f.of_two(TOP));
        self.rect((-MORE, -MORE, f.w + 2.0 * MORE, MORE + tall), 0.0, SHADE);
        let d = if f.lies { 38.0 } else { 42.0 } * k;
        let (y, gap) = ((tall - d) / 2.0, 5.0 * k);
        let mut right = f.w - 7.0 * k;
        for (key, icon, tip) in [("close", Icon::Cross, T::ToPlayer), ("setup", Icon::Sliders, T::Options), ("reservations", Icon::Queue, T::Reservations)] {
            if key == "setup" && !settings {
                continue;
            }
            right -= d;
            self.round(key, (right, y, d), icon, tip, false);
            if key == "reservations" && reserved > 0 {
                let (x, y, r) = (right + d - 6.0 * k, y + 6.0 * k, 9.0 * k);
                self.circle(x, y, r, GOOD);
                self.text_in(x, y, 1.6 * r, 12.0 * k, "center", DARK, &reserved.to_string());
            }
            right -= gap;
        }
        let mut left = 7.0 * k;
        if choose {
            self.round("choose", (left, y, d), Icon::List, T::Another, false);
            left += d;
        }
        let (words, under, color) = says;
        let (left, room) = (left + 9.0 * k, right - left - 16.0 * k);
        if under.is_empty() || f.lies {
            let words = if under.is_empty() { words.to_string() } else { format!("{words} — {under}") };
            self.line((left, tall / 2.0, room), 15.0 * k, "left", color, &words);
        } else {
            self.line((left, tall * 0.33, room), 15.0 * k, "left", color, words);
            self.line((left, tall * 0.7, room), 12.5 * k, "left", SOFT, under);
        }
    }

    /// The lines to sing, each over as many rows as it needs, the first above the second.
    pub fn folded(&mut self, page: &Page, lines: &[Line], now: f64) {
        let (x, y, w, h) = page.lyrics;
        let slot = h / 2.0;
        for (i, side) in shown(lines, now) {
            let pieces = &lines[i].pieces;
            let read = pieces.iter().any(|p| !p.ruby.is_empty());
            let high = HIGH[read as usize];
            // (smaller only where it needs more rows than there is room for)
            let mut letters = page.plan.letters;
            let mut all = rows(pieces, letters, w * 0.97);
            while all.len() as f64 * high * letters > slot + 0.5 && letters > 11.0 {
                letters *= 0.94;
                all = rows(pieces, letters, w * 0.97);
            }
            let each = high * letters;
            let top = y + side as f64 * slot + (slot - each * all.len() as f64) / 2.0;
            for (row, r) in all.into_iter().enumerate() {
                // (the readings are above the letters)
                let middle = top + (row as f64 + 0.5) * each + if read { letters * 0.18 } else { 0.0 };
                self.lyric((if side == 0 { x } else { x + w }, middle, w), letters, side == 1, &pieces[r], now);
            }
        }
    }

    /// A sentence in the place of the lyrics.
    pub fn unwritten(&mut self, page: &Page, words: &str) {
        let ((x, y, w, h), size) = (page.lyrics, 16.0 * page.k);
        let lines = lines_of(words, size, w).min(5);
        self.words((x, y + (h - lines as f64 * size * 1.35) / 2.0, w), size, lines, WHITE, words);
    }

    /// A sentence on a card over the notes; `allow`: a button with it asks for the microphone.
    pub fn told(&mut self, page: &Page, words: &str, allow: bool) {
        let ((x, y, w, h), k) = (page.plan.bar, page.k);
        let wide_on = (w - 24.0 * k).min(460.0 * k);
        let room = wide_on - 28.0 * k;
        let size = 15.0 * k;
        let lines = lines_of(words, size, room).min(4);
        let button = if allow { 46.0 * k } else { 0.0 };
        let tall = (lines as f64 * size * 1.35 + button + 22.0 * k).min(h);
        let (x, y) = (x + (w - wide_on) / 2.0, y + (h - tall) / 2.0);
        self.rect((x, y, wide_on, tall), 12.0 * k, "#0b1020f0");
        self.words((x + 14.0 * k, y + 11.0 * k, room), size, lines, WHITE, words);
        if allow {
            self.pill("allow", (x + 14.0 * k, y + tall - 50.0 * k, room, 40.0 * k), Icon::Mic, T::Allow, true);
        }
    }

    /// A sentence in the middle of the screen, with the way to the list below it.
    pub fn nothing(&mut self, f: &Phone, words: &str) {
        let (k, room) = (f.k, (f.w - 2.0 * EDGE * f.k).min(460.0 * f.k));
        let size = 17.0 * k;
        let lines = lines_of(words, size, room).min(5);
        let tall = lines as f64 * size * 1.35;
        let y = (f.of_two(TOP) + f.h) / 2.0 - (tall + 70.0 * k) / 2.0;
        self.words(((f.w - room) / 2.0, y, room), size, lines, WHITE, words);
        let long = room.min(280.0 * k);
        self.pill("choose", ((f.w - long) / 2.0, y + tall + 22.0 * k, long, 48.0 * k), Icon::List, T::Another, true);
    }

    /// A song that is being prepared; `tip`: a sentence for the meantime.
    pub fn waited_for(&mut self, f: &Phone, share: f32, (song, title, artist): (&str, &str, &str), tip: &str) {
        let (w, h, k) = (f.w, f.h, f.k);
        let top = f.of_two(TOP);
        // the cover over the words, or on its side beside them
        let (side, x, room) = if f.lies {
            let side = (h - top - 48.0 * k).min(w * 0.36);
            self.cover((w * 0.24 - side / 2.0, top + (h - top - side) / 2.0, side), 12.0 * k, song);
            (0.0, w * 0.46, w * 0.5)
        } else {
            let side = (w * 0.62).min(h * 0.36);
            (side, 2.0 * EDGE * k, w - 4.0 * EDGE * k)
        };
        let tall = side + if side > 0.0 { 22.0 * k } else { 0.0 } + 206.0 * k;
        let mut y = top + ((h - top - tall) / 2.0).max(4.0 * k);
        if side > 0.0 {
            self.cover(((w - side) / 2.0, y, side), 14.0 * k, song);
            y += side + 22.0 * k;
        }
        let mid = x + room / 2.0;
        self.line((mid, y + 12.0 * k, room), 21.0 * k, "center", WHITE, title);
        self.line((mid, y + 38.0 * k, room), 15.0 * k, "center", SOFT, artist);
        self.words((x, y + 60.0 * k, room), 15.0 * k, 2, WHITE, self.t(T::Preparing));
        let (y, long) = (y + 114.0 * k, room - 24.0 * k);
        self.rect((x + 12.0 * k, y, long, 6.0 * k), 3.0 * k, "#ffffff40");
        self.rect((x + 12.0 * k, y, long * share.clamp(0.0, 1.0) as f64, 6.0 * k), 3.0 * k, GOOD);
        self.text(mid, y + 24.0 * k, 16.0 * k, "center", WHITE, &format!("{:.0}%", share * 100.0));
        if !tip.is_empty() {
            self.words((x, y + 48.0 * k, room), 13.5 * k, 3, SOFT, tip);
        }
    }

    /// What works the song, below the lyrics; `skips`: it is in a part without lyrics.
    pub fn below(&mut self, f: &Phone, b: &Steering, skips: bool) {
        let (w, h, k) = (f.w, f.h, f.k);
        let top = h - f.of_two(BELOW);
        self.rect((-MORE, top, w + 2.0 * MORE, h - top + MORE), 0.0, SHADE);
        let at = b.seeking.map_or(b.at, |s| s * b.duration);
        let share = if b.duration > 0.0 { at / b.duration } else { 0.0 };
        let (icon, tip) = if b.playing { (Icon::Pause, T::Pause) } else { (Icon::Play, T::Play) };
        let (left, right) = (EDGE * k, w - EDGE * k);
        if f.lies {
            let half = top + (h - top) / 2.0;
            self.round("play", (left, half - 21.0 * k, 42.0 * k), icon, tip, true);
            self.round("again", (left + 50.0 * k, half - 19.0 * k, 38.0 * k), Icon::Again, T::Again, false);
            let end = right - 136.0 * k;
            self.pill("finish", (end, half - 20.0 * k, 136.0 * k, 40.0 * k), Icon::Flag, T::Finish, false);
            self.original((end - 126.0 * k, half - 20.0 * k, 118.0 * k, 40.0 * k), k, b.vocals > 0.0);
            self.other_key((end - 250.0 * k, half - 19.0 * k, 114.0 * k, 38.0 * k), k, b);
            let (x, end) = (left + 98.0 * k, end - 260.0 * k);
            self.text(x, half, 13.0 * k, "left", SOFT, &clock(at));
            self.text(end, half, 13.0 * k, "right", SOFT, &clock(b.duration));
            self.slider("seek", (x + 40.0 * k, half, (end - x - 80.0 * k).max(30.0), 6.0 * k), share, GOOD, T::Position);
            if skips {
                let long = 240.0 * k;
                self.pill("skip", ((w - long) / 2.0, top - 52.0 * k, long, 44.0 * k), Icon::Next, T::Skip, true);
            }
            return;
        }
        let y = top + 17.0 * k;
        self.text(left, y, 13.0 * k, "left", SOFT, &clock(at));
        self.text(right, y, 13.0 * k, "right", SOFT, &clock(b.duration));
        self.slider("seek", (left + 42.0 * k, y, right - left - 84.0 * k, 6.0 * k), share, GOOD, T::Position);
        let half = top + 62.0 * k;
        self.round("play", (left, half - 26.0 * k, 52.0 * k), icon, tip, true);
        self.round("again", (left + 60.0 * k, half - 22.0 * k, 44.0 * k), Icon::Again, T::Again, false);
        self.other_key((left + 115.0 * k, half - 22.0 * k, 128.0 * k, 44.0 * k), k, b);
        let x = left + 254.0 * k;
        self.original((x, half - 22.0 * k, right - x, 44.0 * k), k, b.vocals > 0.0);
        // (they have their places always: nothing moves under a finger)
        let (y, each) = (top + 98.0 * k, (right - left - 10.0 * k) / 2.0);
        let r = (left, y, each, 44.0 * k);
        if skips {
            self.pill("skip", r, Icon::Next, T::Skip, true);
        } else {
            self.rect(r, 22.0 * k, OFF.0);
            self.signed(r, Icon::Next, self.t(T::Skip), OFF.1);
        }
        self.pill("finish", (right - each, y, each, 44.0 * k), Icon::Flag, T::Finish, false);
    }

    /// The key, with a button on both sides.
    fn other_key(&mut self, (x, y, w, d): Area, k: f64, b: &Steering) {
        let half = y + d / 2.0;
        for (key, x, sign, on) in [("down", x, "−", b.key > -b.keys), ("up", x + w - d, "+", b.key < b.keys)] {
            if on {
                self.button(key, (x, y, d, d), d / 2.0, Some(PILL), self.t(if sign == "+" { T::KeyUp } else { T::KeyDown }));
            } else {
                self.rect((x, y, d, d), d / 2.0, OFF.0);
            }
            self.text(x + d / 2.0, half, 24.0 * k, "center", if on { WHITE } else { OFF.1 }, sign);
        }
        let mid = x + w / 2.0;
        if b.key != 0 {
            self.button("keep", (x + d, y, w - 2.0 * d, d), 8.0 * k, None, self.t(T::KeyKeep));
        }
        self.text_in(mid, y + d * 0.2, w - 2.0 * d, 11.0 * k, "center", SOFT, self.t(T::Key));
        let shown = if b.key == 0 { "0".to_string() } else { format!("{:+}", b.key) };
        self.text(mid, y + d * 0.62, 19.0 * k, "center", if b.key == 0 { WHITE } else { GOOD }, &shown);
    }

    /// The song's own singer, on or off.
    fn original(&mut self, (x, y, w, h): Area, k: f64, on: bool) {
        self.button("singer", (x, y, w, h), h / 2.0, Some(if on { ON } else { PILL }), self.t(if on { T::SingerOff } else { T::SingerOn }));
        let room = w - 66.0 * k;
        let (name, size) = (self.t(T::Singer), 13.0 * k);
        if wide(name, size) > room && name.contains(' ') {
            self.words((x + 13.0 * k, y + h / 2.0 - size * 1.2, room), size * 0.95, 2, WHITE, name);
        } else {
            self.text_in(x + 13.0 * k, y + h / 2.0, room, size, "left", WHITE, name);
        }
        self.switch((x + w - 47.0 * k, y + h / 2.0), k, on);
    }

    /// The page with the songs, or with the reservations; the songs it wants, as the first and how
    /// many.
    pub fn library<'a>(&mut self, f: &Phone, b: &Library, scores: &dyn Fn(&Entry) -> Vec<&'a Score>, scroll: &dyn Fn(&str) -> f64) -> (usize, usize) {
        self.hall(MORE);
        self.within(0.0, self.full.1);
        let (w, h, k) = (f.w, f.h, f.k);
        let (edge, tall) = (EDGE * k, f.of_two(TOP));
        self.rect((-MORE, -MORE, w + 2.0 * MORE, MORE + tall), 0.0, SHADE);
        let half = tall / 2.0;
        self.circle(edge + 15.0 * k, half, 15.0 * k, GOOD);
        self.sign(Icon::Mic, (edge + 8.0 * k, half - 7.5 * k, 14.0 * k, 14.0 * k), DARK);
        let d = if f.lies { 38.0 } else { 42.0 } * k;
        self.round("close", (w - 7.0 * k - d, half - d / 2.0, d), Icon::Cross, T::ToPlayer, false);
        // (the songs are where the panel with the reservations is closed)
        let tabs = [("queue-close", self.t(T::Songs).to_string(), !b.queued), ("reservations", self.counted(T::Reservations, b.reserved.len()), b.queued)];
        // the names of the two parts and the box to search in: below each other, or in one bar
        let mut top = tall;
        let room = w - 2.0 * edge;
        if f.lies {
            self.tabs((edge + 40.0 * k, 0.0, 260.0 * k, tall), k, None, &tabs);
            if !b.queued {
                let x = edge + 312.0 * k;
                self.search(b.field, (x, (tall - 40.0 * k) / 2.0, w - x - 58.0 * k), 40.0 / 44.0 * k, b.query);
            }
            top += 8.0 * k;
        } else {
            match b.says {
                Some(words) => self.line((edge + 40.0 * k, half, room - 92.0 * k), 15.0 * k, "left", GOOD, words),
                None => self.text_in(edge + 40.0 * k, half, room - 92.0 * k, 21.0 * k, "left", WHITE, self.t(T::Name)),
            }
            self.tabs((0.0, top, w, TABS * k), k, Some("#0b102066"), &tabs);
            top += TABS * k;
            if !b.queued {
                self.search(b.field, (edge, top + 10.0 * k, room), k, b.query);
                top += 64.0 * k;
            }
        }
        // (with the keyboard on the screen there is no room for the song below the list)
        let waiting = b.waiting.filter(|_| h > 330.0 * k || f.lies && h > 260.0 * k);
        let foot = if waiting.is_some() { STRIP * k } else { 0.0 };
        let area = (edge, top, w - edge, (h - top - foot).max(40.0));
        let (columns, row) = (if f.lies { 2 } else { 1 }, ROW * k);
        let key = list_key(b.query);
        let rows = (area.3 / row).ceil() as usize + 1;
        let first = ((scroll(&key) / row).max(0.0) as usize).saturating_sub(rows);
        if b.queued {
            self.queue_page(f, area, b.reserved, scroll("reserved"));
        } else if let Some(found) = b.found {
            if found.total == 0 {
                self.words((edge, top + (area.3 * 0.3).min(90.0 * k), room), 16.0 * k, 2, SOFT, self.t(if b.query.trim().is_empty() { T::NoSongs } else { T::NoMatch }));
            }
            let gap = 8.0 * k;
            let each = (room - gap * (columns - 1) as f64) / columns as f64;
            self.scrolled(&key, area, found.total.div_ceil(columns) as f64 * row + 8.0 * k, |p| {
                for (i, song) in found.list.iter().enumerate() {
                    let i = found.from + i;
                    let at = ((i % columns) as f64 * (each + gap), (i / columns) as f64 * row, each, row - gap);
                    p.song(at, k, song, &scores(song), b.reserved.iter().position(|r| r.song.path == song.path));
                }
            });
        }
        if let Some((song, key, name)) = waiting {
            let y = h - foot;
            self.rect((-MORE, y, w + 2.0 * MORE, foot + MORE), 0.0, "#0b1020e8");
            let long = (room * 0.45).min(230.0 * k);
            self.row((edge - 6.0 * k, y + 4.0 * k, room - long, foot - 8.0 * k), k, &song.path, &song.title, &song.artist);
            self.pill(key, (w - edge - long, y + 13.0 * k, long, 46.0 * k), Icon::Mic, name, true);
        }
        (first * columns, rows * 3 * columns)
    }

    /// A song of the list, with its best score and its `place` among the reserved ones.
    fn song(&mut self, (x, y, w, h): Area, k: f64, song: &Entry, scores: &[&Score], place: Option<usize>) {
        self.button(&song.key(), (x, y, w, h), 12.0 * k, Some(CARD), "");
        let half = y + h / 2.0;
        let long = if scores.is_empty() { 0.0 } else { 72.0 * k };
        self.row((x, y, w - 58.0 * k - long, h), k, &song.path, &song.title, &song.artist);
        self.plus(song, (x + w - 50.0 * k, half), k, place);
        if scores.is_empty() {
            return;
        }
        let r = (x + w - 56.0 * k - long, half - 19.0 * k, long, 38.0 * k);
        self.button(&song.scores_key(), r, 19.0 * k, Some(PILL), self.t(T::Scores));
        match best(scores) {
            Some(s) => self.text_in(r.0 + long / 2.0, half, long - 12.0 * k, 15.0 * k, "center", GOOD, &format!("{:.3}", s.points)),
            None => self.sign(Icon::Podium, (r.0 + long / 2.0 - 8.0 * k, half - 8.0 * k, 16.0 * k, 16.0 * k), WHITE),
        }
    }

    fn queue_page(&mut self, f: &Phone, (x, y, w, h): Area, reserved: &[Reserved], scrolled: f64) {
        let k = f.k;
        let room = w - EDGE * k;
        if reserved.is_empty() {
            let y = y + (h * 0.28).max(16.0 * k);
            self.words((x, y, room), 17.0 * k, 2, WHITE, self.t(T::NoneReserved));
            self.words((x, y + 34.0 * k, room), 14.0 * k, 3, SOFT, self.t(T::ReserveHere));
            return;
        }
        let long = 150.0 * k;
        let r = (x + room - long, y + 9.0 * k, long, 38.0 * k);
        self.button("queue-clear", r, 19.0 * k, Some(PILL), "");
        self.text_in(r.0 + long / 2.0, r.1 + r.3 / 2.0, long - 20.0 * k, 14.0 * k, "center", WHITE, self.t(T::RemoveAll));
        self.waiting_list((x, y + 48.0 * k, w, (h - 48.0 * k).max(40.0)), EDGE * k, k, reserved, scrolled);
    }

    /// The result; `next`: another song follows (and in how many seconds, when it begins by itself),
    /// `scores`: there are some to look at.
    pub fn result_page(&mut self, f: &Phone, judged: &Judged, beside: &Beside, next: Option<Option<f64>>, scores: bool) {
        let (w, h, k) = (f.w, f.h, f.k);
        let (edge, gap) = (EDGE * k, 10.0 * k);
        let room = w - 2.0 * edge;
        // what can be done next: two beside each other, or all of them on its side
        let all = [("next", Icon::Next, T::Next, next.is_some()), ("again", Icon::Again, T::Again, true), ("choose", Icon::List, T::Another, true), ("scores", Icon::Podium, T::Scores, scores)];
        let buttons: Vec<_> = all.into_iter().filter(|b| b.3).collect();
        let columns = if f.lies { buttons.len() } else { 2 };
        let lines = buttons.len().div_ceil(columns);
        let tall = if f.lies { 44.0 } else { 48.0 } * k;
        let top = h - lines as f64 * (tall + gap) - 2.0 * k;
        for (i, (key, icon, name, _)) in buttons.iter().enumerate() {
            // (one that is left over has the whole width)
            let many = if i / columns + 1 == lines && buttons.len() % columns != 0 { buttons.len() % columns } else { columns };
            let each = (room - (many - 1) as f64 * gap) / many as f64;
            let left = next.flatten().filter(|_| *key == "next");
            let name = self.next_name(*name, left);
            let r = (edge + (i % columns) as f64 * (each + gap), top + (i / columns) as f64 * (tall + gap), each, tall);
            self.pill_of(key, r, *icon, &name, i == 0);
        }
        // the score and its parts, as large as there is room for them
        let from = f.of_two(TOP) + 6.0 * k;
        let card = (edge * 0.7, from, w - edge * 1.4, top - gap - from);
        self.rect(card, 14.0 * k, "#0b1020d0");
        let (left, right) = (card.0 + 14.0 * k, card.0 + card.2 - 14.0 * k);
        if f.lies {
            let mid = card.0 + card.2 * 0.44;
            let u = (card.3 / 236.0).min(1.3 * k);
            let y = card.1 + (card.3 - 236.0 * u) / 2.0;
            self.points((left, y + 8.0 * u, mid - left - 14.0 * k), u, judged, beside);
            self.found((left, y + 172.0 * u, mid - left - 14.0 * k), u, judged);
            self.parts((mid, y + 12.0 * u, right - mid), u, judged);
            self.stretches((mid, y + 156.0 * u, right - mid), u, judged);
        } else {
            let u = (card.3 / 440.0).min(1.3 * k);
            let y = card.1 + (card.3 - 440.0 * u) / 2.0;
            self.points((left, y + 10.0 * u, right - left), u, judged, beside);
            self.parts((left, y + 166.0 * u, right - left), u, judged);
            self.stretches((left, y + 302.0 * u, right - left), u, judged);
            self.found((left, y + 384.0 * u, right - left), u, judged);
        }
    }

    /// The points, and what they are next to the song's other scores: 150 units high.
    fn points(&mut self, (x, y, w): (f64, f64, f64), u: f64, judged: &Judged, beside: &Beside) {
        let mid = x + w / 2.0;
        self.text(mid, y + 10.0 * u, 15.0 * u, "center", WHITE, self.t(T::Score));
        if judged.total <= 0.0 {
            self.words((x, y + 48.0 * u, w), 16.0 * u, 3, WHITE, self.t(T::NotHeard));
            return;
        }
        let whole = format!("{:.0}", judged.total.trunc());
        let (long, small) = (wide(&whole, 66.0 * u), wide(".000", 30.0 * u));
        let left = mid - (long + small) / 2.0;
        self.text(left + long, y + 58.0 * u, 66.0 * u, "right", GOOD, &whole);
        self.text(left + long + 2.0 * u, y + 69.0 * u, 30.0 * u, "left", GOOD, &format!("{:.3}", judged.total - judged.total.trunc())[1..]);
        self.text(left + long + small + 15.0 * u, y + 72.0 * u, 14.0 * u, "left", WHITE, self.t(T::Points));
        let (one, two) = (y + 108.0 * u, y + 130.0 * u);
        self.text_in(mid, one, w, 14.5 * u, "center", if beside.better { GOOD } else { WHITE }, &beside.now);
        self.text_in(mid, if beside.now.is_empty() { one } else { two }, w, 13.0 * u, "center", SOFT, &beside.before);
    }

    /// The five parts of the score: 130 units high.
    fn parts(&mut self, (x, y, w): (f64, f64, f64), u: f64, judged: &Judged) {
        let parts = [(T::Pitch, judged.pitch), (T::Timing, judged.timing), (T::Steady, judged.steady), (T::Expression, judged.expression), (T::Technique, judged.technique)];
        let (names, long) = (88.0 * u, w - 128.0 * u);
        for (i, (name, v)) in parts.into_iter().enumerate() {
            let half = y + (13.0 + 26.0 * i as f64) * u;
            self.text_in(x, half, names - 6.0 * u, 14.0 * u, "left", WHITE, self.t(name));
            self.rect((x + names, half - 5.0 * u, long, 10.0 * u), 5.0 * u, "#ffffff24");
            self.rect((x + names, half - 5.0 * u, long * v as f64, 10.0 * u), 5.0 * u, if v >= 0.7 { GOOD } else { FILLED });
            self.text(x + w, half, 15.0 * u, "right", WHITE, &format!("{:.0}", v * 100.0));
        }
    }

    /// The song's six parts: 70 units high.
    fn stretches(&mut self, (x, y, w): (f64, f64, f64), u: f64, judged: &Judged) {
        self.text(x, y + 9.0 * u, 13.0 * u, "left", SOFT, self.t(T::Sections));
        let (y, tall, cell) = (y + 22.0 * u, 46.0 * u, (w + 5.0 * u) / SECTIONS as f64);
        for (i, v) in judged.sections.iter().enumerate() {
            let r = (x + i as f64 * cell, y, cell - 5.0 * u, tall);
            self.rect(r, 5.0 * u, "#ffffff18");
            if let Some(v) = v {
                let up = tall * *v as f64;
                self.rect((r.0, y + tall - up, r.2, up), 5.0 * u, "#2f9bffb0");
                self.text(r.0 + r.2 / 2.0, y + tall / 2.0, 15.0 * u, "center", WHITE, &format!("{:.0}", v * 100.0));
            }
        }
    }

    /// How often each technique was heard: 50 units high.
    fn found(&mut self, (x, y, w): (f64, f64, f64), u: f64, judged: &Judged) {
        let names = [T::Scoop, T::Kobushi, T::Fall, T::Vibrato];
        let each = w / 4.0;
        for (i, (t, name)) in TECHNIQUES.iter().zip(names).enumerate() {
            let mid = x + (i as f64 + 0.5) * each;
            self.text_in(mid, y + 9.0 * u, each - 6.0 * u, 13.0 * u, "center", SOFT, self.t(name));
            self.icon(*t, (mid - 26.0 * u, y + 24.0 * u, 22.0 * u, 15.0 * u), "#ffb3e6");
            self.text(mid + 4.0 * u, y + 32.0 * u, 21.0 * u, "left", WHITE, &judged.count(*t).to_string());
        }
    }

    /// A sheet from the lower edge, `tall` high at most, with a name and a cross; a tap beside it
    /// closes it.  Where its content begins, how wide that is, and how high it can be.
    fn sheet_up(&mut self, f: &Phone, key: &str, name: T, tall: f64) -> Area {
        let (w, h, k) = (f.w, f.h, f.k);
        self.button(&format!("{key}-away"), (-MORE, -MORE, w + 2.0 * MORE, h + 2.0 * MORE), 0.0, Some("#05070fb8"), "");
        let wide = w.min(560.0 * k);
        let tall = tall.min(h - 16.0 * k);
        let (x, y) = ((w - wide) / 2.0, h - tall);
        // (a tap on the sheet itself does nothing)
        self.button("panel", (x, y, wide, tall + MORE), 20.0 * k, Some(SHEET), "");
        if let Some(Value::Obj(v)) = self.shapes.last_mut() {
            v.push(("over".into(), "#00000000".into()));
        }
        let (left, room) = (x + 18.0 * k, wide - 36.0 * k);
        self.text_in(left, y + 29.0 * k, room - 56.0 * k, 19.0 * k, "left", WHITE, self.t(name));
        self.round(&format!("{key}-close"), (x + wide - 52.0 * k, y + 8.0 * k, 42.0 * k), Icon::Cross, T::Close, false);
        (left, y + 58.0 * k, room, tall - 58.0 * k)
    }

    /// The reserved songs over a song that is sung.
    pub fn reserved_sheet(&mut self, f: &Phone, reserved: &[Reserved], scrolled: f64) {
        let k = f.k;
        let tall = (58.0 + 48.0 + reserved.len().clamp(3, 6) as f64 * ROW + 16.0) * k;
        let (x, y, w, h) = self.sheet_up(f, "queue", T::Reservations, tall);
        // (the list's bar has the margin on the right)
        self.queue_page(f, (x, y - 6.0 * k, w + EDGE * k, h), reserved, scrolled);
    }

    /// The scores of a song, the newest first.
    pub fn scores_sheet(&mut self, f: &Phone, song: &Entry, all: &[&Score]) {
        let (k, row) = (f.k, 54.0 * f.k);
        let tall = 58.0 * k + 34.0 * k + all.len().clamp(2, 7) as f64 * row + 14.0 * k;
        let (x, y, w, h) = self.sheet_up(f, "scores", T::Scores, tall);
        let top = best(all);
        let points = top.map(|b| format!("{} {:.3}", self.t(T::Best), b.points)).unwrap_or_default();
        self.line((x, y + 8.0 * k, w - 118.0 * k), 14.0 * k, "left", SOFT, &song.name());
        self.text_in(x + w, y + 8.0 * k, 112.0 * k, 15.0 * k, "right", GOOD, &points);
        self.scrolled(&format!("{}-list", song.scores_key()), (x, y + 28.0 * k, w + 10.0 * k, h - 28.0 * k), all.len() as f64 * row + 8.0 * k, |p| {
            for (i, score) in all.iter().rev().enumerate() {
                let (y, tall) = (i as f64 * row, row - 7.0 * k);
                let first = top.is_some_and(|t| std::ptr::eq(t, *score));
                p.rect((0.0, y, w, tall), 10.0 * k, if first { "#ffd84a24" } else { CARD });
                let (day, hour) = score.moment(p.ja);
                let mut more = vec![hour];
                more.extend(score.until.map(|at| p.t(T::Until).replace("{}", &clock(at))));
                more.extend((score.key != 0).then(|| format!("{} {:+}", p.t(T::Key), score.key)));
                let room = w - 130.0 * k;
                p.line((12.0 * k, y + tall * 0.32, room), 15.0 * k, "left", WHITE, &day);
                p.line((12.0 * k, y + tall * 0.72, room), 12.5 * k, "left", SOFT, &more.join(" · "));
                p.text(w - 12.0 * k, y + tall / 2.0, 20.0 * k, "right", if first { GOOD } else { WHITE }, &format!("{:.3}", score.points));
            }
        });
    }

    /// The settings while a song is sung; `allow`: the microphone is not allowed yet.
    pub fn settings_sheet(&mut self, f: &Phone, vocals: f32, natural: bool, allow: bool) {
        let k = f.k;
        let help = self.t(T::NaturalHelp);
        let room = f.w.min(560.0 * k) - 36.0 * k;
        let lines = lines_of(help, 13.0 * k, room - 62.0 * k).min(6);
        let words = lines as f64 * 13.0 * 1.35 * k;
        let tall = (58.0 + 96.0 + 44.0 + 10.0 + 14.0 + if allow { 56.0 } else { 0.0 }) * k + words;
        let (x, y, w, _) = self.sheet_up(f, "setup", T::Options, tall);
        let right = x + w;
        // the song's own singer: on or off, and how loud
        let on = vocals > 0.0;
        self.button("singer-on", (x - 8.0 * k, y, w + 16.0 * k, 50.0 * k), 12.0 * k, None, self.t(if on { T::SingerOff } else { T::SingerOn }));
        self.text_in(x, y + 25.0 * k, w - 60.0 * k, 16.0 * k, "left", WHITE, self.t(T::Singer));
        self.switch((right - 42.0 * k, y + 25.0 * k), 1.1 * k, on);
        self.slider("vocals", (x, y + 68.0 * k, w - 58.0 * k, 6.0 * k), vocals as f64 / 100.0, WHITE, T::VocalsHelp);
        self.text(right, y + 68.0 * k, 15.0 * k, "right", WHITE, &format!("{vocals:.0}%"));
        let y = y + 96.0 * k;
        let high = 44.0 * k + words;
        self.button("natural", (x - 8.0 * k, y, w + 16.0 * k, high), 12.0 * k, None, "");
        self.text_in(x, y + 21.0 * k, w - 60.0 * k, 16.0 * k, "left", WHITE, self.t(T::Natural));
        self.switch((right - 42.0 * k, y + 21.0 * k), 1.1 * k, natural);
        self.paragraph((x, y + 38.0 * k, w - 62.0 * k), 13.0 * k, lines, SOFT, help);
        if allow {
            self.pill("allow", (x, y + high + 10.0 * k, w, 46.0 * k), Icon::Mic, T::Allow, true);
        }
    }

    /// Text over several lines that begin at the left.
    fn paragraph(&mut self, (x, y, w): (f64, f64, f64), size: f64, lines: usize, color: &str, text: &str) {
        self.words((x, y, w), size, lines, color, text);
        if let Some(Value::Obj(v)) = self.shapes.last_mut() {
            for (key, value) in v.iter_mut() {
                match key.as_str() {
                    "x" => *value = num(x),
                    "align" => *value = s("left"),
                    _ => {}
                }
            }
        }
    }
}

/// How many lines a text needs in this room, about.
fn lines_of(text: &str, size: f64, room: f64) -> usize {
    // (words of letters are not cut, so a line is rarely full)
    let full = if text.contains(' ') { 0.92 } else { 0.98 };
    (wide(text, size) / (room * full)).ceil().max(1.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::melody::{Melody, Note};
    use crate::queue::Queue;
    use crate::remote::tests::{keys, number};
    use crate::score::Technique;

    /// Phones, the same with the keyboard on the screen, and tablets.
    const SIZES: [(f64, f64); 10] =
        [(360.0, 590.0), (412.0, 840.0), (448.0, 920.0), (360.0, 320.0), (448.0, 520.0), (640.0, 340.0), (930.0, 410.0), (930.0, 190.0), (800.0, 1220.0), (1280.0, 760.0)];

    fn pieces(words: &str) -> Vec<Piece> {
        words.split('|').map(|w| w.split_once('/').unwrap_or((w, ""))).map(|(text, ruby)| Piece { text: text.into(), ruby: ruby.into(), start: 0.0, end: 1.0 }).collect()
    }

    fn folded(words: &str, room: f64) -> Vec<String> {
        let all = pieces(words);
        rows(&all, 20.0, room).into_iter().map(|r| all[r].iter().map(|p| p.text.as_str()).collect()).collect()
    }

    #[test]
    fn a_line_is_folded_where_a_word_begins() {
        // (letters of 20 points: a full one is as wide)
        let line = "真夜中/まよなか|の|ド|ア|を|た|た|き|帰/かえ|ら|な|い|で|と|泣/な|い|た";
        assert_eq!(folded(line, 400.0), ["真夜中のドアをたたき帰らないでと泣いた"]);
        assert_eq!(folded(line, 230.0), ["真夜中のドアをたたき", "帰らないでと泣いた"]);
        assert_eq!(folded("Never |gonna |give |you |up, |never |gonna |let |you |down", 300.0), ["Never gonna give you up, ", "never gonna let you down"]);
        // no row begins with a mark, a small letter or a long sound, or ends with a bracket
        for (line, room) in [("あ|あ|あ|あ|あ|、|あ|あ|あ|あ", 100.0), ("カ|カ|カ|カ|カ|ー|カ|カ|カ|カ", 100.0), ("あ|あ|あ|あ|あ|っ|あ|あ|あ|あ", 100.0), ("あ|あ|あ|あ|「|あ|あ|あ|あ|」", 100.0)] {
            for row in folded(line, room) {
                assert!(!row.starts_with(['、', 'ー', 'っ', '」']) && !row.ends_with('「'), "{row:?} of {line}");
            }
        }
        // the pieces of a word stay together, whatever the room
        assert_eq!(folded("Su|per|ca|li|fra|gi|lis|tic", 60.0).len(), 1);
        assert!(folded("", 100.0).len() <= 1);
        // the readings need room as well
        assert_eq!(folded("心/こころのこえ|心/こころのこえ", 100.0), ["心", "心"]);
    }

    fn overlap(a: Area, b: Area) -> bool {
        a.0 + a.2 > b.0 + 0.1 && b.0 + b.2 > a.0 + 0.1 && a.1 + a.3 > b.1 + 0.1 && b.1 + b.3 > a.1 + 0.1
    }

    #[test]
    fn the_parts_of_a_song_lie_beside_each_other() {
        for (w, h) in SIZES {
            let f = Phone::of(w, h);
            let page = f.page();
            let mut parts = vec![(0.0, 0.0, w, f.of_two(TOP)), page.plan.bar];
            if page.counted {
                parts.extend(page.plan.counts);
            }
            assert_eq!(page.counted, h > 560.0 || w > h && h > 330.0, "{w} × {h}");
            parts.push(page.lyrics);
            // (with the keyboard on the screen no song is sung)
            if h > 330.0 {
                parts.push((0.0, h - f.of_two(BELOW), w, f.of_two(BELOW)));
            }
            for (i, a) in parts.iter().enumerate() {
                assert!(a.0 >= 0.0 && a.0 + a.2 <= w + 0.1 && a.2 > 0.0 && a.3 > 0.0, "{w} × {h}: {a:?}");
                for b in &parts[i + 1..] {
                    assert!(!overlap(*a, *b), "{w} × {h}: {a:?} {b:?}");
                }
            }
            if h > 330.0 {
                assert!(page.plan.letters >= 14.0, "{w} × {h}: {}", page.plan.letters);
            }
        }
    }

    fn songs() -> Vec<Entry> {
        (0..60).map(|i| Entry { path: format!("/m/{i}.flac"), title: format!("Song {i} with a name that is rather long for a phone"), artist: "Somebody".into(), duration: 200.0 }).collect()
    }

    /// Everything lies on the phone, what is tapped is large enough and lies beside what else is; the
    /// keys.
    fn on_the_phone(p: &Paint, (w, h): (f64, f64), of: &str) -> Vec<String> {
        // (what lies behind goes on under the phone's own bars)
        let (behind, on): (Vec<Value>, Vec<Value>) = p.shapes.iter().cloned().partition(|v| number(v, "x") <= -MORE);
        let on: Vec<Value> = on.into_iter().filter(|v| v.str_of("kind") != "lyric").collect();
        for v in on.iter().filter(|v| v.str_of("kind") == "words") {
            assert!(number(v, "y") + number(v, "lines") * number(v, "size") * 1.3 <= h + 1.0, "{of}: {v:?}");
        }
        // (a sheet lies over the page)
        let sheet = p.shapes.iter().position(|v| v.str_of("key").ends_with("-away")).unwrap_or(0);
        let buttons: Vec<(String, Area)> = p.shapes[sheet..]
            .iter()
            .filter(|v| v.str_of("kind") == "button" && number(v, "x") > -MORE && v.str_of("key") != "panel")
            .map(|v| (v.str_of("key").to_string(), (number(v, "x"), number(v, "y"), number(v, "w"), number(v, "h"))))
            .collect();
        for (i, (key, a)) in buttons.iter().enumerate() {
            assert!(a.2 >= 32.0 && a.3 >= 32.0, "{of}: {key} is small: {a:?}");
            for (other, b) in &buttons[i + 1..] {
                assert!(!overlap(*a, *b), "{of}: {key} {a:?} and {other} {b:?}");
            }
        }
        let mut keys = keys(&on, (w, h), of);
        keys.retain(|k| k != "panel");
        keys.extend(behind.iter().map(|v| v.str_of("key").to_string()).filter(|k| !k.is_empty()));
        keys
    }

    #[test]
    fn everything_lies_on_every_phone() {
        let songs = songs();
        let mut queue = Queue::default();
        songs[3..33].iter().for_each(|e| assert!(queue.add(e.clone(), "The phone of somebody", false)));
        let scores: Vec<Score> = (0..12).map(|i| Score { when: 1_800_000_000 + i * 86_400, song: songs[0].clone(), points: 80.0 + i as f64, key: i as i32 - 3, until: (i == 4).then_some(61.0) }).collect();
        let all: Vec<&Score> = scores.iter().collect();
        for (w, h) in SIZES {
            let f = Phone::of(w, h);
            for ja in [false, true] {
                let new = || {
                    let mut p = Paint::new(w, h, ja);
                    p.within(0.0, h);
                    p
                };
                let of = |page: &str| format!("{page} at {w} × {h}, {ja}");
                // the songs and the reservations
                let found = Found { from: 0, total: 60, list: songs[..30].to_vec() };
                for (query, queued, waiting) in [("", false, true), ("song", false, false), ("", true, true)] {
                    let mut p = new();
                    let b = Library { says: None, field: "query", query, found: Some(&found), waiting: waiting.then_some((&songs[1], "next", T::SingNow)), reserved: if queued { queue.all() } else { &queue.all()[..2] }, queued };
                    let (first, count) = p.library(&f, &b, &|e| if e.path == songs[0].path { all.clone() } else { vec![] }, &|_| 0.0);
                    assert!(first == 0 && (6..=200).contains(&count), "{count}");
                    let keys = on_the_phone(&p, (w, h), &of("songs"));
                    let has = |k: &str| keys.iter().any(|key| key == k);
                    assert!(has("close") && has("reservations") && has("queue-close"));
                    assert_eq!(has("queue-clear"), queued);
                    assert_eq!((has(&songs[0].key()), has(&songs[0].reserve_key()), has(&songs[0].scores_key()), has(&songs[1].scores_key())), (!queued, !queued, !queued, false));
                    assert_eq!(has("clear"), !query.is_empty());
                }
                for list in [&queue.all()[..0], &queue.all()[..2], queue.all()] {
                    let mut p = new();
                    p.reserved_sheet(&f, list, 0.0);
                    on_the_phone(&p, (w, h), &of("the reserved ones"));
                }
                for list in [&all[..0], &all[..1], &all] {
                    let mut p = new();
                    p.scores_sheet(&f, &songs[0], list);
                    on_the_phone(&p, (w, h), &of("scores"));
                }
                if h < 330.0 {
                    continue; // (the keyboard is on the screen only while a song is looked for)
                }
                // a song that is prepared, one that cannot be sung
                let mut p = new();
                p.waited_for(&f, 0.4, (&songs[0].path, &songs[0].title, "Somebody"), p.t(T::Headphones));
                p.head(&f, true, ("", "", WHITE), 0, false);
                assert!(on_the_phone(&p, (w, h), &of("prepared")).contains(&"choose".to_string()));
                for why in [T::Choose, T::NoAnswer, T::TooLong] {
                    let mut p = new();
                    p.nothing(&f, p.t(why));
                    p.head(&f, false, (&songs[0].title, "Somebody", WHITE), 3, false);
                    assert_eq!(on_the_phone(&p, (w, h), &of("nothing")), ["choose", "close", "reservations"]);
                }
                // the score
                let judged = Judged { total: 92.431, pitch: 0.93, timing: 0.8, steady: 0.7, expression: 0.6, technique: 0.5, sections: [Some(0.9); SECTIONS], marks: vec![(Technique::Fall, 1.5)], notes: vec![Some(0.9)], ..Judged::default() };
                let beside = Beside { now: "New best!".into(), better: true, before: "Best before 91.000 · Last time 80.123".into() };
                for (total, next, scores) in [(92.431, Some(Some(12.3)), true), (0.0, None, false), (100.0, Some(None), true)] {
                    let mut p = new();
                    p.result_page(&f, &Judged { total, ..judged.clone() }, &beside, next, scores);
                    p.head(&f, false, (&songs[0].title, "Somebody", WHITE), 12, false);
                    let keys = on_the_phone(&p, (w, h), &of("score"));
                    assert_eq!(keys.contains(&"next".to_string()), next.is_some());
                    assert!(keys.contains(&"again".to_string()) && keys.contains(&"choose".to_string()));
                }
                // while a song is sung, and its settings
                for (skips, vocals, key) in [(true, 0.0, 6), (false, 80.0, -6), (true, 100.0, 0)] {
                    let mut p = new();
                    let page = f.page();
                    let notes = [Note { start: 1.0, end: 2.0, semitone: 60, sure: 1.0 }];
                    let melody = Melody { notes: notes.to_vec(), step: 0.0116, ..Melody::default() };
                    p.bar(&page.plan, &melody, (0.0, 8.0), &judged, &[], 0.0, 1.5);
                    p.counts(&page.plan, &judged, &notes, 1.5);
                    p.told(&page, p.t(T::PhoneMic), true);
                    let line = |start: f64| Line { start, end: start + 3.0, pieces: pieces("真夜中/まよなか|の|ド|ア|を|た|た|き|帰/かえ|ら|な|い|で|と|泣/な|い|た|真夜中/まよなか|の|ド|ア|を|た|た|き"), syllables: vec![] };
                    p.folded(&page, &[line(1.0), line(4.0)], 1.5);
                    p.head(&f, true, (&songs[0].title, "Somebody", WHITE), 2, true);
                    let works = Steering { playing: true, at: 61.0, duration: 200.0, seeking: None, key, keys: 6, vocals, natural: true };
                    p.below(&f, &works, skips);
                    let lyrics: Vec<&Value> = p.shapes.iter().filter(|v| v.str_of("kind") == "lyric").collect();
                    assert!(lyrics.len() >= 2);
                    for v in lyrics {
                        let (y, size) = (number(v, "y"), number(v, "size"));
                        assert!([page.lyrics.0, page.lyrics.0 + page.lyrics.2].iter().any(|x| (x - number(v, "x")).abs() < 0.1) && number(v, "w") <= page.lyrics.2 + 0.1);
                        assert!(y - size >= page.lyrics.1 - 1.0 && y + size * 0.6 <= page.lyrics.1 + page.lyrics.3 + 1.0, "{}: {v:?} {:?}", of("sung"), page.lyrics);
                    }
                    let keys = on_the_phone(&p, (w, h), &of("sung"));
                    for k in ["play", "again", "seek", "singer", "finish", "choose", "setup", "reservations", "close", "allow"] {
                        assert!(keys.iter().any(|key| key == k), "{k}");
                    }
                    let has = |k: &str| keys.iter().any(|key| key == k);
                    assert_eq!((has("skip"), has("up"), has("down"), has("keep")), (skips, key < 6, key > -6, key != 0));
                    let mut p = new();
                    p.settings_sheet(&f, vocals, true, skips);
                    let keys = on_the_phone(&p, (w, h), &of("settings"));
                    assert_eq!(keys.contains(&"allow".to_string()), skips);
                    assert!(["singer-on", "vocals", "natural", "setup-close", "setup-away"].iter().all(|k| keys.contains(&k.to_string())), "{keys:?}");
                }
            }
        }
    }
}
