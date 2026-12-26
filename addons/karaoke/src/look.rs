//! Karaoke's own screens around the singing (`screen`): the bar at the top with the way back to
//! the player, the list of songs to choose from, the buttons and sliders below the lyrics, the
//! panel for the microphone and the background, and the buttons under the score.  The player
//! draws them as shapes and says what the user did with them (`docs/components.md` there).

use ump_addon::json::{obj, Value};

use crate::scores::{best, Score};
use crate::screen::{num, s, Area, Beside, Paint, GOOD, SOFT, WHITE};
use crate::text::{text, T};

const PILL: &str = "#ffffff1f";
const DARK: &str = "#141830";
const CARD: &str = "#ffffff14";
const SHEET: &str = "#10162c";
/// The most devices and scores shown without scrolling.
const MICS: usize = 4;
const SCORES: usize = 8;

/// A song in the list, as the player gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
}

impl Entry {
    pub fn read(v: &Value) -> Entry {
        Entry {
            path: v.str_of("path").to_string(),
            title: v.str_of("title").to_string(),
            artist: v.str_of("artist").to_string(),
            duration: v.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
        }
    }

    /// The key of the song's button (a path may be longer than a key).
    pub fn key(&self) -> String {
        let hash = self.path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
        format!("song:{hash:016x}")
    }

    /// The key of the button with its scores.
    pub fn scores_key(&self) -> String {
        self.key().replacen("song", "scores", 1)
    }
}

/// The songs the player found for `query`: `list` begins at the one numbered `from`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub from: usize,
    pub total: usize,
    pub list: Vec<Entry>,
}

impl Found {
    pub fn read(v: &Value) -> Found {
        let whole = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as usize;
        Found { from: whole("from"), total: whole("total"), list: v.get("list").map(|l| l.as_array().iter().map(Entry::read).collect()).unwrap_or_default() }
    }
}

/// How the list lies on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: usize,
    /// a row's height with the gap below it
    pub row: f64,
    /// the part of the screen it has
    pub area: Area,
}

impl Grid {
    /// `strip`: a song waits below the list.
    pub fn new(w: f64, h: f64, strip: bool) -> Grid {
        let u = unit(w, h);
        let top = (TOP + 84.0) * u;
        let below = if strip { STRIP * u } else { 0.0 };
        Grid { columns: if w > 1000.0 * u { 2 } else { 1 }, row: 78.0 * u, area: (28.0 * u, top, w - 32.0 * u, (h - top - below - 16.0 * u).max(60.0)) }
    }

    /// The first song worth asking for and how many: a screen more on both sides.
    pub fn wanted(&self, scrolled: f64) -> (usize, usize) {
        let rows = (self.area.3 / self.row).ceil() as usize + 1;
        let first = ((scrolled / self.row).max(0.0) as usize).saturating_sub(rows);
        (first * self.columns, rows * 3 * self.columns)
    }

    fn long(&self, songs: usize) -> f64 {
        songs.div_ceil(self.columns) as f64 * self.row
    }
}

/// The heights of the bars, in units.
const TOP: f64 = 60.0;
const BOTTOM: f64 = 96.0;
const STRIP: f64 = 84.0;

/// The size of buttons and texts grows with the window (1 at 1280 × 800).
pub fn unit(w: f64, h: f64) -> f64 {
    (w / 1280.0).min(h / 800.0).clamp(0.3, 2.4)
}

/// Where the singing and the score have the screen for themselves: its top and its height.
pub fn middle(w: f64, h: f64) -> (f64, f64) {
    let u = unit(w, h);
    (TOP * u, h - (TOP + BOTTOM) * u)
}

/// The height of the switch over the bar at the bottom, with the gap below it.
const OVER: f64 = 36.0;
const OVER_GAP: f64 = 8.0;

/// How much of the lower edge of `middle()` it takes while it is there.
pub fn over_the_bar((w, h): (f64, f64), there: bool) -> f64 {
    if there { (OVER + 2.0 * OVER_GAP) * unit(w, h) } else { 0.0 }
}

/// A minute and seconds.
fn clock(second: f64) -> String {
    let t = second.max(0.0).round() as u64;
    format!("{}:{:02}", t / 60, t % 60)
}

#[derive(Clone, Copy)]
enum Icon {
    Back,
    List,
    Again,
    Mic,
    Play,
    Pause,
    Next,
    Flag,
    Full(bool),
    Search,
    Cross,
    Podium,
}

/// What the bar below the lyrics shows.
pub struct Steering {
    pub playing: bool,
    pub at: f64,
    pub duration: f64,
    /// the slider in the user's hand (0 to 1)
    pub seeking: Option<f64>,
    pub key: i32,
    pub keys: i32,
    pub vocals: f32,
    /// the singer's voice keeps its colour in another key
    pub natural: bool,
}

/// What the panel for the microphone, the output and the background shows.
pub struct Setup<'a> {
    pub microphones: &'a [String],
    /// the one chosen (empty: the computer's own)
    pub microphone: &'a str,
    /// the player's outputs and the one it uses (None: not told yet)
    pub outputs: Option<(&'a [String], &'a str)>,
    pub myself: f32,
    /// one's own voice cannot come out of the speakers
    pub mute: bool,
    pub background: &'a str,
}

impl Paint {
    /// The whole screen again (after `within()`).
    fn whole(&mut self) -> f64 {
        self.within(0.0, self.full.1);
        unit(self.full.0, self.full.1)
    }

    /// A part of the picture that can be clicked.
    fn button(&mut self, key: &str, (x, y, w, h): Area, round: f64, fill: Option<&str>, tip: &str) {
        let mut v = vec![
            ("kind", s("button")),
            ("key", s(key)),
            ("x", num(x)),
            ("y", num(y)),
            ("w", num(w)),
            ("h", num(h)),
            ("round", num(round)),
            ("tip", s(tip)),
        ];
        v.extend(fill.map(|f| ("fill", s(f))));
        self.shapes.push(obj(v));
    }

    /// A round-ended button with a picture and a name.
    fn pill(&mut self, key: &str, (x, y, w, h): Area, icon: Icon, name: T, first: bool) {
        let (fill, color) = if first { (GOOD, DARK) } else { (PILL, WHITE) };
        self.button(key, (x, y, w, h), h / 2.0, Some(fill), "");
        let (size, words) = (h * 0.4, h * 0.38);
        // the picture and the name stand in the middle together
        let long = wide(self.t(name), words).min(w - h * 1.2);
        let left = x + (w - long - size - h * 0.22) / 2.0;
        self.sign(icon, (left, y + (h - size) / 2.0, size, size), color);
        self.text_in(left + size + h * 0.22, y + h / 2.0, w - h * 1.1, words, "left", color, self.t(name));
    }

    /// A round button with only a picture.
    fn round(&mut self, key: &str, (x, y, d): (f64, f64, f64), icon: Icon, tip: T, first: bool) {
        let (fill, color) = if first { (GOOD, DARK) } else { (PILL, WHITE) };
        self.button(key, (x, y, d, d), d / 2.0, Some(fill), self.t(tip));
        self.sign(icon, (x + d * 0.3, y + d * 0.3, d * 0.4, d * 0.4), color);
    }

    /// The little switch in a button: `x` is its left side, `y` its middle.
    fn switch(&mut self, (x, y): (f64, f64), u: f64, on: bool) {
        self.rect((x, y - 10.0 * u, 38.0 * u, 20.0 * u), 10.0 * u, if on { GOOD } else { "#ffffff38" });
        self.circle(x + if on { 28.0 } else { 10.0 } * u, y, 7.0 * u, if on { DARK } else { WHITE });
    }

    fn slider(&mut self, key: &str, (x, y, w, h): Area, value: f64, fill: &str, tip: T) {
        self.shapes.push(obj(vec![
            ("kind", s("slider")),
            ("key", s(key)),
            ("x", num(x)),
            ("y", num(y - h / 2.0)),
            ("w", num(w)),
            ("h", num(h)),
            // (a song is long: more places than `num()` keeps)
            ("value", Value::Num(value.clamp(0.0, 1.0))),
            ("fill", s(fill)),
            ("back", s("#ffffff38")),
            ("tip", s(self.t(tip))),
        ]));
    }

    pub fn cover(&mut self, (x, y, w): (f64, f64, f64), round: f64, song: &str) {
        self.shapes.push(obj(vec![("kind", s("cover")), ("x", num(x)), ("y", num(y)), ("w", num(w)), ("h", num(w)), ("round", num(round)), ("song", s(song))]));
    }

    /// A line of text that ends with … where it is too long.
    fn line(&mut self, (x, y, wide): (f64, f64, f64), size: f64, align: &str, color: &str, text: &str) {
        self.text_in(x, y, wide, size, align, color, text);
        if let Some(Value::Obj(v)) = self.shapes.last_mut() {
            v.push(("cut".into(), true.into()));
        }
    }

    fn sign(&mut self, icon: Icon, (x, y, w, h): Area, color: &str) {
        let at = |points: &[(f64, f64)]| points.iter().map(|p| (x + p.0 * w, y + p.1 * h)).collect::<Vec<_>>();
        let thick = (h * 0.13).max(1.5);
        let mut lines: Vec<Vec<(f64, f64)>> = vec![];
        let arc = |cx: f64, cy: f64, r: f64, from: f64, to: f64| -> Vec<(f64, f64)> {
            (0..=20).map(|i| (from + (to - from) * i as f64 / 20.0).to_radians()).map(|a| (cx + r * a.cos(), cy + r * a.sin())).collect()
        };
        match icon {
            Icon::Play => self.solid(&at(&[(0.12, 0.0), (1.0, 0.5), (0.12, 1.0)]), color),
            Icon::Pause => {
                self.rect((x + w * 0.1, y, w * 0.28, h), 1.5, color);
                self.rect((x + w * 0.62, y, w * 0.28, h), 1.5, color);
            }
            Icon::Next => {
                self.solid(&at(&[(0.0, 0.05), (0.72, 0.5), (0.0, 0.95)]), color);
                self.rect((x + w * 0.78, y + h * 0.05, w * 0.18, h * 0.9), 1.0, color);
            }
            Icon::Back => lines = vec![at(&[(0.45, 0.05), (0.0, 0.5), (0.45, 0.95)]), at(&[(0.02, 0.5), (1.0, 0.5)])],
            Icon::List => {
                for i in 0..3 {
                    let at_y = 0.12 + 0.38 * i as f64;
                    lines.push(at(&[(0.0, at_y), (0.12, at_y)]));
                    lines.push(at(&[(0.3, at_y), (1.0, at_y)]));
                }
            }
            Icon::Again => lines = vec![at(&arc(0.5, 0.55, 0.42, -60.0, 210.0)), at(&[(0.42, -0.02), (0.72, 0.18), (0.5, 0.46)])],
            Icon::Mic => {
                self.rect((x + w * 0.32, y - h * 0.05, w * 0.36, h * 0.62), w * 0.18, color);
                lines = vec![at(&arc(0.5, 0.4, 0.38, 0.0, 180.0)), at(&[(0.5, 0.8), (0.5, 1.05)]), at(&[(0.26, 1.05), (0.74, 1.05)])];
            }
            Icon::Flag => {
                lines = vec![at(&[(0.12, 0.0), (0.12, 1.05)])];
                self.solid(&at(&[(0.18, 0.02), (1.0, 0.3), (0.18, 0.62)]), color);
            }
            Icon::Full(on) => {
                for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                    let (sx, sy) = (if cx > 0.5 { -0.32 } else { 0.32 }, if cy > 0.5 { -0.32 } else { 0.32 });
                    lines.push(if on {
                        at(&[(cx + sx, cy), (cx + sx, cy + sy), (cx, cy + sy)])
                    } else {
                        at(&[(cx + sx, cy), (cx, cy), (cx, cy + sy)])
                    });
                }
            }
            Icon::Search => lines = vec![at(&arc(0.42, 0.42, 0.38, 0.0, 360.0)), at(&[(0.7, 0.7), (1.02, 1.02)])],
            Icon::Podium => {
                for (left, top) in [(0.0, 0.45), (0.36, 0.05), (0.72, 0.65)] {
                    self.rect((x + w * left, y + h * top, w * 0.28, h * (1.0 - top)), 1.0, color);
                }
            }
            Icon::Cross => lines = vec![at(&[(0.05, 0.05), (0.95, 0.95)]), at(&[(0.95, 0.05), (0.05, 0.95)])],
        }
        for l in lines {
            self.path(&l, color, thick);
        }
    }

    /// The hall behind the list: dark, with lights falling from above.
    fn hall(&mut self) {
        let (w, h) = self.full;
        self.rect((0.0, 0.0, w, h), 0.0, "#090d20d9");
        for (from, to, wide, color) in [(0.12, 0.34, 0.2, "#2f9bff0d"), (0.38, 0.2, 0.16, "#b46bff0b"), (0.66, 0.84, 0.18, "#ff5fa20b"), (0.9, 0.66, 0.2, "#ffd84a08")] {
            self.solid(&[(w * from - 6.0, 0.0), (w * from + 6.0, 0.0), (w * (to + wide), h), (w * (to - wide), h)], color);
        }
    }

    /// The bar at the top: `left` is a button's key and name (None: the name of the add-on),
    /// then the song, and on the right full screen and the way back to the player. `bright`: a
    /// picture or a video lies behind it, which can be as bright as the letters.
    pub fn top(&mut self, choose: bool, song: Option<(&str, &str)>, full: bool, bright: bool) {
        let u = self.whole();
        let w = self.full.0;
        let (y, tall) = (10.0 * u, 40.0 * u);
        if bright {
            self.fade((0.0, 0.0, w, 88.0 * u), "#0b1020d0", "#0b102000");
        }
        if choose {
            self.pill("choose", (28.0 * u, y, 190.0 * u, tall), Icon::List, T::Another, false);
        } else {
            self.circle((28.0 + 20.0) * u, y + tall / 2.0, 20.0 * u, GOOD);
            self.sign(Icon::Mic, (39.0 * u, y + 10.0 * u, 18.0 * u, 18.0 * u), DARK);
            self.text(80.0 * u, y + tall / 2.0, 24.0 * u, "left", WHITE, self.t(T::Name));
        }
        self.pill("close", (w - 248.0 * u, y, 220.0 * u, tall), Icon::Back, T::ToPlayer, false);
        self.round("full", (w - 300.0 * u, y, tall), Icon::Full(full), if full { T::LeaveFull } else { T::Full }, false);
        if let Some((title, artist)) = song {
            let name = if artist.is_empty() { title.to_string() } else { format!("{title} — {artist}") };
            self.line((w / 2.0, y + tall / 2.0, w - 640.0 * u), 19.0 * u, "center", WHITE, &name);
        }
    }

    /// The list of songs with its search box; `waiting`: the song below it with the key and the
    /// name of its button; `scores`: those of a song.
    pub fn choice<'a>(&mut self, grid: &Grid, query: &str, found: Option<&Found>, waiting: Option<(&Entry, &str, T)>, scores: &dyn Fn(&Entry) -> Vec<&'a Score>) {
        self.hall();
        let u = self.whole();
        let (w, h) = self.full;
        let y = (TOP + 14.0) * u;
        let tall = 50.0 * u;
        let long = (w * 0.44).min(620.0 * u);
        self.text_in(28.0 * u, y + tall / 2.0, w - long - 80.0 * u, 30.0 * u, "left", WHITE, self.t(T::Choose));
        let x = w - 28.0 * u - long;
        self.rect((x, y, long, tall), tall / 2.0, "#ffffff24");
        self.sign(Icon::Search, (x + 20.0 * u, y + 16.0 * u, 18.0 * u, 18.0 * u), SOFT);
        let (left, room) = (x + 50.0 * u, long - 70.0 * u);
        self.shapes.push(obj(vec![
            ("kind", s("field")),
            ("key", s("query")),
            ("x", num(left)),
            ("y", num(y)),
            ("w", num(room)),
            ("h", num(tall)),
            ("size", num(18.0 * u)),
            ("value", s(query)),
            ("fill", s(WHITE)),
            ("focus", true.into()),
        ]));
        // (the player has a `hint` for it, but in its theme's own colour, which is dark in a light one)
        if query.is_empty() {
            self.text_in(left, y + tall / 2.0, room, 18.0 * u, "left", SOFT, self.t(T::Search));
        }
        if let Some(found) = found {
            if found.total == 0 {
                self.text(w / 2.0, h * 0.5, 20.0 * u, "center", SOFT, self.t(if query.trim().is_empty() { T::NoSongs } else { T::NoMatch }));
            }
            let (ax, ay, aw, ah) = grid.area;
            let outer = std::mem::take(&mut self.shapes);
            // (the bar that scrolls is in the margin on the right)
            let each = (w - 56.0 * u + 12.0 * u) / grid.columns as f64;
            for (i, song) in found.list.iter().enumerate() {
                let i = found.from + i;
                let at = ((i % grid.columns) as f64 * each, (i / grid.columns) as f64 * grid.row, each - 12.0 * u, grid.row - 10.0 * u);
                self.card(at, song, u, &scores(song));
            }
            let cards = std::mem::replace(&mut self.shapes, outer);
            self.shapes.push(obj(vec![
                ("kind", s("scroll")),
                // (other words begin at the top again)
                ("key", s(&list_key(query))),
                ("x", num(ax)),
                ("y", num(ay)),
                ("w", num(aw)),
                ("h", num(ah)),
                ("long", num(grid.long(found.total))),
                ("shapes", Value::Arr(cards)),
            ]));
        }
        if let Some((song, key, name)) = waiting {
            let y = h - STRIP * u;
            self.rect((0.0, y, w, STRIP * u), 0.0, "#0b1020d8");
            self.cover((28.0 * u, y + 14.0 * u, 56.0 * u), 8.0 * u, &song.path);
            let room = w - 400.0 * u;
            self.line((100.0 * u, y + 31.0 * u, room), 19.0 * u, "left", WHITE, &song.title);
            self.line((100.0 * u, y + 56.0 * u, room), 15.0 * u, "left", SOFT, &song.artist);
            self.pill(key, (w - 258.0 * u, y + 19.0 * u, 230.0 * u, 46.0 * u), Icon::Mic, name, true);
        }
    }

    fn card(&mut self, (x, y, w, h): Area, song: &Entry, u: f64, scores: &[&Score]) {
        self.button(&song.key(), (x, y, w, h), 12.0 * u, Some(CARD), "");
        let pad = 8.0 * u;
        self.cover((x + pad, y + pad, h - 2.0 * pad), 7.0 * u, &song.path);
        let left = x + h + 4.0 * u;
        let (long, tall) = (118.0 * u, 28.0 * u);
        let room = w - h - if scores.is_empty() { 80.0 * u } else { long + 30.0 * u };
        self.line((left, y + h * 0.35, room), 18.0 * u, "left", WHITE, &song.title);
        self.line((left, y + h * 0.7, room), 14.0 * u, "left", SOFT, &song.artist);
        let right = x + w - 16.0 * u;
        if scores.is_empty() {
            self.text(right, y + h / 2.0, 14.0 * u, "right", SOFT, &clock(song.duration));
            return;
        }
        // the best score, which opens them all, over the song's length
        let at = (right - long + 4.0 * u, y + 7.0 * u, long, tall);
        self.button(&song.scores_key(), at, tall / 2.0, Some(PILL), self.t(T::Scores));
        let (words, color) = match best(scores) {
            Some(s) => (format!("{} {:.3}", self.t(T::Best), s.points), GOOD),
            None => (self.t(T::Scores).to_string(), WHITE),
        };
        self.text_in(at.0 + long / 2.0, at.1 + tall / 2.0, long - 14.0 * u, 14.0 * u, "center", color, &words);
        self.text(right, y + h * 0.74, 14.0 * u, "right", SOFT, &clock(song.duration));
    }

    /// A song being prepared: its cover and how far it is (`within()` first).
    pub fn preparing(&mut self, share: f32, song: &str, title: &str, artist: &str) {
        let (w, h) = (self.w, self.h);
        let side = h * 0.38;
        self.cover((w / 2.0 - side / 2.0, h * 0.08, side), h * 0.02, song);
        self.line((w * 0.5, h * 0.54, w * 0.8), h * 0.06, "center", WHITE, title);
        self.line((w * 0.5, h * 0.61, w * 0.8), h * 0.036, "center", SOFT, artist);
        self.message(h * 0.72, &format!("{} {}%", self.t(T::Preparing), (share * 100.0).round()));
        let (x, y, l) = (w * 0.3, h * 0.8, w * 0.4);
        self.rect((x, y, l, 6.0), 3.0, "#ffffff40");
        self.rect((x, y, l * share.clamp(0.0, 1.0) as f64, 6.0), 3.0, GOOD);
    }

    /// The bar below the lyrics.
    pub fn steering(&mut self, b: &Steering) {
        let u = self.whole();
        let (w, h) = self.full;
        let top = h - BOTTOM * u;
        self.rect((0.0, top, w, BOTTOM * u), 0.0, "#0b1020c0");
        // the song's time
        let y = top + 20.0 * u;
        let at = b.seeking.map_or(b.at, |s| s * b.duration);
        self.text(28.0 * u, y, 14.0 * u, "left", SOFT, &clock(at));
        self.text(w - 28.0 * u, y, 14.0 * u, "right", SOFT, &clock(b.duration));
        self.slider("seek", (78.0 * u, y, w - 156.0 * u, 6.0 * u), if b.duration > 0.0 { at / b.duration } else { 0.0 }, GOOD, T::Position);
        // what it does: the music on the left, the sound in the middle, the rest on the right
        let (y, tall) = (top + 40.0 * u, 44.0 * u);
        let half = y + tall / 2.0;
        let (icon, tip) = if b.playing { (Icon::Pause, T::Pause) } else { (Icon::Play, T::Play) };
        self.round("play", (28.0 * u, y, tall), icon, tip, true);
        self.pill("again", (84.0 * u, y, 168.0 * u, tall), Icon::Again, T::Again, false);
        let mid = w / 2.0 - 640.0 * u;
        let x = mid + 254.0 * u;
        self.text_in(x + 52.0 * u, half, 42.0 * u, 16.0 * u, "right", SOFT, self.t(T::Key));
        for (key, x, sign, on) in [("down", x + 60.0 * u, "−", b.key > -b.keys), ("up", x + 156.0 * u, "+", b.key < b.keys)] {
            let r = (x, y + 4.0 * u, 36.0 * u, 36.0 * u);
            if on {
                self.button(key, r, 18.0 * u, Some(PILL), self.t(if sign == "+" { T::KeyUp } else { T::KeyDown }));
            } else {
                self.rect(r, 18.0 * u, "#ffffff0c");
            }
            self.text(x + 18.0 * u, half, 22.0 * u, "center", if on { WHITE } else { "#ffffff50" }, sign);
        }
        let shown = if b.key == 0 { "0".to_string() } else { format!("{:+}", b.key) };
        if b.key != 0 {
            self.button("keep", (x + 100.0 * u, y + 4.0 * u, 52.0 * u, 36.0 * u), 10.0 * u, None, self.t(T::KeyKeep));
        }
        self.text(x + 126.0 * u, half, 20.0 * u, "center", if b.key == 0 { WHITE } else { GOOD }, &shown);
        // the song's own singer: on or off, and how loud
        let x = mid + 466.0 * u;
        let on = b.vocals > 0.0;
        self.button("singer", (x, y, 200.0 * u, tall), tall / 2.0, Some(if on { "#2f9bff70" } else { PILL }), self.t(if on { T::SingerOff } else { T::SingerOn }));
        self.text_in(x + 18.0 * u, half, 122.0 * u, 16.0 * u, "left", WHITE, self.t(T::Singer));
        self.switch((x + 148.0 * u, half), u, on);
        // (over the key, and only while there is a voice in another key)
        if b.key != 0 && b.vocals > 0.0 {
            let (wide, tall) = (244.0 * u, OVER * u);
            let (x, y) = (mid + 254.0 * u, top - tall - OVER_GAP * u);
            self.button("natural", (x, y, wide, tall), tall / 2.0, Some(if b.natural { "#1c4a80f0" } else { "#1b2136f0" }), self.t(T::NaturalHelp));
            self.text_in(x + 16.0 * u, y + tall / 2.0, wide - 74.0 * u, 15.0 * u, "left", WHITE, self.t(T::Natural));
            self.switch((x + wide - 50.0 * u, y + tall / 2.0), u, b.natural);
        }
        self.slider("vocals", (x + 218.0 * u, half, 108.0 * u, 6.0 * u), b.vocals as f64 / 100.0, WHITE, T::VocalsHelp);
        self.text(x + 338.0 * u, half, 15.0 * u, "left", WHITE, &format!("{:.0}%", b.vocals));
        self.pill("finish", (w - 214.0 * u, y, 186.0 * u, tall), Icon::Flag, T::Finish, true);
        self.pill("setup", (w - 426.0 * u, y, 202.0 * u, tall), Icon::Mic, T::Setup, false);
    }

    /// The button over the bar in a part without lyrics.
    pub fn skipping(&mut self) {
        let u = self.whole();
        let (w, h) = self.full;
        let (wide, tall) = (270.0 * u, 50.0 * u);
        self.pill("skip", ((w - wide) / 2.0, h - BOTTOM * u - tall - 22.0 * u, wide, tall), Icon::Next, T::Skip, true);
    }

    /// The buttons under the score; `next`: another song follows, `scores`: there are some to look at.
    pub fn after(&mut self, next: bool, scores: bool) {
        let u = self.whole();
        let (w, h) = self.full;
        let (y, wide, tall, gap) = (h - 78.0 * u, 240.0 * u, 54.0 * u, 16.0 * u);
        let all = [("again", Icon::Again, T::Again, true), ("next", Icon::Next, T::Next, next), ("choose", Icon::List, T::Another, true), ("scores", Icon::Podium, T::Scores, scores)];
        let buttons: Vec<_> = all.into_iter().filter(|b| b.3).collect();
        let n = buttons.len() as f64;
        let left = (w - n * wide - (n - 1.0) * gap) / 2.0;
        for (i, (key, icon, name, _)) in buttons.iter().enumerate() {
            self.pill(key, (left + i as f64 * (wide + gap), y, wide, tall), *icon, *name, i == 0);
        }
    }

    /// A song's scores in a panel, the newest first; a click beside it closes it.
    pub fn scores(&mut self, song: &Entry, all: &[&Score]) {
        let u = self.whole();
        let row = 46.0 * u;
        let tall = all.len().clamp(1, SCORES) as f64 * row;
        let (x, y) = self.sheet("scores", 660.0 * u, 122.0 * u + tall);
        let (left, room) = (x + 28.0 * u, 604.0 * u);
        self.text(left, y + 36.0 * u, 22.0 * u, "left", WHITE, self.t(T::Scores));
        let name = if song.artist.is_empty() { song.title.clone() } else { format!("{} — {}", song.title, song.artist) };
        self.line((left, y + 68.0 * u, room - 50.0 * u), 15.0 * u, "left", SOFT, &name);
        let top = best(all);
        // (it may be far down in the list)
        if let Some(b) = top {
            self.text(left + room - 56.0 * u, y + 36.0 * u, 18.0 * u, "right", GOOD, &format!("{} {:.3}", self.t(T::Best), b.points));
        }
        let outer = std::mem::take(&mut self.shapes);
        for (i, score) in all.iter().rev().enumerate() {
            let (y, wide) = (i as f64 * row, room - 14.0 * u);
            let half = y + (row - 6.0 * u) / 2.0;
            let first = top.is_some_and(|t| std::ptr::eq(t, *score));
            self.rect((0.0, y, wide, row - 6.0 * u), 10.0 * u, if first { "#ffd84a24" } else { CARD });
            let (day, hour) = score.moment(self.ja);
            self.text(16.0 * u, half, 16.0 * u, "left", WHITE, &day);
            self.text(172.0 * u, half, 15.0 * u, "left", SOFT, &hour);
            let mut more = vec![];
            if let Some(at) = score.until {
                more.push(self.t(T::Until).replace("{}", &clock(at)));
            }
            if score.key != 0 {
                more.push(format!("{} {:+}", self.t(T::Key), score.key));
            }
            self.line((238.0 * u, half, 180.0 * u), 14.0 * u, "left", SOFT, &more.join(" · "));
            let color = if first { GOOD } else { WHITE };
            if first {
                self.text(wide - 104.0 * u, half, 14.0 * u, "right", color, self.t(T::Best));
            }
            self.text(wide - 16.0 * u, half, 20.0 * u, "right", color, &format!("{:.3}", score.points));
        }
        let rows = std::mem::replace(&mut self.shapes, outer);
        self.shapes.push(obj(vec![
            ("kind", s("scroll")),
            ("key", s(&format!("{}-list", song.scores_key()))),
            ("x", num(left)),
            ("y", num(y + 94.0 * u)),
            ("w", num(room)),
            ("h", num(tall)),
            ("long", num(all.len() as f64 * row - 6.0 * u)),
            ("shapes", Value::Arr(rows)),
        ]));
    }

    /// A panel in the middle over a darker screen, with a cross to close it: where it begins.
    fn sheet(&mut self, key: &str, wide: f64, tall: f64) -> (f64, f64) {
        let u = unit(self.full.0, self.full.1);
        let (w, h) = self.full;
        self.button(&format!("{key}-away"), (0.0, 0.0, w, h), 0.0, Some("#05070f99"), "");
        let (x, y) = ((w - wide) / 2.0, (h - tall) / 2.0);
        // (a click on the panel itself does nothing)
        self.button("panel", (x, y, wide, tall), 18.0 * u, Some(SHEET), "");
        if let Some(Value::Obj(v)) = self.shapes.last_mut() {
            v.push(("over".into(), "#00000000".into()));
        }
        self.round(&format!("{key}-close"), (x + wide - 58.0 * u, y + 18.0 * u, 36.0 * u), Icon::Cross, T::Close, false);
        (x, y)
    }

    /// The panel for the microphone, the output, one's own voice and the background; a click beside it
    /// closes it.
    pub fn setup(&mut self, b: &Setup) {
        let u = self.whole();
        let long = |names: Option<&[String]>| names.map_or(1, |n| n.len() + 1);
        let rows = long(Some(b.microphones)).max(long(b.outputs.map(|o| o.0))).min(MICS);
        let row = 46.0 * u;
        let (wide, tall) = (900.0 * u, 276.0 * u + rows as f64 * row);
        let (x, y) = self.sheet("setup", wide, tall);
        let (left, room) = (x + 28.0 * u, wide - 56.0 * u);
        // what goes in on the left, where it comes out on the right
        let mut y = y + 36.0 * u;
        let half = (room - 28.0 * u) / 2.0;
        let right = left + half + 28.0 * u;
        self.text(left, y, 20.0 * u, "left", WHITE, self.t(T::Microphone));
        self.text(right, y, 20.0 * u, "left", WHITE, self.t(T::Output));
        y += 28.0 * u;
        let area = (left, y, half, rows as f64 * row);
        self.names("microphones", "mic", area, row, b.microphones, b.microphone, T::SystemMic);
        let area = (right, y, half, rows as f64 * row);
        if let Some((outputs, output)) = b.outputs {
            self.names("outputs", "out", area, row, outputs, output, T::SystemOutput);
        }
        y += rows as f64 * row + 34.0 * u;
        self.text(left, y, 20.0 * u, "left", WHITE, self.t(T::Myself));
        self.slider("myself", (left + 200.0 * u, y, room - 270.0 * u, 6.0 * u), b.myself as f64 / 100.0, GOOD, T::Myself);
        self.text(left + room, y, 16.0 * u, "right", WHITE, &format!("{:.0}%", b.myself));
        y += 30.0 * u;
        let (color, hint) = if b.mute { (GOOD, T::MyselfNot) } else { (SOFT, T::MyselfHint) };
        self.text_in(left, y, room, 14.0 * u, "left", color, self.t(hint));
        y += 48.0 * u;
        self.text(left, y, 20.0 * u, "left", WHITE, self.t(T::Background));
        let name = match b.background {
            "" => self.t(T::Cover),
            f => f.rsplit(['/', '\\']).next().unwrap_or(f),
        };
        self.line((left + 200.0 * u, y, room - 200.0 * u), 16.0 * u, "left", SOFT, name);
        y += 26.0 * u;
        let each = (room - 12.0 * u) / 2.0;
        for (i, (key, name)) in [("background", T::ChooseFile), ("cover", T::Cover)].into_iter().enumerate() {
            let r = (left + i as f64 * (each + 12.0 * u), y, each, 44.0 * u);
            self.button(key, r, 22.0 * u, Some(PILL), "");
            if key == "background" {
                if let Some(Value::Obj(v)) = self.shapes.last_mut() {
                    let types = ["jpg", "jpeg", "png", "webp", "gif", "mp4", "mkv", "mov", "webm", "avi", "m4v"];
                    v.retain(|(k, _)| k != "tip");
                    v.push(("tip".into(), s(crate::text::text(self.ja, T::BackgroundTip))));
                    v.push(("files".into(), Value::Arr(types.map(Value::from).to_vec())));
                }
            }
            self.text_in(r.0 + r.2 / 2.0, y + 22.0 * u, each - 30.0 * u, 16.0 * u, "center", WHITE, self.t(name));
        }
    }

    /// A list of devices to choose from, the computer's own choice first.
    fn names(&mut self, key: &str, each: &str, (x, y, w, h): Area, row: f64, names: &[String], chosen: &str, own: T) {
        let u = row / 46.0;
        let outer = std::mem::take(&mut self.shapes);
        for i in 0..=names.len() {
            let name = i.checked_sub(1).map_or("", |i| names[i].as_str());
            let on = name == chosen;
            let r = (0.0, i as f64 * row, w - 14.0 * u, row - 6.0 * u);
            self.button(&format!("{each}:{i}"), r, 10.0 * u, Some(if on { "#2f9bff50" } else { CARD }), "");
            let half = r.1 + r.3 / 2.0;
            self.circle(20.0 * u, half, 7.0 * u, if on { GOOD } else { "#ffffff30" });
            self.line((40.0 * u, half, r.2 - 56.0 * u), 16.0 * u, "left", WHITE, if i == 0 { self.t(own) } else { name });
        }
        let names_drawn = std::mem::replace(&mut self.shapes, outer);
        self.shapes.push(obj(vec![
            ("kind", s("scroll")),
            ("key", s(key)),
            ("x", num(x)),
            ("y", num(y)),
            ("w", num(w)),
            ("h", num(h)),
            ("long", num((names.len() + 1) as f64 * row - 6.0 * u)),
            ("shapes", Value::Arr(names_drawn)),
        ]));
    }
}

/// What the result says next to the song's other scores: `all` ends with this one.
pub fn compared(ja: bool, all: &[&Score]) -> Beside {
    let Some((now, before)) = all.split_last() else { return Beside::default() };
    let t = |t: T| text(ja, t);
    let top = best(before);
    let better = now.until.is_none() && top.is_some_and(|b| now.points > b.points);
    let words = match now.until {
        Some(at) => t(T::EndedAt).replace("{}", &clock(at)),
        None if better => t(T::NewBest).to_string(),
        None if before.is_empty() => t(T::FirstScore).to_string(),
        None => String::new(),
    };
    let told = |name: T, s: &Score| format!("{} {:.3}", t(name), s.points);
    let last = before.last().copied();
    // (the only one before was both)
    let top = top.filter(|b| last.is_none_or(|l| !std::ptr::eq(*b, l)) || before.len() > 1);
    Beside { now: words, better, before: top.map(|s| told(T::BestBefore, s)).into_iter().chain(last.map(|s| told(T::LastTime, s))).collect::<Vec<_>>().join(" · ") }
}

/// The name of the list for these words, under which the player keeps how far it was scrolled.
pub fn list_key(query: &str) -> String {
    format!("songs:{}", query.chars().take(150).collect::<String>())
}

/// About how wide a text is: full-width letters are as wide as they are high.
fn wide(text: &str, size: f64) -> f64 {
    text.chars().map(|c| if c as u32 >= 0x2E80 { 1.0 } else { 0.47 }).sum::<f64>() * size
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_asks_for_a_screen_more_on_both_sides() {
        let g = Grid::new(1280.0, 800.0, false);
        assert_eq!((g.columns, g.row), (2, 78.0));
        assert_eq!(Grid::new(300.0, 1200.0, true).columns, 1);
        let rows = (g.area.3 / 78.0).ceil() as usize + 1;
        assert_eq!(g.wanted(0.0), (0, rows * 6));
        let (from, count) = g.wanted(78.0 * 50.0);
        assert!(from % 2 == 0 && from <= 100 && from + count >= 100 + rows * 2, "{from} {count}");
        assert_eq!((g.long(0), g.long(1), g.long(4)), (0.0, 78.0, 156.0));
    }

    #[test]
    fn everything_lies_on_the_screen() {
        let songs = |n: usize| Found { from: 0, total: n, list: (0..n).map(|i| Entry { path: format!("/m/{i}.flac"), title: format!("Song {i}"), ..Default::default() }).collect() };
        let mics: Vec<String> = (0..9).map(|i| format!("Microphone {i}")).collect();
        for (w, h) in [(980.0, 620.0), (1024.0, 768.0), (1280.0, 800.0), (1920.0, 1080.0), (3840.0, 1600.0), (400.0, 700.0)] {
            for ja in [false, true] {
                let mut p = Paint::new(w, h, ja);
                let song = Entry { path: "/m/a.flac".into(), title: "A".into(), artist: "B".into(), duration: 200.0 };
                let sung = [Score { points: 92.431, ..Score::default() }, Score { points: 100.0, until: Some(80.0), key: -6, ..Score::default() }];
                let of = |e: &Entry| sung.iter().filter(|_| e.title != "Song 3").collect::<Vec<_>>();
                p.choice(&Grid::new(w, h, true), "", Some(&songs(4)), Some((&song, "back", T::GoOn)), &of);
                p.top(true, Some(("A", "B")), true, true);
                p.steering(&Steering { playing: true, at: 3.0, duration: 200.0, seeking: None, key: -2, keys: 6, vocals: 100.0, natural: true });
                p.skipping();
                p.after(true, true);
                let outputs = Some((&mics[..4], "")).filter(|_| w > 1000.0);
                p.setup(&Setup { microphones: &mics, microphone: "Microphone 3", outputs, myself: 20.0, mute: ja, background: "/v/sea.mp4" });
                // (another picture: only one panel is open at a time)
                let mut q = Paint::new(w, h, ja);
                q.scores(&song, &sung.iter().cycle().take(30).collect::<Vec<_>>());
                let mut keys = vec![];
                for v in p.shapes.iter().chain(q.shapes.iter().filter(|v| v.str_of("key") != "panel")) {
                    if !matches!(v.str_of("kind"), "button" | "slider" | "field" | "scroll") {
                        continue;
                    }
                    let n = |k: &str| v.get(k).and_then(Value::as_f64).unwrap();
                    let key = v.str_of("key").to_string();
                    assert!(n("x") >= 0.0 && n("y") >= 0.0 && n("x") + n("w") <= w + 0.1 && n("y") + n("h") <= h + 0.1, "{key} at {w} x {h}: {v:?}");
                    // (two buttons with one key would both be clicked; `setup()` alone has the panel's)
                    assert!(!keys.contains(&key) || key == "choose" || key == "again", "{key} is there twice");
                    keys.push(key);
                }
                for key in ["query", "songs:", "back", "choose", "full", "close", "seek", "play", "again", "down", "keep", "up", "singer", "vocals", "natural", "setup", "finish", "skip", "next", "scores", "scores-close", "microphones", "myself", "background", "cover"] {
                    assert!(keys.iter().any(|k| k == key), "{key} is there: {keys:?}");
                }
                assert!(keys.contains(&format!("{}-list", song.scores_key())), "{keys:?}");
            }
        }
    }

    /// The texts of a picture, those of its lists too.
    fn texts(shapes: &[Value]) -> Vec<String> {
        shapes.iter().flat_map(|v| if v.str_of("kind") == "scroll" { texts(v.get("shapes").unwrap().as_array()) } else { vec![v.str_of("text").to_string()] }).filter(|t| !t.is_empty()).collect()
    }

    #[test]
    fn the_search_box_says_what_it_is_for_until_something_is_typed() {
        let told = |query: &str| {
            let mut p = Paint::new(1280.0, 800.0, false);
            p.choice(&Grid::new(1280.0, 800.0, false), query, None, None, &|_| vec![]);
            // (not as the player's own hint, which can be dark on dark)
            assert!(p.shapes.iter().all(|v| v.get("hint").is_none()));
            texts(&p.shapes)
        };
        assert_eq!(told(""), [text(false, T::Choose), text(false, T::Search)]);
        assert_eq!(told("sea"), [text(false, T::Choose)]);
    }

    #[test]
    fn a_song_tells_its_best_score_and_all_of_them() {
        let of = |points: f64, until: Option<f64>| Score { points, until, ..Score::default() };
        let all = [of(90.233, None), of(98.0, Some(80.0)), of(88.12, None)];
        let song = Entry { path: "/m/a.flac".into(), title: "A".into(), duration: 200.0, ..Entry::default() };
        let card = |scores: &[&Score]| {
            let mut p = Paint::new(1280.0, 800.0, false);
            p.card((0.0, 0.0, 600.0, 68.0), &song, 1.0, scores);
            (texts(&p.shapes), p.shapes.iter().any(|v| v.str_of("key") == song.scores_key()))
        };
        assert_eq!(card(&[]), (vec!["A".into(), "3:20".into()], false));
        assert_eq!(card(&all.iter().collect::<Vec<_>>()), (vec!["A".into(), "Best 90.233".into(), "3:20".into()], true));
        // one that was ended early is no best one, but it is there
        assert_eq!(card(&[&all[1]]), (vec!["A".into(), "Your scores".into(), "3:20".into()], true));
        let mut p = Paint::new(1280.0, 800.0, false);
        p.scores(&song, &all.iter().collect::<Vec<_>>());
        let told = texts(&p.shapes);
        let points: Vec<&String> = told.iter().filter(|t| t.contains('.')).collect();
        assert_eq!(points, ["Best 90.233", "88.120", "98.000", "90.233"]);
        assert_eq!(told.iter().filter(|t| *t == "Best").count(), 1);
        assert_eq!(told[told.iter().position(|t| t == "Best").unwrap() + 1], "90.233");
        assert!(told.contains(&"until 1:20".to_string()), "{told:?}");
    }

    #[test]
    fn a_result_is_set_beside_the_scores_before() {
        let of = |points: f64, until: Option<f64>| Score { points, until, ..Score::default() };
        let (low, high, part) = (of(80.0, None), of(90.0, None), of(99.0, Some(61.0)));
        let told = |all: &[&Score]| {
            let b = compared(false, all);
            (b.now, b.better, b.before)
        };
        let is = |now: &str, better: bool, before: &str| (now.to_string(), better, before.to_string());
        assert_eq!(told(&[]), is("", false, ""));
        assert_eq!(told(&[&low]), is("Your first score for this song", false, ""));
        assert_eq!(told(&[&low, &high]), is("New best!", true, "Last time 80.000"));
        assert_eq!(told(&[&high, &low, &low]), is("", false, "Best before 90.000 · Last time 80.000"));
        assert_eq!(told(&[&high, &high]), is("", false, "Last time 90.000"));
        // what was not sung to the end is neither a best score nor one to beat
        assert_eq!(told(&[&low, &part]), is("Ended at 1:01, so it does not count as your best", false, "Last time 80.000"));
        assert_eq!(told(&[&low, &part, &high]), is("New best!", true, "Best before 80.000 · Last time 99.000"));
        assert_eq!(told(&[&part, &low]), is("", false, "Last time 99.000"));
        assert_eq!(compared(true, &[&low, &high]).now, "自己ベスト更新！");
    }

    #[test]
    fn a_song_keeps_its_key() {
        let a = Entry { path: "/m/a.flac".into(), ..Default::default() };
        assert_eq!(a.key(), Entry { title: "Another".into(), ..a.clone() }.key());
        assert_ne!(a.key(), Entry { path: "/m/b.flac".into(), ..Default::default() }.key());
        assert_eq!((clock(0.0), clock(61.4), clock(3599.6)), ("0:00".into(), "1:01".into(), "60:00".into()));
    }
}
