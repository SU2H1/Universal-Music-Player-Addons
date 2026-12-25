//! What the screen shows, as shapes the player draws (`docs/components.md` in the player's
//! repository, "A stage"): the clock, the timer, the song and its lyrics, each at its place,
//! and what the user sets it up with.

use ump_addon::json::{obj, Value};

use crate::settings::{Behind, Settings, Widget, WIDGETS};
use crate::text::{minutes, place, text, T};
use crate::timer::Timer;

const WHITE: &str = "#ffffff";
const SOFT: &str = "#ffffffc8";
const WEAK: &str = "#ffffffa8";
/// Who filmed the fireplace, and the licence.
const CREDIT: &str = "Video: Jeffrey Beach (CC BY 3.0)";
const SHADE: &str = "#0000001e";
const PANEL: &str = "#14110ff2";
const TILE: &str = "#ffffff16";
/// The glow of the embers: what is chosen, and what is left of the timer.
const EMBER: &str = "#ffa04a";
const OVER: &str = "#ffffff24";

fn num(v: f64) -> Value {
    Value::Num((v * 100.0).round() / 100.0)
}

/// Everything a picture depends on.
pub struct View<'a> {
    pub w: f64,
    pub h: f64,
    pub ja: bool,
    pub settings: &'a Settings,
    pub time: String,
    pub date: String,
    /// the song's path, title and artist
    pub song: Option<(String, String, String)>,
    pub playing: bool,
    /// the line sung now and the next one
    pub lyrics: (String, String),
    pub timer: Timer,
    /// what is left of the timer, written and as a share of all of it
    pub left: (String, f64),
    /// the pointer moved a moment ago: the buttons are there
    pub buttons: bool,
    /// the part that sets the screen up is open
    pub panel: bool,
    pub full_screen: bool,
    /// how much of the screen is still black while it appears (1 to 0)
    pub black: f64,
}

#[derive(Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Shapes as they are put down.
#[derive(Default)]
struct Paint {
    shapes: Vec<Value>,
}

impl Paint {
    fn put(&mut self, kind: &str, a: Area, more: Vec<(&str, Value)>) {
        let mut v = vec![("kind", kind.into()), ("x", num(a.x)), ("y", num(a.y)), ("w", num(a.w)), ("h", num(a.h))];
        v.extend(more);
        self.shapes.push(obj(v));
    }

    fn rect(&mut self, a: Area, round: f64, fill: &str) {
        self.put("rect", a, vec![("round", num(round)), ("fill", fill.into())]);
    }

    fn outline(&mut self, a: Area, round: f64, line: &str, thick: f64) {
        self.put("rect", a, vec![("round", num(round)), ("line", line.into()), ("thick", num(thick))]);
    }

    fn circle(&mut self, x: f64, y: f64, r: f64, fill: &str) {
        self.shapes.push(obj(vec![("kind", "circle".into()), ("x", num(x)), ("y", num(y)), ("r", num(r)), ("fill", fill.into())]));
    }

    fn path(&mut self, points: &[(f64, f64)], fill: Option<&str>, line: Option<(&str, f64)>) {
        let mut v = vec![("kind", "path".into()), ("points", Value::Arr(points.iter().flat_map(|p| [num(p.0), num(p.1)]).collect()))];
        v.extend(fill.map(|f| ("fill", f.into())));
        v.extend(line.into_iter().flat_map(|(c, t)| [("line", c.into()), ("thick", num(t))]));
        self.shapes.push(obj(v));
    }

    /// A line of text: `x` is where it begins (`left`), its middle or its end, `y` its middle.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: f64, y: f64, w: f64, size: f64, align: &str, fill: &str, cut: bool, words: &str) {
        if !words.is_empty() {
            self.put(
                "text",
                Area { x, y, w, h: 0.0 },
                vec![("size", num(size)), ("align", align.into()), ("fill", fill.into()), ("cut", cut.into()), ("text", words.into())],
            );
        }
    }

    /// The same over a picture: with a soft shadow, so that it can be read on every one.
    #[allow(clippy::too_many_arguments)]
    fn shaded(&mut self, x: f64, y: f64, w: f64, size: f64, align: &str, fill: &str, cut: bool, words: &str) {
        // (two rings of faint copies, a little lower than the text)
        let d = (size * 0.028).max(0.8);
        for (ring, n) in [(1.0, 6), (2.1, 9)] {
            for i in 0..n {
                let (sin, cos) = (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos();
                self.text(x + d * ring * cos, y + d * (ring * sin + 0.8), w, size, align, SHADE, cut, words);
            }
        }
        self.text(x, y, w, size, align, fill, cut, words);
    }

    fn button(&mut self, a: Area, round: f64, fill: Option<&str>, key: &str, tip: &str) {
        let mut v = vec![("round", num(round)), ("over", OVER.into()), ("key", key.into()), ("tip", tip.into())];
        v.extend(fill.map(|f| ("fill", f.into())));
        self.put("button", a, v);
    }
}

/// The whole picture, as the player's `shapes`.
pub fn picture(v: &View) -> Vec<Value> {
    let mut p = Paint::default();
    let unit = (v.w / 1280.0).min(v.h / 720.0).clamp(0.55, 2.4);
    let panel = if v.panel { 340f64.min(v.w * 0.5) } else { 0.0 };
    widgets(&mut p, v, v.w - panel, unit);
    if v.black > 0.0 {
        p.rect(Area { x: 0.0, y: 0.0, w: v.w, h: v.h }, 0.0, &format!("#000000{:02x}", (v.black.min(1.0) * 255.0).round() as u8));
    }
    if v.buttons || v.panel {
        bar(&mut p, v, v.w - panel);
    }
    if v.panel {
        set_up(&mut p, v, panel);
    }
    p.shapes
}

/// The height each needs, and how the text stands at the place `at`.
fn height(v: &View, w: Widget, at: usize, u: f64) -> f64 {
    let middle = at % 3 == 1;
    match w {
        Widget::Clock => 124.0 * u,
        Widget::Timer => 92.0 * u,
        Widget::Song if v.song.is_none() => 0.0,
        Widget::Song if middle => 208.0 * u,
        Widget::Song => 88.0 * u,
        Widget::Lyrics if v.lyrics.0.is_empty() && v.lyrics.1.is_empty() => 0.0,
        Widget::Lyrics => 92.0 * u,
    }
}

fn widgets(p: &mut Paint, v: &View, w: f64, u: f64) {
    let margin = 44.0 * u;
    let gap = 24.0 * u;
    // the buttons lie at the bottom while they are shown: what stands in the middle there makes
    // room, and beside them only when the window is too narrow for both
    let bar = v.buttons || v.panel;
    let side = (w - BAR) / 2.0 - margin - 14.0;
    let narrow = side < 260.0 * u;
    let bottom = |place: usize| if bar && (place == 7 || narrow) { v.h - 88.0 + margin / 2.0 } else { v.h };
    let at = |place: usize| WIDGETS.into_iter().filter(move |w| v.settings.place(*w) == Some(place)).map(move |w| (w, height(v, w, place, u))).filter(|w| w.1 > 0.0);
    // darker behind what stands at the top and at the bottom, for pictures as bright as the text
    for (row, down) in [(0, true), (2, false)] {
        let high = (row * 3..row * 3 + 3).map(|c| at(c).map(|w| w.1 + gap).sum::<f64>()).fold(0.0, f64::max);
        if high > 0.0 {
            let high = (high + margin * 1.6).min(v.h * 0.6);
            for i in 1..=48 {
                let h = high * i as f64 / 48.0;
                p.rect(Area { x: 0.0, y: if down { 0.0 } else { v.h - h }, w: v.w, h }, 0.0, "#00000003");
            }
        }
    }
    for place in 0..9 {
        let list: Vec<(Widget, f64)> = at(place).collect();
        let high = list.iter().map(|w| w.1).sum::<f64>() + gap * list.len().saturating_sub(1) as f64;
        let mut y = match place / 3 {
            0 => margin,
            1 => (v.h - high) / 2.0,
            _ => bottom(place) - margin - high,
        };
        let (align, x) = match place % 3 {
            0 => ("left", margin),
            1 => ("center", w / 2.0),
            _ => ("right", w - margin),
        };
        // as wide as the places beside it leave
        let row = place / 3 * 3;
        let beside = (row..row + 3).filter(|c| *c != place).any(|c| at(c).next().is_some());
        let mut wide = (w - 2.0 * margin) * if beside { 0.32 } else { 0.94 };
        if bar && row == 6 && place != 7 && !narrow {
            wide = wide.min(side);
        }
        for (widget, h) in list {
            let spot = Spot { x, y, wide, align, u };
            match widget {
                Widget::Clock => {
                    p.shaded(x, y + 46.0 * u, wide, 92.0 * u, align, WHITE, false, &v.time);
                    p.shaded(x, y + 108.0 * u, wide, 23.0 * u, align, SOFT, false, &v.date);
                }
                Widget::Timer => timer(p, v, spot),
                Widget::Song => song(p, v, spot),
                Widget::Lyrics => {
                    p.shaded(x, y + 27.0 * u, wide, 40.0 * u, align, WHITE, false, &v.lyrics.0);
                    p.shaded(x, y + 74.0 * u, wide, 25.0 * u, align, WEAK, false, &v.lyrics.1);
                }
            }
            y += h + gap;
        }
    }
}

/// Where a widget stands: `x` as `align` says, `y` its top.
struct Spot {
    x: f64,
    y: f64,
    wide: f64,
    align: &'static str,
    u: f64,
}

impl Spot {
    /// The left edge of something `w` wide.
    fn left(&self, w: f64) -> f64 {
        match self.align {
            "left" => self.x,
            "center" => self.x - w / 2.0,
            _ => self.x - w,
        }
    }
}

fn timer(p: &mut Paint, v: &View, s: Spot) {
    let u = s.u;
    let long = (230.0 * u).min(s.wide);
    let left = s.left(long);
    let up = v.timer == Timer::Up;
    let words = if up { text(v.ja, T::Up) } else { &v.left.0 };
    p.shaded(s.x, s.y + 32.0 * u, s.wide, if up { 44.0 } else { 62.0 } * u, s.align, if up { EMBER } else { WHITE }, false, words);
    let line = Area { x: left, y: s.y + 74.0 * u, w: long, h: 5.0 * u };
    p.rect(line, 2.5 * u, "#ffffff48");
    if v.left.1 > 0.0 {
        let paused = matches!(v.timer, Timer::Paused { .. });
        p.rect(Area { w: (long * v.left.1.min(1.0)).max(5.0 * u), ..line }, 2.5 * u, if paused { SOFT } else { EMBER });
    }
    // on the screen opened by hand a click starts and pauses it
    if v.buttons || v.panel {
        let does = press(v.timer);
        p.button(Area { x: left - 10.0 * u, y: s.y - 6.0 * u, w: long + 20.0 * u, h: 96.0 * u }, 10.0 * u, None, "timer", text(v.ja, does));
    }
}

/// What a press of the timer does.
fn press(t: Timer) -> T {
    match t {
        Timer::Ready => T::Start,
        Timer::Running { .. } => T::Pause,
        Timer::Paused { .. } => T::GoOn,
        Timer::Up => T::Reset,
    }
}

fn song(p: &mut Paint, v: &View, s: Spot) {
    let Some((path, title, artist)) = &v.song else { return };
    let u = s.u;
    let middle = s.align == "center";
    let side = if middle { 128.0 } else { 88.0 } * u;
    let cover = Area { x: s.left(side), y: s.y, w: side, h: side };
    p.rect(Area { x: cover.x - u, y: cover.y + 2.0 * u, w: side + 2.0 * u, h: side + 2.0 * u }, 9.0 * u, "#00000060");
    p.put("cover", cover, vec![("round", num(8.0 * u)), ("song", path.as_str().into())]);
    let (x, y) = match s.align {
        "left" => (s.x + side + 20.0 * u, s.y + 28.0 * u),
        "right" => (s.x - side - 20.0 * u, s.y + 28.0 * u),
        _ => (s.x, s.y + side + 32.0 * u),
    };
    let wide = if middle { s.wide } else { s.wide - side - 20.0 * u };
    p.shaded(x, y, wide, 29.0 * u, s.align, WHITE, true, title);
    p.shaded(x, y + 35.0 * u, wide, 21.0 * u, s.align, SOFT, true, artist);
}

/// The round buttons at the bottom, and how long their bar is.
const KEYS: [(&str, T); 6] = [("previous", T::Previous), ("play", T::Play), ("next", T::Next), ("panel", T::Arrange), ("full", T::FullScreen), ("close", T::Close)];
const EACH: f64 = 54.0;
const BAR: f64 = EACH * KEYS.len() as f64 + 20.0;

fn bar(p: &mut Paint, v: &View, w: f64) {
    let y = v.h - 52.0;
    let left = (w - BAR) / 2.0;
    p.rect(Area { x: left, y: y - 28.0, w: BAR, h: 56.0 }, 28.0, "#14110fd8");
    for (i, (key, tip)) in KEYS.into_iter().enumerate() {
        let x = left + 10.0 + EACH * (i as f64 + 0.5);
        let on = (key == "panel" && v.panel) || (key == "full" && v.full_screen);
        let tip = if key == "play" && v.playing { T::Pause } else { tip };
        p.button(Area { x: x - 22.0, y: y - 22.0, w: 44.0, h: 44.0 }, 22.0, on.then_some("#ffffff2c"), key, text(v.ja, tip));
        sign(p, key, x, y, v.playing);
    }
}

/// A sign drawn from its middle.
fn sign(p: &mut Paint, key: &str, x: f64, y: f64, playing: bool) {
    let line = Some((WHITE, 2.0));
    let at = |points: &[(f64, f64)]| points.iter().map(|q| (x + q.0, y + q.1)).collect::<Vec<_>>();
    match key {
        "play" if playing => {
            for dx in [-7.0, 2.0] {
                p.rect(Area { x: x + dx, y: y - 8.5, w: 5.0, h: 17.0 }, 1.5, WHITE);
            }
        }
        "play" => p.path(&at(&[(-6.0, -9.0), (9.0, 0.0), (-6.0, 9.0)]), Some(WHITE), None),
        "previous" | "next" => {
            let f = if key == "next" { 1.0 } else { -1.0 };
            p.path(&at(&[(-7.0 * f, -7.0), (4.0 * f, 0.0), (-7.0 * f, 7.0)]), Some(WHITE), None);
            p.rect(Area { x: x + 5.5 * f - 1.25, y: y - 7.0, w: 2.5, h: 14.0 }, 1.0, WHITE);
        }
        "panel" => {
            for (dy, knob) in [(-6.0, 3.0), (0.0, -4.0), (6.0, 2.0)] {
                p.path(&at(&[(-9.0, dy), (9.0, dy)]), None, line);
                p.circle(x + knob, y + dy, 3.2, WHITE);
            }
        }
        "full" => {
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                p.path(&at(&[(3.0 * sx, 8.0 * sy), (8.0 * sx, 8.0 * sy), (8.0 * sx, 3.0 * sy)]), None, line);
            }
        }
        _ => {
            p.path(&at(&[(-6.5, -6.5), (6.5, 6.5)]), None, line);
            p.path(&at(&[(-6.5, 6.5), (6.5, -6.5)]), None, line);
        }
    }
}

/// The part at the right that sets the screen up.
fn set_up(p: &mut Paint, v: &View, w: f64) {
    let (t, s) = (|t: T| text(v.ja, t), v.settings);
    p.rect(Area { x: v.w - w, y: 0.0, w, h: v.h }, 0.0, PANEL);
    let mut q = Paint::default();
    let (left, wide) = (20.0, w - 40.0);
    let mut y = 34.0;
    q.text(left, y, wide - 40.0, 20.0, "left", WHITE, false, t(T::IdleScreen));
    q.button(Area { x: w - 52.0, y: y - 16.0, w: 32.0, h: 32.0 }, 16.0, None, "panel-close", t(T::Close));
    sign(&mut q, "close", w - 36.0, y, false);

    let head = |q: &mut Paint, y: &mut f64, name: T| {
        *y += 48.0;
        q.text(left, *y, wide, 13.0, "left", WEAK, false, t(name));
        *y += 16.0;
    };
    // ---- the background
    head(&mut q, &mut y, T::Background);
    for (behind, name, key) in [(Behind::Fire, T::Fireplace, "fire"), (Behind::Own, T::Own, "own"), (Behind::Cover, T::Cover, "cover")] {
        let chosen = s.behind == behind;
        let row = Area { x: left, y, w: wide, h: 40.0 };
        // the first time it asks for the file
        if behind == Behind::Own && s.file.is_empty() {
            files(&mut q, row, "file", t(name));
        } else {
            q.button(row, 9.0, Some(TILE), key, t(name));
        }
        if chosen {
            q.outline(row, 9.0, EMBER, 1.6);
        }
        q.circle(left + 20.0, y + 20.0, 7.0, "#ffffff38");
        if chosen {
            q.circle(left + 20.0, y + 20.0, 4.5, EMBER);
        }
        q.text(left + 38.0, y + 20.0, wide - 50.0, 15.0, "left", WHITE, false, t(name));
        y += 46.0;
        // its licence asks for the author's name (`media/README.md`)
        if behind == Behind::Fire && chosen {
            q.text(left + 38.0, y + 8.0, wide - 44.0, 12.0, "left", WEAK, true, CREDIT);
            y += 26.0;
        }
        if behind == Behind::Own && !s.file.is_empty() {
            let name = s.file.rsplit(['/', '\\']).next().unwrap_or("");
            q.text(left + 38.0, y + 12.0, wide - 38.0 - 92.0, 13.0, "left", SOFT, true, name);
            let change = Area { x: left + wide - 84.0, y: y - 2.0, w: 84.0, h: 28.0 };
            files(&mut q, change, "file", t(T::Change));
            q.text(change.x + 42.0, y + 12.0, 76.0, 13.0, "center", WHITE, false, t(T::Change));
            y += 36.0;
        }
    }
    y += 20.0;
    q.text(left, y, 90.0, 15.0, "left", WHITE, false, t(T::Darkness));
    q.put(
        "slider",
        Area { x: left + 104.0, y: y - 2.5, w: wide - 108.0, h: 5.0 },
        vec![("fill", EMBER.into()), ("back", "#ffffff38".into()), ("key", "dark".into()), ("value", num(s.dark / 90.0)), ("tip", t(T::Darkness).into())],
    );
    // ---- what stands on it
    head(&mut q, &mut y, T::OnScreen);
    for (widget, name) in [(Widget::Clock, T::Clock), (Widget::Song, T::Song), (Widget::Lyrics, T::Lyrics), (Widget::Timer, T::Timer)] {
        let now = s.place(widget);
        q.rect(Area { x: left, y, w: wide, h: 66.0 }, 9.0, TILE);
        q.text(left + 14.0, y + 24.0, wide - 130.0, 15.0, "left", WHITE, false, t(name));
        q.text(left + 14.0, y + 44.0, wide - 130.0, 13.0, "left", if now.is_some() { EMBER } else { WEAK }, false, now.map_or(t(T::Off), |i| place(v.ja, i)));
        // its place on a small screen; the chosen one again takes it away
        for i in 0..9 {
            let (cw, ch) = (30.0, 16.0);
            let cell = Area { x: left + wide - 108.0 + (i % 3) as f64 * (cw + 3.0), y: y + 6.0 + (i / 3) as f64 * (ch + 3.0), w: cw, h: ch };
            let chosen = now == Some(i);
            let tip = if chosen { t(T::Off) } else { place(v.ja, i) };
            q.button(cell, 3.0, Some(if chosen { EMBER } else { "#ffffff2c" }), &format!("place:{}:{i}", widget.key()), &format!("{}: {tip}", t(name)));
        }
        y += 72.0;
        if widget == Widget::Timer && now.is_some() {
            y += 14.0;
            steps(&mut q, v, left, y, "timer", &minutes(v.ja, s.timer));
            let half = (wide - 128.0 - 8.0) / 2.0;
            for (i, (key, name)) in [("timer", press(v.timer)), ("timer:reset", T::Reset)].into_iter().enumerate() {
                let b = Area { x: left + 128.0 + i as f64 * (half + 8.0), y: y - 15.0, w: half, h: 30.0 };
                q.button(b, 8.0, Some(if i == 0 { "#c8641ee0" } else { TILE }), &format!("{key}:panel"), t(name));
                q.text(b.x + half / 2.0, y, half - 8.0, 14.0, "center", WHITE, false, t(name));
            }
            y += 24.0;
        }
    }
    // ---- when it comes
    head(&mut q, &mut y, T::ByItself);
    y += 16.0;
    let after = if s.after == 0 { t(T::Never).to_string() } else { minutes(v.ja, s.after) };
    steps(&mut q, v, left, y, "after", &after);
    y += 30.0;
    let row = Area { x: left, y, w: wide, h: 52.0 };
    q.button(row, 9.0, Some(TILE), "fill", t(T::Fill));
    q.text(left + 14.0, y + 18.0, wide - 80.0, 15.0, "left", WHITE, false, t(T::Fill));
    q.text(left + 14.0, y + 37.0, wide - 80.0, 12.0, "left", WEAK, false, t(T::FillHelp));
    let switch = Area { x: left + wide - 52.0, y: y + 15.0, w: 38.0, h: 22.0 };
    q.rect(switch, 11.0, if s.fill { EMBER } else { "#ffffff38" });
    q.circle(switch.x + if s.fill { 27.0 } else { 11.0 }, switch.y + 11.0, 8.0, WHITE);
    y += 72.0;
    p.put("scroll", Area { x: v.w - w, y: 0.0, w, h: v.h }, vec![("key", "set-up".into()), ("long", num(y)), ("shapes", Value::Arr(q.shapes))]);
}

/// A button that opens the system's dialog for a picture or a video.
fn files(q: &mut Paint, a: Area, key: &str, tip: &str) {
    const TYPES: [&str; 14] = ["jpg", "jpeg", "png", "webp", "gif", "bmp", "mp4", "mkv", "mov", "webm", "m4v", "avi", "ts", "wmv"];
    let types = Value::Arr(TYPES.into_iter().map(Value::from).collect());
    q.put("button", a, vec![("round", num(9.0)), ("fill", TILE.into()), ("over", OVER.into()), ("key", key.into()), ("tip", tip.into()), ("files", types)]);
}

/// `− 25 min +`, 120 wide.
fn steps(q: &mut Paint, v: &View, x: f64, y: f64, key: &str, value: &str) {
    for (dx, name, tip, plus) in [(0.0, "less", T::Less, false), (90.0, "more", T::More, true)] {
        q.button(Area { x: x + dx, y: y - 15.0, w: 30.0, h: 30.0 }, 15.0, Some(TILE), &format!("{key}:{name}"), text(v.ja, tip));
        let c = x + dx + 15.0;
        q.path(&[(c - 5.0, y), (c + 5.0, y)], None, Some((WHITE, 1.8)));
        if plus {
            q.path(&[(c, y - 5.0), (c, y + 5.0)], None, Some((WHITE, 1.8)));
        }
    }
    q.text(x + 60.0, y, 58.0, 14.0, "center", WHITE, false, value);
}
