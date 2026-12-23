//! What the karaoke screen shows, as shapes the player draws (`docs/components.md`, "A stage"):
//! the pitch bar with the notes to sing and the line that was sung, the techniques counted so
//! far, the expression gauge, the song's six sections, two lines of lyrics, and the result.

use ump_addon::json::{obj, Value};

use crate::melody::{Melody, Note};
use crate::score::{off, section, Judged, Sung, Technique, SECTIONS, TECHNIQUES};
use crate::text::{text, T};
use crate::words::Line;

/// The seconds a page of the pitch bar shows.
const PAGE_S: f64 = 8.0;

pub const WHITE: &str = "#ffffff";
pub const SOFT: &str = "#ffffffb0";
const PANEL: &str = "#0b1020b8";
pub const GOOD: &str = "#ffd84a";
const POOR: &str = "#ff6a4d";
const VOICE: &str = "#7df3ff";
const NOW: &str = "#ffe14d";
/// The lyrics: before and after they are sung.
const TO_SING: &str = "#ffffff";
const FILLED: &str = "#2f9bff";
const EDGE: &str = "#101426";

pub fn num(v: f64) -> Value {
    Value::Num((v * 100.0).round() / 100.0)
}

pub fn s(v: &str) -> Value {
    Value::Str(v.to_string())
}

/// The shapes of one picture.
pub struct Paint {
    pub shapes: Vec<Value>,
    /// the part of the screen drawn on: its height and where it begins
    pub w: f64,
    pub h: f64,
    top: f64,
    /// the whole screen
    pub full: (f64, f64),
    pub ja: bool,
}

/// A rectangle: left, top, width, height.
pub type Area = (f64, f64, f64, f64);

impl Paint {
    pub fn new(w: f64, h: f64, ja: bool) -> Paint {
        let full = (w.max(200.0), h.max(150.0));
        Paint { shapes: vec![], w: full.0, h: full.1, top: 0.0, full, ja }
    }

    /// From now on heights are those of the part of the screen that begins at `top` and is `h` high.
    pub fn within(&mut self, top: f64, h: f64) {
        (self.top, self.h) = (top, h.max(100.0));
    }

    pub fn t(&self, t: T) -> &'static str {
        text(self.ja, t)
    }

    pub fn rect(&mut self, (x, y, w, h): Area, round: f64, fill: &str) {
        self.shapes.push(obj(vec![("kind", s("rect")), ("x", num(x)), ("y", num(self.top + y)), ("w", num(w)), ("h", num(h)), ("round", num(round)), ("fill", s(fill))]));
    }

    fn frame(&mut self, (x, y, w, h): Area, round: f64, line: &str, thick: f64) {
        self.shapes.push(obj(vec![
            ("kind", s("rect")),
            ("x", num(x)),
            ("y", num(self.top + y)),
            ("w", num(w)),
            ("h", num(h)),
            ("round", num(round)),
            ("line", s(line)),
            ("thick", num(thick)),
        ]));
    }

    pub fn path(&mut self, points: &[(f64, f64)], line: &str, thick: f64) {
        if points.len() > 1 {
            let p = points.iter().flat_map(|p| [num(p.0), num(self.top + p.1)]).collect();
            self.shapes.push(obj(vec![("kind", s("path")), ("points", Value::Arr(p)), ("line", s(line)), ("thick", num(thick))]));
        }
    }

    /// A filled shape without dents.
    pub fn solid(&mut self, points: &[(f64, f64)], fill: &str) {
        let p = points.iter().flat_map(|p| [num(p.0), num(self.top + p.1)]).collect();
        self.shapes.push(obj(vec![("kind", s("path")), ("points", Value::Arr(p)), ("fill", s(fill))]));
    }

    pub fn circle(&mut self, x: f64, y: f64, r: f64, fill: &str) {
        self.shapes.push(obj(vec![("kind", s("circle")), ("x", num(x)), ("y", num(self.top + y)), ("r", num(r)), ("fill", s(fill))]));
    }

    pub fn text(&mut self, x: f64, y: f64, size: f64, align: &str, color: &str, text: &str) {
        self.text_in(x, y, self.w, size, align, color, text);
    }

    /// A text made smaller when it is wider than `wide`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_in(&mut self, x: f64, y: f64, wide: f64, size: f64, align: &str, color: &str, text: &str) {
        self.shapes.push(obj(vec![
            ("kind", s("text")),
            ("x", num(x)),
            ("y", num(self.top + y)),
            ("size", num(size)),
            ("align", s(align)),
            ("fill", s(color)),
            ("text", s(text)),
            ("w", num(wide)),
        ]));
    }

    /// A sentence in the middle of the screen, on a panel.
    pub fn message(&mut self, y: f64, words: &str) {
        let size = (self.h * 0.034).clamp(13.0, 26.0);
        self.rect((self.w * 0.12, y - size * 1.4, self.w * 0.76, size * 2.8), size * 0.6, PANEL);
        self.text(self.w * 0.5, y, size, "center", WHITE, words);
    }

    /// The song's name before the first line.
    pub fn title(&mut self, title: &str, artist: &str) {
        let (w, h) = (self.w, self.h);
        self.text(w * 0.5, h * 0.62, h * 0.085, "center", WHITE, title);
        self.text(w * 0.5, h * 0.72, h * 0.045, "center", SOFT, artist);
    }

    fn icon(&mut self, t: Technique, (x, y, w, h): Area, color: &str) {
        let p = |points: &[(f64, f64)]| points.iter().map(|p| (x + p.0 * w, y + p.1 * h)).collect::<Vec<_>>();
        let points = match t {
            Technique::Scoop => p(&[(0.0, 0.95), (0.2, 0.85), (0.4, 0.45), (0.6, 0.2), (1.0, 0.15)]),
            Technique::Kobushi => p(&[(0.0, 0.7), (0.3, 0.7), (0.42, 0.2), (0.5, 0.05), (0.58, 0.2), (0.7, 0.7), (1.0, 0.7)]),
            Technique::Fall => p(&[(0.0, 0.15), (0.4, 0.2), (0.6, 0.45), (0.8, 0.85), (1.0, 0.95)]),
            Technique::Vibrato => p(&(0..=24).map(|i| (i as f64 / 24.0, 0.5 - 0.4 * (i as f64 / 24.0 * 3.0 * std::f64::consts::TAU).sin())).collect::<Vec<_>>()),
        };
        self.path(&points, color, (h * 0.13).max(1.5));
    }

    /// The pitch bar: `page` as `pages()` gives them.
    pub fn bar(&mut self, melody: &Melody, page: (f64, f64), judged: &Judged, sung: &[Sung], late: f64, now: f64) {
        let area = (self.w * 0.03, self.h * 0.045, self.w * 0.94, self.h * 0.27);
        let (x, y, w, h) = area;
        self.rect(area, 10.0, PANEL);
        let notes: Vec<(usize, &Note)> = melody.notes.iter().enumerate().filter(|(_, n)| n.end > page.0 && n.start < page.1).collect();
        // the notes' heights with room above and below, at least an octave and a half
        let low = notes.iter().map(|n| n.1.semitone).min().unwrap_or(60);
        let high = notes.iter().map(|n| n.1.semitone).max().unwrap_or(60);
        let span = ((high - low) as f64 + 5.0).max(17.0);
        let middle = (high + low) as f64 / 2.0;
        let row = h * 0.9 / span;
        let y_of = |semitone: f64| (y + h * 0.5 - (semitone - middle) * row).clamp(y + 3.0, y + h - 3.0);
        let x_of = |at: f64| x + w * 0.015 + (at - page.0) / PAGE_S.max(page.1 - page.0) * w * 0.97;
        for i in 0..7 {
            let ly = y + h * (0.08 + 0.14 * i as f64);
            self.path(&[(x + 6.0, ly), (x + w - 6.0, ly)], "#ffffff1c", 1.0);
        }
        let thick = (row * 1.25).clamp(5.0, h * 0.075);
        for (i, n) in &notes {
            let (a, b) = (x_of(n.start.max(page.0)), x_of(n.end.min(page.1)));
            let r = (a, y_of(n.semitone as f64) - thick / 2.0, (b - a - 1.5).max(3.0), thick);
            let hit = judged.notes.get(*i).copied().flatten();
            self.rect(r, thick / 2.0, "#ffffff30");
            if let Some(hit) = hit {
                // (a note sung right in part lights up whole, at once)
                let done = if hit >= 1.0 { r.2 } else { ((now - late - n.start) / n.length()).clamp(0.0, 1.0) * r.2 };
                let color = match hit {
                    h if h >= 0.55 => GOOD,
                    h if h > 0.05 => POOR,
                    _ => "#8f97a8a0",
                };
                self.rect((r.0, r.1, done, r.3), thick / 2.0, color);
            }
            self.frame(r, thick / 2.0, if hit.is_some() { "#ffffff70" } else { "#ffffffd0" }, 1.2);
        }
        // the voice, in the octave of the notes it is sung to
        let from = sung.partition_point(|v| v.at - late < page.0);
        let to = sung.partition_point(|v| v.at - late < page.1);
        let mut near = 0;
        let mut line: Vec<(f64, f64)> = vec![];
        let mut lines = vec![];
        for v in &sung[from..to] {
            let at = v.at - late;
            let Some(p) = v.pitch else {
                lines.push(std::mem::take(&mut line));
                continue;
            };
            while near + 1 < notes.len() && notes[near].1.end < at && (notes[near + 1].1.start - at) < (at - notes[near].1.end) {
                near += 1;
            }
            let target = notes.get(near).map_or(middle, |n| n.1.semitone as f64);
            let height = target + off(p - melody.tuning, target as f32) as f64;
            if line.last().is_some_and(|l| at - l.0 > 0.15 || (height - l.1).abs() > 5.0) {
                lines.push(std::mem::take(&mut line));
            }
            line.push((at, height));
        }
        lines.push(line);
        let lines: Vec<Vec<(f64, f64)>> = lines
            .iter()
            .map(|l| {
                let mut points: Vec<(f64, f64)> = vec![];
                for (at, height) in calm(l) {
                    // (a point for every two pixels is enough)
                    if points.last().is_none_or(|p| x_of(at) - p.0 >= 2.0) {
                        points.push((x_of(at), y_of(height)));
                    }
                }
                points
            })
            .collect();
        for l in &lines {
            self.path(l, "#38c9ff60", thick * 0.75);
        }
        for l in &lines {
            self.path(l, VOICE, (thick * 0.26).max(2.0));
        }
        for (t, at) in &judged.marks {
            if *at >= page.0 && *at < page.1 {
                let n = notes.iter().min_by(|a, b| ((a.1.start + a.1.end) / 2.0 - at).abs().total_cmp(&((b.1.start + b.1.end) / 2.0 - at).abs()));
                let top = n.map_or(y, |n| y_of(n.1.semitone as f64)) - thick * 0.5;
                let size = (h * 0.1).max(9.0);
                self.icon(*t, (x_of(*at) - size * 0.7, (top - size * 1.3).max(y + 2.0), size * 1.4, size), "#ffb3e6");
            }
        }
        if now >= page.0 {
            let px = x_of(now).min(x + w - 2.0);
            self.path(&[(px, y + 2.0), (px, y + h - 2.0)], "#ffe14d50", 7.0);
            self.path(&[(px, y + 1.0), (px, y + h - 1.0)], NOW, 2.5);
        }
    }

    /// The row under the pitch bar: the sections, the techniques' counts and the expression.
    pub fn counts(&mut self, judged: &Judged, notes: &[Note], now: f64) {
        let (w, h) = (self.w, self.h);
        let (y, tall) = (h * 0.332, h * 0.078);
        let size = (tall * 0.34).clamp(10.0, 24.0);
        let names = [T::Scoop, T::Kobushi, T::Fall, T::Vibrato];
        let each = w * 0.135;
        for (i, (t, name)) in TECHNIQUES.iter().zip(names).enumerate() {
            let x = w * 0.03 + i as f64 * (each + w * 0.008);
            self.rect((x, y, each, tall), 8.0, PANEL);
            self.icon(*t, (x + each * 0.06, y + tall * 0.3, each * 0.17, tall * 0.4), "#ffb3e6");
            self.text_in(x + each * 0.29, y + tall * 0.5, each * 0.47, size * 0.92, "left", SOFT, self.t(name));
            self.text(x + each * 0.95, y + tall * 0.5, size * 1.5, "right", WHITE, &judged.count(*t).to_string());
        }
        // the sections
        let x = w * 0.61;
        let wide = w * 0.17;
        self.rect((x, y, wide, tall), 8.0, PANEL);
        self.text(x + wide * 0.5, y + tall * 0.24, size * 0.72, "center", SOFT, self.t(T::Sections));
        let current = section(notes, now);
        let cell = wide * 0.94 / SECTIONS as f64;
        for i in 0..SECTIONS {
            let r = (x + wide * 0.03 + i as f64 * cell + 1.5, y + tall * 0.44, cell - 3.0, tall * 0.46);
            let done = judged.sections[i];
            if i == current {
                self.rect(r, 4.0, GOOD);
            } else {
                self.rect(r, 4.0, "#ffffff24");
                if let Some(v) = done {
                    let up = r.3 * v as f64;
                    self.rect((r.0, r.1 + r.3 - up, r.2, up), 4.0, "#2f9bffb0");
                }
            }
            self.text(r.0 + r.2 / 2.0, r.1 + r.3 / 2.0, size * 0.85, "center", if i == current { "#1a1a1a" } else { WHITE }, &(i + 1).to_string());
        }
        // the expression
        let x = w * 0.79;
        let wide = w * 0.18;
        self.rect((x, y, wide, tall), 8.0, PANEL);
        self.text(x + wide * 0.06, y + tall * 0.27, size * 0.85, "left", SOFT, self.t(T::Expression));
        let cells = 12;
        let lit = (judged.expression * cells as f32).round() as usize;
        let cell = wide * 0.88 / cells as f64;
        for i in 0..cells {
            let color = match i {
                _ if i >= lit => "#ffffff24",
                0..=3 => "#4fd1ff",
                4..=8 => "#7dff9b",
                _ => GOOD,
            };
            self.rect((x + wide * 0.06 + i as f64 * cell, y + tall * 0.54, cell - 2.0, tall * 0.28), 2.0, color);
        }
    }

    /// The two lines to sing: the first on the left, the second on the right.
    pub fn lyrics(&mut self, lines: &[Line], now: f64) {
        for (i, side) in shown(lines, now) {
            let l = &lines[i];
            let runs = l
                .pieces
                .iter()
                .map(|p| {
                    let f = if now >= p.end { 1.0 } else { ((now - p.start) / (p.end - p.start).max(1e-6)).clamp(0.0, 1.0) };
                    obj(vec![("text", s(&p.text)), ("ruby", s(&p.ruby)), ("fill", num(f))])
                })
                .collect();
            let y = if side == 0 { self.h * 0.60 } else { self.h * 0.80 };
            self.shapes.push(obj(vec![
                ("kind", s("lyric")),
                ("x", num(if side == 0 { self.w * 0.06 } else { self.w * 0.94 })),
                ("y", num(self.top + y)),
                ("w", num(self.w * 0.88)),
                ("size", num(self.h * 0.088)),
                ("align", s(if side == 0 { "left" } else { "right" })),
                ("from", s(TO_SING)),
                ("to", s(FILLED)),
                ("edge", s(EDGE)),
                ("runs", Value::Arr(runs)),
            ]));
        }
    }

    pub fn result(&mut self, judged: &Judged, title: &str, artist: &str) {
        let (w, h) = (self.w, self.h);
        self.rect((w * 0.06, h * 0.05, w * 0.88, h * 0.84), 16.0, "#0b1020d8");
        self.text(w * 0.5, h * 0.105, h * 0.036, "center", SOFT, &if artist.is_empty() { title.to_string() } else { format!("{title} — {artist}") });
        // the score
        self.text(w * 0.27, h * 0.22, h * 0.042, "center", WHITE, self.t(T::Score));
        let whole = judged.total.trunc();
        self.text(w * 0.30, h * 0.37, h * 0.2, "right", GOOD, &format!("{whole:.0}"));
        self.text(w * 0.305, h * 0.405, h * 0.085, "left", GOOD, &format!("{:.3}", judged.total - whole)[1..]);
        self.text(w * 0.415, h * 0.415, h * 0.038, "left", WHITE, self.t(T::Points));
        // its parts
        let parts = [(T::Pitch, judged.pitch), (T::Timing, judged.timing), (T::Steady, judged.steady), (T::Expression, judged.expression), (T::Technique, judged.technique)];
        for (i, (name, v)) in parts.iter().enumerate() {
            let y = h * (0.2 + 0.07 * i as f64);
            self.text(w * 0.655, y, h * 0.034, "right", WHITE, self.t(*name));
            self.rect((w * 0.67, y - h * 0.013, w * 0.18, h * 0.026), 5.0, "#ffffff24");
            self.rect((w * 0.67, y - h * 0.013, w * 0.18 * *v as f64, h * 0.026), 5.0, if *v >= 0.7 { GOOD } else { FILLED });
            self.text(w * 0.905, y, h * 0.034, "right", WHITE, &format!("{:.0}", v * 100.0));
        }
        // the sections
        let (y, tall) = (h * 0.6, h * 0.1);
        self.text(w * 0.1, y + tall * 0.5, h * 0.03, "left", SOFT, self.t(T::Sections));
        let cell = w * 0.7 / SECTIONS as f64;
        for (i, v) in judged.sections.iter().enumerate() {
            let r = (w * 0.21 + i as f64 * cell, y, cell - 6.0, tall);
            self.rect(r, 6.0, "#ffffff18");
            if let Some(v) = v {
                let up = tall * *v as f64;
                self.rect((r.0, y + tall - up, r.2, up), 6.0, "#2f9bffb0");
                self.text(r.0 + r.2 / 2.0, y + tall * 0.5, h * 0.036, "center", WHITE, &format!("{:.0}", v * 100.0));
            }
        }
        // the techniques
        let names = [T::Scoop, T::Kobushi, T::Fall, T::Vibrato];
        let each = w * 0.2;
        for (i, (t, name)) in TECHNIQUES.iter().zip(names).enumerate() {
            let x = w * 0.1 + i as f64 * each;
            self.icon(*t, (x, h * 0.785, w * 0.03, h * 0.035), "#ffb3e6");
            self.text(x + w * 0.042, h * 0.803, h * 0.032, "left", SOFT, self.t(name));
            self.text(x + each * 0.86, h * 0.8, h * 0.048, "right", WHITE, &judged.count(*t).to_string());
        }
    }
}

/// The lines on the screen at a moment, each with its side: a line stays until the one after
/// it is being sung, and in a long pause the next ones come five seconds before.
fn shown(lines: &[Line], now: f64) -> Vec<(usize, usize)> {
    let next = lines.partition_point(|l| l.start <= now);
    let mut out = vec![];
    if let Some(i) = next.checked_sub(1) {
        let follows = lines.get(next).is_some_and(|n| n.start - lines[i].end < 5.0);
        if follows || now < lines[i].end + STAYS_S {
            out.push(i);
        }
    }
    if lines.get(next).is_some_and(|n| n.start - now < 5.0 || !out.is_empty() && n.start - lines[next - 1].end < 5.0) {
        out.push(next);
        // before the first line of a part both lines are there
        if out.len() == 1 && lines.get(next + 1).is_some_and(|n| n.start - lines[next].end < 5.0) {
            out.push(next + 1);
        }
    }
    out.into_iter().map(|i| (i, i % 2)).collect()
}

/// Where a part without lyrics can be left for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Skip {
    /// a second of the song, a little before the next line
    To(f64),
    /// nothing more is sung: the score
    End,
}

/// A jump leaves this much time to read the next line (it is on the screen from five seconds
/// before), and is offered only where it saves more than `WORTH_S`.
const READY_S: f64 = 4.0;
const WORTH_S: f64 = 3.0;

/// The jump over the part without lyrics the song is in at `now`: its beginning, a solo or its
/// end (None: a line is being sung, or the next one is near).  In a song without lyrics the
/// notes to sing stand for them.
pub fn skip(lines: &[Line], notes: &[Note], now: f64, length: f64) -> Option<Skip> {
    // the end of what was sung last, and the beginning of what comes next
    let (last, next) = if lines.is_empty() {
        let i = notes.partition_point(|n| n.start <= now);
        (i.checked_sub(1).map(|i| notes[i].end), notes.get(i).map(|n| n.start))
    } else {
        let i = lines.partition_point(|l| l.start <= now);
        // (a line stays on the screen for a moment)
        (lines[..i].iter().map(|l| l.end + STAYS_S).reduce(f64::max), lines.get(i).map(|l| l.start))
    };
    if last.is_some_and(|l| now < l) {
        return None;
    }
    match next {
        Some(n) => Some(n - READY_S).filter(|to| to - now > WORTH_S).map(Skip::To),
        // (without notes there is no score)
        None => (!notes.is_empty() && length - now > WORTH_S).then_some(Skip::End),
    }
}

/// How long the last line before a pause stays after it was sung.
const STAYS_S: f64 = 1.5;

/// The pitch bar's pages: each begins a little before its first note and holds whole lines
/// (or phrases) of up to eight seconds.
pub fn pages(melody: &Melody, lines: &[Line]) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = vec![];
    let notes = &melody.notes;
    let mut start = 0;
    while start < notes.len() {
        let from = notes[start].start;
        let fits = notes[start..].iter().take_while(|n| n.end <= from + PAGE_S - 0.6).count().max(1);
        let mut end = start + fits;
        if end < notes.len() {
            // the last beginning of a line, else the longest rest in the second half of the page
            let begins = |i: usize| lines.iter().any(|l| (l.start - notes[i].start).abs() < 0.12);
            let half = start + (fits / 3).max(1);
            if let Some(i) = (half..=end).rev().find(|i| begins(*i)) {
                end = i;
            } else if let Some(i) = (half..=end).max_by(|a, b| (notes[*a].start - notes[a - 1].end).total_cmp(&(notes[*b].start - notes[b - 1].end))) {
                end = i;
            }
        }
        out.push(((from - 0.4).max(0.0), 0.0));
        start = end;
    }
    for i in 0..out.len() {
        let last = notes.last().map_or(0.0, |n| n.end);
        out[i].1 = out.get(i + 1).map_or(last + 0.5, |n| n.0);
    }
    // (a pause before the next page belongs to no page: the bar stops at the page's end)
    for p in &mut out {
        p.1 = p.1.min(p.0 + PAGE_S.max(notes.iter().filter(|n| n.start >= p.0 && n.start < p.1).map(|n| n.end - p.0).fold(0.0, f64::max)));
    }
    out
}

/// How far to each side `calm()` looks: about one whole tremble of a voice.
const CALM_S: f64 = 0.1;

/// The sung line as it is drawn, (time, semitone): without the trembling and the small
/// waves of a voice, but still stepping from note to note.  The score hears the line itself.
fn calm(line: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let around = |l: &[(f64, f64)], at: f64| (l.partition_point(|p| p.0 < at - CALM_S), l.partition_point(|p| p.0 <= at + CALM_S));
    // the middle height keeps the steps between notes sharp...
    let mut heights = vec![];
    let middle: Vec<(f64, f64)> = line
        .iter()
        .map(|p| {
            let (a, b) = around(line, p.0);
            heights.clear();
            heights.extend(line[a..b].iter().map(|p| p.1));
            let half = heights.len() / 2;
            (p.0, *heights.select_nth_unstable_by(half, f64::total_cmp).1)
        })
        .collect();
    // ... and a mean that counts the nearest most rounds what is left
    middle
        .iter()
        .map(|p| {
            let (a, b) = around(&middle, p.0);
            let (sum, all) = middle[a..b].iter().fold((0.0, 0.0), |(sum, all), q| {
                let weight = 1.0 - (q.0 - p.0).abs() / (CALM_S * 1.1);
                (sum + q.1 * weight, all + weight)
            });
            (p.0, sum / all)
        })
        .collect()
}

/// The page to show at a moment: the one being sung, or the next one shortly before it.
pub fn page(pages: &[(f64, f64)], now: f64) -> Option<(f64, f64)> {
    let i = pages.partition_point(|p| p.0 <= now);
    match (i.checked_sub(1).map(|b| pages[b]), pages.get(i)) {
        (Some(p), Some(n)) if now > p.1 && n.0 - now < 3.0 => Some(*n),
        (Some(p), _) => Some(p),
        (None, n) => n.copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::Piece;

    fn line(start: f64, end: f64) -> Line {
        Line { start, end, pieces: vec![Piece { text: "あ".into(), ruby: String::new(), start, end }] }
    }

    #[test]
    fn two_lines_are_on_the_screen_and_change_sides_in_turn() {
        let l = [line(10.0, 12.0), line(12.5, 15.0), line(15.5, 18.0), line(40.0, 42.0), line(43.0, 45.0)];
        let at = |t| shown(&l, t);
        assert_eq!(at(2.0), []);
        assert_eq!(at(6.0), [(0, 0), (1, 1)]);
        assert_eq!(at(11.0), [(0, 0), (1, 1)]);
        assert_eq!(at(13.0), [(1, 1), (2, 0)]);
        assert_eq!(at(17.0), [(2, 0)]);
        assert_eq!(at(25.0), []);
        assert_eq!(at(36.0), [(3, 1), (4, 0)]);
        assert_eq!(at(44.0), [(4, 0)]);
        assert_eq!(at(50.0), []);
    }

    #[test]
    fn parts_without_lyrics_can_be_skipped() {
        let l = [line(20.0, 23.0), line(24.0, 27.0), line(33.0, 36.0), line(60.0, 63.0)];
        let n = [Note { start: 20.0, end: 63.0, semitone: 60 }];
        let at = |now| skip(&l, &n, now, 90.0);
        // the beginning, until the first line is near
        assert_eq!([at(-0.1), at(12.9), at(13.1), at(17.0)], [Some(Skip::To(16.0)), Some(Skip::To(16.0)), None, None]);
        // not while a line is sung or still on the screen, nor in a short pause
        assert_eq!([at(21.0), at(23.5), at(27.5), at(29.0)], [None; 4]);
        // the solo, whatever the melody holds there
        assert_eq!([at(37.0), at(38.0), at(56.0)], [None, Some(Skip::To(56.0)), None]);
        // where a jump lands nothing more is skipped, and its line is on the screen
        assert_eq!(shown(&l, 56.0), [(3, 1)]);
        // the end
        assert_eq!([at(64.0), at(65.0), at(88.0)], [None, Some(Skip::End), None]);
        assert_eq!(skip(&l, &[], 65.0, 90.0), None);
        // without lyrics the notes say where the singer rests
        let n = [Note { start: 5.0, end: 6.0, semitone: 60 }, Note { start: 30.0, end: 31.0, semitone: 60 }];
        assert_eq!([5.5, 6.5, 32.0].map(|t| skip(&[], &n, t, 60.0)), [None, Some(Skip::To(26.0)), Some(Skip::End)]);
        assert_eq!(skip(&[], &[], 6.0, 60.0), None);
    }

    #[test]
    fn the_sung_line_is_drawn_without_its_trembling() {
        const STEP: f64 = 0.0116;
        let tau = std::f64::consts::TAU;
        // a second each on 60 and 64 with vibrato and a little roughness
        let line: Vec<(f64, f64)> = (0..172)
            .map(|i| {
                let at = i as f64 * STEP;
                let rough = if i % 3 == 0 { 0.15 } else { -0.05 };
                (at, if at < 1.0 { 60.0 } else { 64.0 } + 0.6 * (at * 5.5 * tau).sin() + rough)
            })
            .collect();
        let drawn = calm(&line);
        assert_eq!(drawn.iter().map(|p| p.0).collect::<Vec<_>>(), line.iter().map(|p| p.0).collect::<Vec<_>>());
        for (at, height) in &drawn {
            let note = if *at < 1.0 { 60.0 } else { 64.0 };
            // (both ends of the line and the step itself aside)
            if (0.15..0.85).contains(at) || (1.15..1.85).contains(at) {
                assert!((height - note).abs() < 0.2, "{height} at {at}");
            }
        }
        // a short note between two others still shows
        let short: Vec<(f64, f64)> = (0..86).map(|i| (i as f64 * STEP, if (43..60).contains(&i) { 65.0 } else { 62.0 })).collect();
        assert!(calm(&short).iter().map(|p| p.1).fold(0.0, f64::max) > 64.5);
        assert_eq!(calm(&[]), []);
    }

    #[test]
    fn pages_hold_whole_lines() {
        // a note every half second from 10 to 22 with a line at each multiple of three seconds
        let notes: Vec<Note> = (0..24).map(|i| Note { start: 10.0 + i as f64 * 0.5, end: 10.4 + i as f64 * 0.5, semitone: 60 }).collect();
        let m = Melody { notes, step: 0.0116, ..Default::default() };
        let l: Vec<Line> = (0..4).map(|i| line(10.0 + i as f64 * 3.0, 12.9 + i as f64 * 3.0)).collect();
        let p = pages(&m, &l);
        assert_eq!(p.iter().map(|p| (p.0 * 10.0).round() / 10.0).collect::<Vec<_>>(), [9.6, 15.6]);
        assert_eq!(page(&p, 0.0), Some(p[0]));
        assert_eq!(page(&p, 16.0), Some(p[1]));
    }
}
