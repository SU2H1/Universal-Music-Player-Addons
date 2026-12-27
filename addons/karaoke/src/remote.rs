//! Karaoke's remote: what a paired phone or another computer shows to work the Karaoke on this
//! computer.  It has the song that is sung here (its key, its singer, the way over a part without
//! lyrics), the songs of the library, to sing or to reserve them, and the reservations.  The
//! player hands each picture over and tells what was done with it (`docs/components.md` there, "A
//! remote"); all lengths are points of that device.

use std::time::Instant;

use ump_addon::json::{obj, Value};

use crate::look::{clock, compared, list_key, Entry, Found, Icon, Steering, CARD, DARK, OFF, ON, PILL, SHEET};
use crate::queue::Reserved;
use crate::screen::{num, s, Area, Beside, Paint, GOOD, SOFT, WHITE};
use crate::text::T;
use crate::{lock, scrolled, Karaoke, Ready, KEYS};

/// From this width on the song stands beside the list, in a part this wide.
const WIDE: f64 = 760.0;
const SIDE: f64 = 390.0;
/// The space at the edges, and the heights of the tabs, of the bar at the bottom and of a row.
const EDGE: f64 = 16.0;
const TABS: f64 = 52.0;
const FOOT: f64 = 66.0;
pub(crate) const ROW: f64 = 66.0;
const BACK: &str = "#0f1429";
const BAR: &str = "#0a0f20";
/// What this many devices look at is remembered.
const DEVICES: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tab {
    #[default]
    Now,
    Songs,
    Queue,
}

/// What a phone or another computer shows.
#[derive(Default)]
pub struct View {
    tab: Tab,
    /// the words in the search box, and how often it was emptied: a box keeps what is typed into
    /// it, so an empty one is another box
    query: String,
    emptied: u32,
    found: Option<Found>,
    /// the song whose buttons are open
    card: Option<Entry>,
    seen: Option<Instant>,
}

impl View {
    fn field(&self) -> String {
        format!("query:{}", self.emptied)
    }
}

/// How it stands with the song on the computer's screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    /// Karaoke is not open there
    Closed,
    /// no song was chosen yet
    Empty,
    /// it is prepared (0 to 1)
    Soon(f32),
    /// it cannot be sung
    Not(T),
    Sung,
    /// its score is shown
    Over,
}

/// The song on the computer's screen, and what can be done with it.
struct Now {
    is: Is,
    song: Entry,
    steering: Steering,
    /// a part without lyrics can be skipped
    skip: bool,
    /// one's own voice: how loud, and that it cannot come out of the speakers
    myself: f32,
    mute: bool,
    points: f64,
    beside: Beside,
    /// another song follows, by itself in so many seconds; the name of a reserved one
    follows: Option<Option<f64>>,
    next: Option<String>,
}

/// What a device is told besides its picture, and what the player is.
#[derive(Default)]
struct Told {
    notice: String,
    /// Karaoke is to open on this computer
    opens: bool,
}

impl Karaoke {
    /// The picture for a phone or another computer, after what the user did with the one before.
    pub(crate) fn remote(&mut self, m: &Value) -> Value {
        let number = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let device = |k: &str| m.get("device").map(|d| d.str_of(k).to_string()).unwrap_or_default();
        let (id, by) = (device("id"), device("name"));
        let ja = m.str_of("language") == "ja";
        let mut view = self.views.remove(&id).unwrap_or_default();
        // (the window of this computer may be out of sight, and then it asks for no pictures)
        let heard = m.get("song").map(|s| s.str_of("path").to_string()).unwrap_or_default();
        if self.open && self.chosen.is_none() && heard == lock(&self.shared.song).0 {
            (self.playing, self.duration) = (m.str_of("state") == "playing", number("duration"));
        }
        self.turn();
        let mut told = Told::default();
        for input in m.get("input").map(|i| i.as_array()).unwrap_or_default() {
            self.press(&mut view, input, &by, ja, &mut told);
        }
        if let Some(found) = m.get("songs") {
            view.found = Some(Found::read(found));
        }
        let mut p = Paint::new(number("width"), number("height"), ja);
        let now = self.now(number("position"), ja);
        let wanted = p.remote(&view, &now, self.queue.all(), &|key| scrolled(m, key));
        let every = match now.is {
            Is::Soon(_) => 0.7,
            Is::Sung if now.steering.playing => 1.0,
            _ if now.follows.flatten().is_some() => 1.0,
            _ => 2.0,
        };
        let mut remote = vec![("background", s(BACK)), ("every", every.into()), ("shapes", Value::Arr(p.shapes))];
        if let Some((from, count)) = wanted {
            remote.push(("find", obj(vec![("query", s(&view.query)), ("from", (from as f64).into()), ("count", (count as f64).into())])));
        }
        if !told.notice.is_empty() {
            remote.push(("notice", s(&told.notice)));
        }
        let mut answer = vec![("remote", obj(remote))];
        if told.opens {
            answer.push(("stage", true.into()));
        }
        view.seen = Some(Instant::now());
        self.views.insert(id, view);
        if self.views.len() > DEVICES {
            let oldest = self.views.iter().min_by_key(|v| v.1.seen).map(|v| v.0.clone());
            self.views.remove(&oldest.unwrap_or_default());
        }
        obj(answer)
    }

    /// What was done on a device named `by`.
    fn press(&mut self, view: &mut View, input: &Value, by: &str, ja: bool, told: &mut Told) {
        let found = |key: &str, of: fn(&Entry) -> String| view.found.as_ref().and_then(|f| f.song(key, of)).cloned();
        let moving = input.get("moving").and_then(Value::as_bool).unwrap_or(false);
        match input.str_of("key") {
            // (a key stands only once in a picture: the tab, and another way there)
            "tab:now" | "to-now" => view.tab = Tab::Now,
            "tab:songs" | "to-songs" => view.tab = Tab::Songs,
            "tab:queue" => view.tab = Tab::Queue,
            "clear" => (view.query, view.emptied) = (String::new(), view.emptied + 1),
            k if k.starts_with("query:") => {
                // (not what a box still told that is gone by now)
                if k == view.field() {
                    view.query = input.str_of("value").to_string();
                }
            }
            k if k.starts_with("song:") => view.card = found(k, Entry::key),
            "card-away" => view.card = None,
            k @ ("sing" | "soon" | "reserve") => {
                if let Some(song) = view.card.take() {
                    self.wish(song, k, by, ja, told);
                    // (what happens next is seen there)
                    if k == "sing" && told.notice.is_empty() {
                        view.tab = Tab::Now;
                    }
                }
            }
            "take-back" => {
                if let Some(song) = view.card.take() {
                    self.queue.cancel(&song.path);
                }
            }
            k if k.starts_with("reserve:") => {
                let Some(song) = found(k, Entry::reserve_key) else { return };
                if self.queue.place(&song.path).is_some() {
                    self.queue.cancel(&song.path);
                } else {
                    self.wish(song, "reserve", by, ja, told);
                }
            }
            "open" => (self.opens, told.opens) = (true, true),
            // what the computer's own screen has as well (not a slider's place while it is moved: the
            // song would jump with it)
            "seek" if moving => {}
            k @ ("play" | "seek" | "again" | "skip" | "finish" | "next" | "down" | "up" | "keep" | "singer" | "natural" | "vocals" | "myself") => {
                // (it may show the list of songs, over the one that rests)
                let key = match k {
                    "play" if self.choosing => "back",
                    "again" | "skip" | "finish" => {
                        self.choosing = false;
                        k
                    }
                    _ => k,
                };
                self.input(&obj(vec![("key", s(key)), ("value", input.get("value").cloned().unwrap_or(Value::Null)), ("moving", moving.into())]));
            }
            k => {
                self.arrange(k);
            }
        }
    }

    /// Sings a song now (`sing`), next (`soon`), or after the ones that are reserved.
    fn wish(&mut self, song: Entry, how: &str, by: &str, ja: bool, told: &mut Told) {
        if how != "reserve" {
            self.queue.cancel(&song.path);
        }
        let name = song.name();
        let path = song.path.clone();
        // (its window may be minimised: the player brings it up)
        told.opens = how == "sing";
        if how == "sing" && self.open {
            self.choose(&song);
            return;
        }
        if !self.queue.add(song, by, how != "reserve") {
            told.notice = crate::text::text(ja, T::TooMany).to_string();
            return;
        }
        if how == "sing" {
            self.opens = true;
            return;
        }
        // nothing is sung: it can begin (the list stays, for the ones after it)
        if self.idle() {
            self.next_reserved();
            told.notice = format!("{}: {name}", crate::text::text(ja, T::NowSung));
            return;
        }
        let place = self.queue.place(&path).unwrap_or(1).to_string();
        let words = |ja: bool| crate::text::text(ja, T::ReservedAs).replacen("{}", &place, 1).replacen("{}", &name, 1);
        told.notice = words(ja);
        let who = if by.is_empty() { String::new() } else { format!(" · {by}") };
        self.news = Some((words(self.ja) + &who, Instant::now()));
    }

    /// The song on this computer's screen, `position` seconds in.
    fn now(&self, position: f64, ja: bool) -> Now {
        let is = match &lock(&self.shared.song).1 {
            _ if !self.open => Is::Closed,
            Ready::No => Is::Empty,
            Ready::Soon(share) => Is::Soon(*share),
            Ready::Not(why) => Is::Not(*why),
            Ready::Yes(_) if self.finished => Is::Over,
            Ready::Yes(_) => Is::Sung,
        };
        // (it rests at its beginning, or the player tells of the one before)
        let begins = self.chosen.is_some() || self.waits.is_some() || self.anew || !self.begun;
        let at = if begins { 0.0 } else { position };
        let steering = Steering {
            playing: self.playing && !begins,
            at,
            duration: self.duration,
            seeking: None,
            key: self.shared.key.load(std::sync::atomic::Ordering::Relaxed),
            keys: KEYS,
            vocals: self.settings.vocals,
            natural: self.settings.natural,
        };
        let song = self.entry();
        Now {
            is,
            steering,
            skip: !begins && self.skip(at).is_some(),
            myself: self.settings.myself,
            mute: self.mic.as_ref().is_some_and(|m| m.mute()),
            points: self.judged.total as f64,
            beside: if self.kept { compared(ja, &self.scores.of(&song)) } else { Beside::default() },
            follows: if self.queue.is_empty() { self.follow.then_some(None) } else { Some(self.left()) },
            next: self.queue.first().map(|r| r.song.name()),
            song,
        }
    }
}

impl Paint {
    /// The whole picture; the songs it wants, as the first and how many (None: it shows none).
    fn remote(&mut self, view: &View, now: &Now, reserved: &[Reserved], scroll: &dyn Fn(&str) -> f64) -> Option<(usize, usize)> {
        let (w, h) = self.full;
        let wide = w >= WIDE;
        let (left, tab) = match view.tab {
            Tab::Now if wide => (SIDE, Tab::Songs),
            tab => (if wide { SIDE } else { 0.0 }, tab),
        };
        let song = matches!(now.is, Is::Soon(_) | Is::Not(_) | Is::Sung | Is::Over);
        if wide {
            self.part_now((0.0, 0.0, SIDE, h), now, true);
            self.rect((SIDE, 0.0, 1.0, h), 0.0, "#ffffff18");
        }
        let mut tabs = vec![("tab:songs", self.t(T::Songs).to_string(), tab == Tab::Songs), ("tab:queue", self.counted(T::Reservations, reserved.len()), tab == Tab::Queue)];
        if !wide {
            tabs.insert(0, ("tab:now", self.t(T::NowSung).to_string(), tab == Tab::Now));
        }
        self.tabs((left, 0.0, w - left, TABS), 1.0, Some(BAR), &tabs);
        let foot = if !wide && tab != Tab::Now && song { FOOT } else { 0.0 };
        let area = (left, TABS, w - left, h - TABS - foot);
        let wanted = match tab {
            Tab::Now => {
                self.part_now(area, now, false);
                None
            }
            Tab::Songs => Some(self.part_songs(area, view, reserved, scroll)),
            Tab::Queue => {
                self.part_queue(area, reserved, scroll);
                None
            }
        };
        if foot > 0.0 {
            self.foot(now);
        }
        if let Some(card) = &view.card {
            self.choices(card, now, reserved.iter().any(|r| r.song.path == card.path));
        }
        wanted
    }

    /// A name with how many there are of it, if any.
    pub(crate) fn counted(&self, name: T, n: usize) -> String {
        if n > 0 { format!("{} · {n}", self.t(name)) } else { self.t(name).to_string() }
    }

    /// The names of parts beside each other: the key, the name, and whether it is the one shown.
    /// (`k`: how large, here and below)
    pub(crate) fn tabs(&mut self, (x, y, w, h): Area, k: f64, back: Option<&str>, tabs: &[(&str, String, bool)]) {
        if let Some(back) = back {
            self.rect((x, y, w, h), 0.0, back);
        }
        let each = w / tabs.len() as f64;
        for (i, (key, name, on)) in tabs.iter().enumerate() {
            let x = x + i as f64 * each;
            self.button(key, (x, y, each, h), 0.0, None, "");
            self.text_in(x + each / 2.0, y + h / 2.0, each - 12.0 * k, 15.0 * k, "center", if *on { WHITE } else { SOFT }, name);
            if *on {
                self.rect((x + 14.0 * k, y + h - 3.0 * k, each - 28.0 * k, 3.0 * k), 1.5 * k, GOOD);
            }
        }
    }

    /// A box to search in, with the words in it, and a cross that empties it.
    pub(crate) fn search(&mut self, field: &str, (x, y, w): (f64, f64, f64), k: f64, query: &str) {
        let h = 44.0 * k;
        self.rect((x, y, w, h), h / 2.0, "#ffffff1c");
        self.sign(Icon::Search, (x + 16.0 * k, y + 14.0 * k, 16.0 * k, 16.0 * k), SOFT);
        let (at, long) = (x + 44.0 * k, w - 92.0 * k);
        self.shapes.push(obj(vec![
            ("kind", s("field")),
            ("key", s(field)),
            ("x", num(at)),
            ("y", num(y)),
            ("w", num(long)),
            ("h", num(h)),
            ("size", num(16.0 * k)),
            ("value", s(query)),
            ("fill", s(WHITE)),
        ]));
        if query.is_empty() {
            self.text_in(at, y + h / 2.0, long, 16.0 * k, "left", SOFT, self.t(T::Search));
        } else {
            self.button("clear", (x + w - h, y, h, h), h / 2.0, None, self.t(T::ClearSearch));
            self.sign(Icon::Cross, (x + w - 28.0 * k, y + 16.0 * k, 12.0 * k, 12.0 * k), SOFT);
        }
    }

    /// Text over at most `lines` lines, from `y` down, each in the middle.
    pub(crate) fn words(&mut self, (x, y, w): (f64, f64, f64), size: f64, lines: usize, color: &str, words: &str) {
        self.shapes.push(obj(vec![
            ("kind", s("words")),
            ("x", num(x + w / 2.0)),
            ("y", num(y)),
            ("w", num(w)),
            ("size", num(size)),
            ("align", s("center")),
            ("fill", s(color)),
            ("lines", (lines as f64).into()),
            ("text", s(words)),
        ]));
    }

    /// The song on the computer's screen; `alone`: the songs are beside it, not behind a tab.
    fn part_now(&mut self, (x, y, w, h): Area, b: &Now, alone: bool) {
        // (first to see how high it is)
        let mut trial = Paint::new(self.full.0, self.full.1, self.ja);
        let long = trial.now((w, h), b, alone);
        self.scrolled("now", (x, y, w, h), long, |p| {
            p.now((w, h), b, alone);
        });
    }

    /// The same from (0, 0) on; how high it is.
    fn now(&mut self, (w, h): (f64, f64), b: &Now, alone: bool) -> f64 {
        let (x, room, mid) = (EDGE, w - 2.0 * EDGE, w / 2.0);
        let long = room.min(290.0);
        let pill = (mid - long / 2.0, long, 50.0);
        if let Is::Closed | Is::Empty = b.is {
            let y = (h * 0.32).max(40.0);
            self.circle(mid, y, 34.0, CARD);
            self.sign(Icon::Mic, (mid - 13.0, y - 13.0, 26.0, 26.0), GOOD);
            let says = if b.is == Is::Closed { T::NotOpen } else { T::Choose };
            self.words((x, y + 54.0, room), 17.0, 3, WHITE, self.t(says));
            let y = y + 122.0;
            if b.is == Is::Closed {
                self.pill("open", (pill.0, y, pill.1, pill.2), Icon::Mic, T::OpenThere, true);
            } else if !alone {
                self.pill("to-songs", (pill.0, y, pill.1, pill.2), Icon::Search, T::Songs, true);
            }
            return y + pill.2 + EDGE;
        }
        // what is below the song's name, first of all how high it is: the cover takes what is left
        let below = match b.is {
            Is::Sung => 40.0 + 80.0 + 66.0 + 154.0 + if b.mute && b.myself > 0.0 { 104.0 } else { 66.0 } + 64.0 + 30.0,
            Is::Over => if b.next.is_some() { 260.0 } else { 236.0 },
            _ => 150.0,
        };
        let side = (h - below - 96.0).min(room * 0.72).min(280.0);
        let mut y = EDGE;
        if side >= 110.0 {
            self.cover((mid - side / 2.0, y, side), 14.0, &b.song.path);
            y += side + 22.0;
            self.line((mid, y, room), 20.0, "center", WHITE, &b.song.title);
            self.line((mid, y + 25.0, room), 15.0, "center", SOFT, &b.song.artist);
            y += 48.0;
        } else {
            self.cover((x, y, 72.0), 10.0, &b.song.path);
            self.line((x + 86.0, y + 25.0, room - 86.0), 19.0, "left", WHITE, &b.song.title);
            self.line((x + 86.0, y + 49.0, room - 86.0), 15.0, "left", SOFT, &b.song.artist);
            y += 88.0;
        }
        match b.is {
            Is::Soon(share) => {
                self.words((x, y + 10.0, room), 15.0, 2, SOFT, self.t(T::Preparing));
                self.rect((x + 20.0, y + 64.0, room - 40.0, 6.0), 3.0, "#ffffff38");
                self.rect((x + 20.0, y + 64.0, (room - 40.0) * share.clamp(0.0, 1.0) as f64, 6.0), 3.0, GOOD);
                self.text(mid, y + 90.0, 15.0, "center", WHITE, &format!("{:.0}%", share * 100.0));
                y += 112.0;
            }
            Is::Not(why) => {
                self.words((x, y + 10.0, room), 16.0, 3, WHITE, self.t(why));
                y += 80.0;
                y = self.next_pill(b, pill, room, y);
            }
            Is::Over => {
                if b.points > 0.0 {
                    let long = crate::look::wide(&format!("{:.3}", b.points), 46.0);
                    self.text(mid - 14.0, y + 28.0, 46.0, "center", GOOD, &format!("{:.3}", b.points));
                    self.text(mid + long / 2.0 + 2.0, y + 38.0, 15.0, "left", WHITE, self.t(T::Points));
                    self.text_in(mid, y + 66.0, room, 15.0, "center", if b.beside.better { GOOD } else { WHITE }, &b.beside.now);
                    self.text_in(mid, y + if b.beside.now.is_empty() { 66.0 } else { 88.0 }, room, 14.0, "center", SOFT, &b.beside.before);
                } else {
                    self.words((x, y + 20.0, room), 16.0, 2, WHITE, self.t(T::NotHeard));
                }
                y = self.next_pill(b, pill, room, y + 112.0);
                self.pill("again", (pill.0, y, pill.1, pill.2), Icon::Again, T::Again, b.follows.is_none());
                y += pill.2 + 10.0;
            }
            _ => y = self.working((x, y, room), b),
        }
        if let Some(next) = b.next.as_ref().filter(|_| matches!(b.is, Is::Soon(_) | Is::Sung)) {
            self.line((mid, y + 10.0, room), 14.0, "center", SOFT, &self.t(T::NextIs).replacen("{}", next, 1));
            y += 28.0;
        }
        y + 8.0
    }

    /// The button for the song that follows, if there is one, with its name below; where it ends.
    fn next_pill(&mut self, b: &Now, (x, w, h): (f64, f64, f64), room: f64, y: f64) -> f64 {
        let Some(left) = b.follows else { return y };
        let name = self.next_name(T::Next, left);
        self.pill_of("next", (x, y, w, h), Icon::Next, &name, true);
        let Some(next) = &b.next else { return y + h + 10.0 };
        self.line((x + w / 2.0, y + h + 14.0, room), 14.0, "center", SOFT, next);
        y + h + 34.0
    }

    /// What works the song while it is sung, and where it ends.
    fn working(&mut self, (x, top, room): (f64, f64, f64), b: &Now) -> f64 {
        let (st, mid, right) = (&b.steering, x + room / 2.0, x + room);
        // its time
        let mut y = top + 8.0;
        self.slider("seek", (x, y, room, 6.0), if st.duration > 0.0 { st.at / st.duration } else { 0.0 }, GOOD, T::Position);
        self.text(x, y + 19.0, 13.0, "left", SOFT, &clock(st.at));
        self.text(right, y + 19.0, 13.0, "right", SOFT, &clock(st.duration));
        // from the beginning, on or off, over a part without lyrics
        y = top + 40.0;
        let skip = (room - 56.0 - 64.0 - 2.0 * 14.0).min(220.0);
        let left = mid - (56.0 + 64.0 + skip + 28.0) / 2.0;
        self.round("again", (left, y + 4.0, 56.0), Icon::Again, T::Again, false);
        let (icon, tip) = if st.playing { (Icon::Pause, T::Pause) } else { (Icon::Play, T::Play) };
        self.round("play", (left + 70.0, y, 64.0), icon, tip, true);
        let r = (left + 148.0, y + 9.0, skip, 46.0);
        if b.skip {
            self.pill("skip", r, Icon::Next, T::Skip, true);
        } else {
            self.rect(r, 23.0, OFF.0);
            self.signed(r, Icon::Next, self.t(T::Skip), OFF.1);
        }
        // the key
        y += 80.0;
        self.rect((x, y, room, 58.0), 14.0, CARD);
        let half = y + 29.0;
        self.text_in(x + 16.0, half, room - 200.0, 16.0, "left", WHITE, self.t(T::Key));
        for (key, at, sign, on) in [("down", right - 172.0, "−", st.key > -st.keys), ("up", right - 54.0, "+", st.key < st.keys)] {
            let r = (at, half - 22.0, 44.0, 44.0);
            if on {
                self.button(key, r, 22.0, Some(PILL), self.t(if sign == "+" { T::KeyUp } else { T::KeyDown }));
            } else {
                self.rect(r, 22.0, OFF.0);
            }
            self.text(at + 22.0, half, 24.0, "center", if on { WHITE } else { OFF.1 }, sign);
        }
        if st.key != 0 {
            self.button("keep", (right - 124.0, half - 22.0, 66.0, 44.0), 12.0, None, self.t(T::KeyKeep));
        }
        let shown = if st.key == 0 { "0".to_string() } else { format!("{:+}", st.key) };
        self.text(right - 91.0, half, 22.0, "center", if st.key == 0 { WHITE } else { GOOD }, &shown);
        // the song's own singer
        y += 66.0;
        self.rect((x, y, room, 146.0), 14.0, CARD);
        let on = st.vocals > 0.0;
        self.button("singer", (x, y, room, 54.0), 14.0, None, self.t(if on { T::SingerOff } else { T::SingerOn }));
        self.text_in(x + 16.0, y + 28.0, room - 90.0, 16.0, "left", WHITE, self.t(T::Singer));
        self.switch((right - 58.0, y + 28.0), 1.1, on);
        self.slider("vocals", (x + 16.0, y + 74.0, room - 86.0, 6.0), st.vocals as f64 / 100.0, WHITE, T::VocalsHelp);
        self.text(right - 16.0, y + 74.0, 15.0, "right", WHITE, &format!("{:.0}%", st.vocals));
        // (it is for a changed key, and has its place always: nothing moves under a finger that taps
        // + again)
        let voice = st.vocals > 0.0 && st.key != 0;
        self.text_in(x + 16.0, y + 120.0, room - 90.0, 15.0, "left", if voice { WHITE } else { OFF.1 }, self.t(T::Natural));
        if voice {
            self.button("natural", (x, y + 96.0, room, 48.0), 14.0, None, self.t(T::NaturalHelp));
            self.switch((right - 58.0, y + 120.0), 1.1, st.natural);
        } else {
            self.rect((right - 58.0, y + 109.0, 41.8, 22.0), 11.0, OFF.0);
            self.circle(right - if st.natural { 27.2 } else { 47.0 }, y + 120.0, 7.7, OFF.1);
        }
        // one's own voice
        y += 154.0;
        let mute = b.mute && b.myself > 0.0;
        self.rect((x, y, room, if mute { 96.0 } else { 58.0 }), 14.0, CARD);
        self.text_in(x + 16.0, y + 29.0, 92.0, 16.0, "left", WHITE, self.t(T::Myself));
        self.slider("myself", (x + 118.0, y + 29.0, room - 188.0, 6.0), b.myself as f64 / 100.0, GOOD, T::Myself);
        self.text(right - 16.0, y + 29.0, 15.0, "right", WHITE, &format!("{:.0}%", b.myself));
        if mute {
            self.words((x + 16.0, y + 54.0, room - 32.0), 13.0, 2, GOOD, self.t(T::MyselfNot));
        }
        y += if mute { 104.0 } else { 66.0 };
        self.pill("finish", (x, y + 4.0, room, 50.0), Icon::Flag, T::Finish, false);
        y + 64.0
    }

    /// The songs of the library with a search box; the first one wanted, and how many.
    fn part_songs(&mut self, (x, y, w, h): Area, view: &View, reserved: &[Reserved], scroll: &dyn Fn(&str) -> f64) -> (usize, usize) {
        let (left, room) = (x + EDGE, w - 2.0 * EDGE);
        self.search(&view.field(), (left, y + 10.0, room), 1.0, &view.query);
        let area = (left, y + 64.0, w - EDGE, h - 64.0);
        let key = list_key(&view.query);
        let rows = (area.3 / ROW).ceil().max(1.0) as usize + 1;
        let first = ((scroll(&key) / ROW).max(0.0) as usize).saturating_sub(rows);
        if let Some(found) = &view.found {
            if found.total == 0 {
                self.words((left, y + 120.0, room), 16.0, 2, SOFT, self.t(if view.query.trim().is_empty() { T::NoSongs } else { T::NoMatch }));
            }
            self.scrolled(&key, area, found.total as f64 * ROW + 8.0, |p| {
                for (i, song) in found.list.iter().enumerate() {
                    let y = (found.from + i) as f64 * ROW;
                    p.button(&song.key(), (0.0, y, room, ROW - 8.0), 12.0, Some(CARD), "");
                    p.row((0.0, y, room - 60.0, ROW - 8.0), 1.0, &song.path, &song.title, &song.artist);
                    p.plus(song, (room - 51.0, y + (ROW - 8.0) / 2.0), 1.0, reserved.iter().position(|r| r.song.path == song.path));
                }
            });
        }
        (first, rows * 3)
    }

    /// The button that reserves a song, with a +, or takes the reservation back, with its `place`
    /// among them: `at` is its left side and its middle.
    pub(crate) fn plus(&mut self, song: &Entry, (x, half): (f64, f64), k: f64, place: Option<usize>) {
        let d = 42.0 * k;
        let r = (x, half - d / 2.0, d, d);
        match place {
            Some(n) => {
                self.button(&song.reserve_key(), r, d / 2.0, Some(ON), self.t(T::TakeBack));
                self.text_in(x + d / 2.0, half, 34.0 * k, 17.0 * k, "center", WHITE, &(n + 1).to_string());
            }
            None => {
                self.button(&song.reserve_key(), r, d / 2.0, Some(PILL), self.t(T::Reserve));
                self.sign(Icon::Plus, (x + 13.5 * k, half - 7.5 * k, 15.0 * k, 15.0 * k), WHITE);
            }
        }
    }

    /// A song's cover, its title and what is below it.
    pub(crate) fn row(&mut self, (x, y, w, h): Area, k: f64, path: &str, title: &str, under: &str) {
        self.cover((x + 6.0 * k, y + 6.0 * k, h - 12.0 * k), 8.0 * k, path);
        let left = x + h + 6.0 * k;
        self.line((left, y + h * 0.34, w - h - 12.0 * k), 16.0 * k, "left", WHITE, title);
        self.line((left, y + h * 0.7, w - h - 12.0 * k), 13.0 * k, "left", SOFT, under);
    }

    /// The reservations, in the order they are sung.
    fn part_queue(&mut self, (x, y, w, h): Area, reserved: &[Reserved], scroll: &dyn Fn(&str) -> f64) {
        let room = w - 2.0 * EDGE;
        if reserved.is_empty() {
            let y = y + (h * 0.3).max(30.0);
            self.words((x + EDGE, y, room), 17.0, 2, WHITE, self.t(T::NoneReserved));
            self.words((x + EDGE, y + 34.0, room), 14.0, 3, SOFT, self.t(T::ReserveHere));
            return;
        }
        self.waiting_list((x + EDGE, y, w - EDGE, h), EDGE, 1.0, reserved, scroll("reserved"));
    }

    /// The reserved songs in a list that scrolls, `margin` narrower than its `area`.
    pub(crate) fn waiting_list(&mut self, (x, y, w, h): Area, margin: f64, k: f64, reserved: &[Reserved], scrolled: f64) {
        // (only what is in sight of a long list, and a screen more on both sides)
        let (each, room) = (ROW * k, w - margin);
        let rows = (h / each).ceil() as usize + 1;
        let first = ((scrolled / each).max(0.0) as usize).saturating_sub(rows);
        self.scrolled("reserved", (x, y, w, h), 12.0 * k + reserved.len() as f64 * each, |p| {
            for (i, r) in reserved.iter().enumerate().skip(first).take(rows * 3) {
                let (y, tall, d) = (12.0 * k + i as f64 * each, each - 8.0 * k, 42.0 * k);
                let half = y + tall / 2.0;
                p.rect((0.0, y, room, tall), 12.0 * k, CARD);
                p.text_in(20.0 * k, half, 32.0 * k, 17.0 * k, "center", if i == 0 { GOOD } else { WHITE }, &(i + 1).to_string());
                p.row((36.0 * k, y, room - if i > 0 { 140.0 } else { 92.0 } * k, tall), k, &r.song.path, &r.song.title, &r.under());
                if i > 0 {
                    p.round(&format!("lift:{}", r.id), (room - 98.0 * k, half - d / 2.0, d), Icon::Up, T::MoveUp, false);
                }
                p.round(&format!("drop:{}", r.id), (room - 50.0 * k, half - d / 2.0, d), Icon::Cross, T::TakeBack, false);
            }
        });
    }

    /// The song on the computer's screen below another part.
    fn foot(&mut self, b: &Now) {
        let (w, h) = self.full;
        let y = h - FOOT;
        self.rect((0.0, y, w, FOOT), 0.0, BAR);
        self.button("to-now", (0.0, y, w - 70.0, FOOT), 0.0, None, self.t(T::NowSung));
        self.row((EDGE - 6.0, y + 3.0, w - 80.0, FOOT - 6.0), 1.0, &b.song.path, &b.song.title, &b.song.artist);
        let at = (w - 62.0, y + 10.0, 46.0);
        match b.is {
            Is::Sung if b.steering.playing => self.round("play", at, Icon::Pause, T::Pause, true),
            Is::Sung => self.round("play", at, Icon::Play, T::Play, true),
            Is::Soon(share) => self.text(w - 16.0, y + FOOT / 2.0, 15.0, "right", GOOD, &format!("{:.0}%", share * 100.0)),
            _ if b.follows.is_some() => self.round("next", at, Icon::Next, T::Next, true),
            _ => self.round("again", at, Icon::Again, T::Again, true),
        }
    }

    /// What can be done with a song of the list; a tap beside it closes it.
    fn choices(&mut self, song: &Entry, now: &Now, reserved: bool) {
        let (w, h) = self.full;
        self.button("card-away", (0.0, 0.0, w, h), 0.0, Some("#05070fb8"), "");
        let wide = w.min(440.0);
        let tall = 82.0 + 66.0 + 2.0 * 58.0 + EDGE;
        // from below on a phone, in the middle of a larger screen
        let (x, y) = if w >= WIDE { ((w - wide) / 2.0, (h - tall) / 2.0) } else { ((w - wide) / 2.0, h - tall) };
        // (a tap on the panel itself does nothing)
        self.button("panel", (x, y, wide, tall + if w >= WIDE { 0.0 } else { 24.0 }), 20.0, Some(SHEET), "");
        if let Some(Value::Obj(v)) = self.shapes.last_mut() {
            v.push(("over".into(), "#00000000".into()));
        }
        let (left, room) = (x + EDGE, wide - 2.0 * EDGE);
        self.row((left - 6.0, y + 10.0, room, 64.0), 1.0, &song.path, &song.title, &song.artist);
        let mut y = y + 86.0;
        let ends = matches!(now.is, Is::Soon(_) | Is::Sung);
        let r = (left, y, room, 58.0);
        self.button("sing", r, 29.0, Some(GOOD), "");
        self.signed((left, if ends { y - 7.0 } else { y + 4.0 }, room, 50.0), Icon::Mic, self.t(T::SingNow), DARK);
        if ends {
            self.text_in(left + room / 2.0, y + 43.0, room - 40.0, 12.5, "center", "#141830c0", self.t(T::EndsThis));
        }
        y += 66.0;
        self.pill("soon", (left, y, room, 50.0), Icon::Next, T::SingNext, false);
        y += 58.0;
        if reserved {
            self.pill("take-back", (left, y, room, 50.0), Icon::Cross, T::TakeBack, false);
        } else {
            self.pill("reserve", (left, y, room, 50.0), Icon::Plus, T::Reserve, false);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::queue::Queue;
    use crate::tests::{evening, picture, player, ready, Asked};
    use ump_addon::json::parse;

    pub(crate) fn number(v: &Value, k: &str) -> f64 {
        v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
    }

    /// The keys of what can be touched, those in a list too. Everything lies in what holds it.
    pub(crate) fn keys(shapes: &[Value], (w, h): (f64, f64), of: &str) -> Vec<String> {
        let mut out = vec![];
        for v in shapes {
            let (kind, key) = (v.str_of("kind"), v.str_of("key").to_string());
            let (x, y) = (number(v, "x"), number(v, "y"));
            let (from, to) = match kind {
                "text" => {
                    let long = crate::look::wide(v.str_of("text"), number(v, "size")).min(number(v, "w"));
                    match v.str_of("align") {
                        "left" => (x, x + long),
                        "right" => (x - long, x),
                        _ => (x - long / 2.0, x + long / 2.0),
                    }
                }
                "words" if v.str_of("align") == "center" => (x - number(v, "w") / 2.0, x + number(v, "w") / 2.0),
                "path" | "circle" => (0.0, 0.0),
                _ => (x, x + number(v, "w")),
            };
            assert!(from >= -0.1 && to <= w + 0.1, "{of}: {v:?}");
            if !matches!(kind, "path" | "circle") && key != "panel" {
                assert!(y >= -0.1 && y + number(v, "h") <= h + 0.1, "{of}: {v:?}");
            }
            if kind == "scroll" {
                out.extend(keys(v.get("shapes").unwrap().as_array(), (number(v, "w"), number(v, "long").max(number(v, "h"))), of));
            }
            if !key.is_empty() {
                assert!(!out.contains(&key), "{of}: {key} is there twice");
                out.push(key);
            }
        }
        out
    }

    #[test]
    fn everything_lies_on_every_device() {
        let songs: Vec<Entry> = (0..60).map(|i| Entry { path: format!("/m/{i}.flac"), title: format!("Song {i} with a name that is rather long for a phone"), artist: "Somebody".into(), duration: 200.0 }).collect();
        let mut queue = Queue::default();
        songs[3..33].iter().for_each(|e| assert!(queue.add(e.clone(), "The phone of somebody", false)));
        for size in [(320.0, 480.0), (360.0, 560.0), (412.0, 780.0), (412.0, 915.0), (700.0, 380.0), (820.0, 1180.0), (1280.0, 620.0)] {
            for ja in [false, true] {
                for is in [Is::Closed, Is::Empty, Is::Soon(0.4), Is::Not(T::NoData), Is::Sung, Is::Over] {
                    for (tab, card, full) in [(Tab::Now, None, true), (Tab::Songs, None, true), (Tab::Songs, Some(4), true), (Tab::Songs, Some(1), false), (Tab::Queue, None, true), (Tab::Queue, None, false)] {
                        let now = Now {
                            is,
                            song: songs[0].clone(),
                            steering: Steering { playing: true, at: 61.0, duration: 200.0, seeking: None, key: if full { -2 } else { 0 }, keys: KEYS, vocals: if full { 100.0 } else { 0.0 }, natural: true },
                            skip: full,
                            myself: 20.0,
                            mute: full,
                            points: if full { 92.431 } else { 0.0 },
                            beside: Beside { now: "New best!".into(), better: true, before: "Best before 90.000 · Last time 80.000".into() },
                            follows: full.then_some(Some(11.2)),
                            next: full.then(|| songs[3].name()),
                        };
                        let view = View { tab, card: card.map(|i: usize| songs[i].clone()), found: Some(Found { from: 0, total: 60, list: songs.clone() }), query: if full { "song".into() } else { String::new() }, ..View::default() };
                        let mut p = Paint::new(size.0, size.1, ja);
                        let none = Queue::default();
                        let wanted = p.remote(&view, &now, if full { queue.all() } else { none.all() }, &|_| 0.0);
                        let of = format!("{size:?} {ja} {is:?} {tab:?} {full}");
                        let keys = keys(&p.shapes, size, &of);
                        let there = |k: &str| keys.iter().any(|key| key == k || k.ends_with(':') && key.starts_with(k));
                        let wide = size.0 >= WIDE;
                        assert_eq!(wanted.is_some(), tab == Tab::Songs || wide && tab == Tab::Now, "{of}");
                        assert!(there("tab:songs") && there("tab:queue"), "{of}: {keys:?}");
                        let mut wants = vec![];
                        if tab == Tab::Now || wide {
                            wants.extend(match is {
                                Is::Closed => vec!["open"],
                                Is::Sung => vec!["seek", "again", "play", "down", "up", "singer", "vocals", "myself", "finish"],
                                Is::Over => vec!["again"],
                                _ => vec![],
                            });
                            if is == Is::Sung && full {
                                wants.extend(["skip", "keep", "natural"]);
                            }
                            if matches!(is, Is::Over | Is::Not(_)) && full {
                                wants.push("next");
                            }
                        } else {
                            wants.push("tab:now");
                        }
                        wants.extend(match (tab, card) {
                            (Tab::Songs, Some(4)) => vec!["song:", "reserve:", "card-away", "sing", "soon", "take-back"],
                            (Tab::Songs, Some(_)) => vec!["sing", "soon", "reserve"],
                            (Tab::Songs, None) => vec!["songs:", "query:0", "clear"],
                            (Tab::Queue, _) if full => vec!["reserved", "lift:2", "drop:1"],
                            _ => vec![],
                        });
                        for key in wants.into_iter().filter(|k| *k != "clear" || full) {
                            assert!(there(key), "{of}: {key} is there: {keys:?}");
                        }
                    }
                }
            }
        }
    }

    /// What the add-on answers to a phone that does this.
    fn asked_by(k: &mut Karaoke, id: &str, song: &str, inputs: &[(&str, &str)]) -> Value {
        let inputs = inputs.iter().map(|(key, value)| format!(r#"{{"key": "{key}", "value": {value}}}"#)).collect::<Vec<_>>().join(", ");
        k.remote(&parse(&format!(r#"{{"type": "remote", "device": {{"id": "{id}", "name": "Phone {id}"}}, "width": 412, "height": 780, "language": "en", "song": {{"path": "{song}"}}, "state": "playing", "position": 6, "duration": 10, "input": [{inputs}]}}"#)).unwrap())
    }

    fn shown(v: &Value) -> String {
        v.get("remote").unwrap().to_string()
    }

    #[test]
    fn a_phone_works_the_song_on_the_screen() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, ..]) = evening(&host);
        picture(&mut k, &asked, &a.path, "playing", 6.0, false);
        let press = |k: &mut Karaoke, key: &str, value: &str| {
            let v = asked_by(k, "1", &a.path, &[(key, value)]);
            assert!(v.get("stage").is_none());
            (shown(&v), std::mem::take(&mut lock(&asked).2))
        };
        let (first, calls) = press(&mut k, "tab:now", "true");
        assert!(first.contains(r#""text":"A""#) && first.contains(r#""every":1"#) && first.contains("0:06") && calls.is_empty(), "{first}");
        press(&mut k, "down", "true");
        let (shown, calls) = press(&mut k, "down", "true");
        assert!(shown.contains(r#""text":"-2""#) && calls == ["restart_sound"], "{calls:?} {shown}");
        assert!(press(&mut k, "keep", "true").0.contains(r#""text":"0""#));
        assert!(press(&mut k, "singer", "true").0.contains("100%"));
        assert!(press(&mut k, "vocals", "0.4").0.contains("40%"));
        assert_eq!(press(&mut k, "play", "true").1, ["pause"]);
        assert_eq!(press(&mut k, "seek", "0.5").1, ["seek"]);
        // nothing else of the computer's screen is within its reach
        for key in ["close", "full", "setup", "background", "choose", "mic:1", "out:1", "scores"] {
            assert_eq!(press(&mut k, key, "true").1, [""; 0], "{key}");
        }
        assert!(k.open && !k.setup && !k.choosing && k.looked_at.is_none());
        // the score, and again
        assert!(press(&mut k, "finish", "true").0.contains(r#""again""#) && k.finished);
        assert!(press(&mut k, "again", "true").1.contains(&"play_song".to_string()) && !k.finished);
    }

    #[test]
    fn a_place_in_the_song_is_taken_when_the_slider_is_let_go() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, ..]) = evening(&host);
        for (moving, calls) in [(true, 0), (false, 1)] {
            let m = format!(r#"{{"device": {{"id": "1"}}, "width": 412, "height": 780, "song": {{"path": "{}"}}, "state": "playing", "position": 6, "duration": 10, "input": [{{"key": "seek", "value": 0.5, "moving": {moving}}}]}}"#, a.path);
            k.remote(&parse(&m).unwrap());
            assert_eq!((std::mem::take(&mut lock(&asked).2).len(), k.seeking), (calls, None), "{moving}");
        }
    }

    #[test]
    fn a_phone_reserves_songs() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, b, c]) = evening(&host);
        picture(&mut k, &asked, &a.path, "playing", 6.0, false);
        // it asks for the songs that match, and gets them
        let v = asked_by(&mut k, "1", &a.path, &[("tab:songs", "true"), ("query:0", r#""ban""#)]);
        let find = v.get("remote").unwrap().get("find").unwrap();
        assert_eq!((find.str_of("query"), number(find, "from")), ("ban", 0.0));
        assert!(number(find, "count") >= 30.0 && number(find, "count") <= 200.0);
        let found = k.found.clone();
        k.views.get_mut("1").unwrap().found = found.clone();
        // one song after the others, and one before them
        let v = asked_by(&mut k, "1", &a.path, &[(&b.reserve_key(), "true")]);
        assert_eq!(v.get("remote").unwrap().str_of("notice"), "Reserved, number 1: B — Band");
        let v = asked_by(&mut k, "1", &a.path, &[(&c.key(), "true")]);
        assert!(shown(&v).contains("Sing next") && shown(&v).contains("Ends the song on the screen"));
        let v = asked_by(&mut k, "1", &a.path, &[("soon", "true")]);
        assert_eq!(v.get("remote").unwrap().str_of("notice"), "Reserved, number 1: C — Band");
        assert_eq!(k.queue.all().iter().map(|r| format!("{} {}", r.song.title, r.by)).collect::<Vec<_>>(), ["C Phone 1", "B Phone 1"]);
        // the computer's screen says so for a moment
        assert!(picture(&mut k, &asked, &a.path, "playing", 6.0, false).0.contains("Reserved, number 1: C — Band · Phone 1"));
        // another phone sees them too, and moves them; each has its own part open
        let v = asked_by(&mut k, "2", &a.path, &[("tab:queue", "true"), ("lift:1", "true")]);
        assert!(shown(&v).contains("Band · Phone 1") && !shown(&v).contains(r#""find""#));
        assert!(asked_by(&mut k, "1", &a.path, &[]).get("remote").unwrap().get("find").is_some());
        assert_eq!(k.queue.first().unwrap().song.title, "B");
        // taken back in the list
        let v = asked_by(&mut k, "1", &a.path, &[(&b.reserve_key(), "true"), (&c.key(), "true"), ("take-back", "true")]);
        assert!(k.queue.is_empty() && v.get("remote").unwrap().get("notice").is_none());
        // now: the song on the screen ends
        asked_by(&mut k, "1", &a.path, &[(&b.key(), "true"), ("sing", "true")]);
        assert_eq!((k.title.as_str(), k.chosen.as_deref(), k.views["1"].tab), ("B", Some(b.path.as_str()), Tab::Now));
        // an emptied box is another one, and what the old one still tells is left out
        asked_by(&mut k, "1", &a.path, &[("clear", "true"), ("query:0", r#""ban""#)]);
        assert_eq!((k.views["1"].query.as_str(), k.views["1"].field().as_str()), ("", "query:1"));
        // only so many devices are remembered
        for i in 0..40 {
            asked_by(&mut k, &format!("x{i}"), &a.path, &[]);
        }
        assert!(k.views.len() == DEVICES && k.views.contains_key("x39"));
    }

    #[test]
    fn a_song_from_a_phone_begins_when_nothing_is_sung() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, b, c]) = evening(&host);
        let found = k.found.clone();
        let see = |k: &mut Karaoke, id: &str| {
            asked_by(k, id, "", &[]);
            k.views.get_mut(id).unwrap().found = found.clone();
        };
        // Karaoke is not open: a reservation waits, the button opens it with that song
        k.close();
        see(&mut k, "1");
        let v = asked_by(&mut k, "1", "", &[(&b.reserve_key(), "true")]);
        assert!(v.get("stage").is_none() && shown(&v).contains("number 1") && k.queue.all().len() == 1);
        let v = asked_by(&mut k, "1", "", &[("tab:now", "true")]);
        assert!(shown(&v).contains("Karaoke is not open on the computer."), "{v:?}");
        assert_eq!(asked_by(&mut k, "1", "", &[("open", "true")]).get("stage"), Some(&Value::Bool(true)));
        picture(&mut k, &asked, "/m/x.flac", "playing", 5.0, false);
        assert!(k.open && !k.choosing && k.queue.is_empty() && k.title == "B");
        // "Sing now" opens it too, before those that were reserved
        k.close();
        asked_by(&mut k, "1", "", &[(&b.reserve_key(), "true"), (&c.key(), "true")]);
        assert_eq!(asked_by(&mut k, "1", "", &[("sing", "true")]).get("stage"), Some(&Value::Bool(true)));
        picture(&mut k, &asked, "/m/x.flac", "playing", 5.0, false);
        assert_eq!((k.title.as_str(), k.queue.first().unwrap().song.title.as_str()), ("C", "B"));
        k.queue.clear();
        // the list is open and nothing was sung yet, or the song is over
        for over in [false, true] {
            (k.chosen, k.choosing, k.after) = (None, true, over.then(Instant::now));
            *lock(&k.shared.song) = if over { (a.path.clone(), Ready::Yes(std::sync::Arc::new(crate::tests::sung_well().0))) } else { (String::new(), Ready::No) };
            let v = asked_by(&mut k, "1", "", &[("tab:songs", "true"), (&b.reserve_key(), "true")]);
            assert!(v.get("remote").unwrap().str_of("notice") == "Now singing: B — Band" && k.title == "B" && !k.choosing, "{over}");
            // the list stays open there for the songs after it, with the song below it
            assert!(shown(&v).contains(r#""to-now""#) && k.views["1"].tab == Tab::Songs, "{over}: {v:?}");
            assert!(shown(&asked_by(&mut k, "1", "", &[("to-now", "true")])).contains("Taking out the vocals"), "{over}");
        }
        // a song that rests behind the list is not ended by one, and goes on from the phone
        (k.chosen, k.choosing, k.after, k.begun) = (None, true, None, true);
        *lock(&k.shared.song) = (a.path.clone(), Ready::Yes(std::sync::Arc::new(crate::tests::sung_well().0)));
        let v = asked_by(&mut k, "1", "", &[("tab:songs", "true"), (&c.reserve_key(), "true")]);
        assert!(shown(&v).contains("number 1") && k.choosing);
        lock(&asked).2.clear();
        asked_by(&mut k, "1", &a.path, &[("play", "true")]);
        assert!(!k.choosing && lock(&asked).2 == ["play"]);
        k.get_ready();
        ready(&k);
        // the score on the phone names the next one, and the seconds until it begins
        asked_by(&mut k, "1", &a.path, &[("tab:now", "true"), ("finish", "true")]);
        let v = asked_by(&mut k, "1", &a.path, &[]);
        assert!(shown(&v).contains("Next song · 15") && shown(&v).contains(r#""text":"C — Band""#) && shown(&v).contains(r#""every":1"#), "{v:?}");
        asked_by(&mut k, "1", &a.path, &[("next", "true")]);
        assert_eq!((k.title.as_str(), k.queue.is_empty()), ("C", true));
    }
}
