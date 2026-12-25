//! Idle screen, an add-on for Universal Music Player: when a song plays and nobody uses the
//! player, a fireplace, or a picture or a video of the user's, fills its window, with a clock,
//! a timer, the song and its lyrics.
//!
//! The player says when nobody uses it (`idle_after`, `docs/components.md` there), draws what
//! `screen::picture` composes and puts itself back at any touch.  Opened by hand, from the
//! sidebar, the same screen stays and has its buttons and settings.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, Timelike};
use ump_addon::json::{obj, parse, Value};
use ump_addon::{Addon, Host, LOG_WARNING};

mod fire;
mod lyrics;
mod screen;
mod settings;
mod text;
mod timer;

use screen::View;
use settings::{step, Behind, Settings, Widget, AFTER, TIMES, WIDGETS};
use text::{text, T};
use timer::{Alarm, Timer};

/// The screen appears out of black in so many seconds.
const FADE: f64 = 1.6;
/// The buttons go when the pointer has rested for so many seconds.
const BUTTONS: f64 = 3.0;
/// How long the screen counts as seen after a picture that was due.
const SEEN: f64 = 3.0;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Idle {
    host: Host,
    ja: bool,
    settings: Settings,
    /// since when the screen is there
    shown: Option<Instant>,
    /// until when what it says is seen
    seen: Arc<Mutex<Option<Instant>>>,
    /// the part that sets it up is open
    panel: bool,
    /// the window fills the display, as the player said with the last picture
    full: bool,
    /// the song whose lyrics these are
    song: String,
    lines: Vec<(f64, String)>,
    timer: Timer,
    alarm: Option<Alarm>,
    /// the player may be called
    gate: Arc<Mutex<bool>>,
    /// the fireplace lies in the cache folder
    lit: bool,
    /// its file could not be written: said once
    no_fire: bool,
}

impl Idle {
    pub fn new(host: Host) -> Idle {
        Idle {
            host,
            ja: false,
            settings: Settings::default(),
            shown: None,
            seen: Arc::default(),
            panel: false,
            full: false,
            song: String::new(),
            lines: vec![],
            timer: Timer::Ready,
            alarm: None,
            gate: Arc::new(Mutex::new(true)),
            lit: false,
            no_fire: false,
        }
    }

    fn ask(&self, call: &str, mut more: Vec<(&str, Value)>) -> Option<Value> {
        more.insert(0, ("call", call.into()));
        parse(&self.host.call(&obj(more).to_string())?)
    }

    /// The player is told how long to wait for a touch.
    fn wait(&self) {
        self.ask("idle_after", vec![("seconds", (self.settings.after as f64 * 60.0).into())]);
    }

    fn save(&self) {
        self.ask("save_settings", vec![("settings", self.settings.json())]);
    }

    fn whole(&self) -> Duration {
        Duration::from_secs(self.settings.timer as u64 * 60)
    }

    /// The timer was started, paused or set anew: its message at the end, when nobody sees it.
    fn set_alarm(&mut self) {
        self.alarm = None;
        let Timer::Running { end } = self.timer else { return };
        let (host, seen, ja) = (self.host, self.seen.clone(), self.ja);
        let ring = move || {
            if lock(&seen).is_none_or(|until| until < Instant::now()) {
                host.call(&obj(vec![("call", "notify".into()), ("text", text(ja, T::TimeIsUp).into())]).to_string());
            }
        };
        self.alarm = Alarm::at(end, self.gate.clone(), ring);
    }

    /// What lies behind everything else.
    fn background(&mut self) -> Value {
        let file = match self.settings.behind {
            Behind::Cover => None,
            Behind::Own if !self.settings.file.is_empty() => Some(self.settings.file.clone()),
            _ => match fire::file() {
                Ok(path) => {
                    self.lit = true;
                    Some(path.to_string_lossy().into_owned())
                }
                Err(e) => {
                    if !std::mem::replace(&mut self.no_fire, true) {
                        self.host.log(LOG_WARNING, &format!("The fireplace could not be put into the cache folder: {e}"));
                    }
                    None
                }
            },
        };
        let mut v = vec![("dim", (self.settings.dark / 100.0).into())];
        v.extend(file.map(|f| ("file", f.into())));
        obj(v)
    }

    /// One picture of the screen, `m` being the player's message.
    fn frame(&mut self, m: &Value, now: Instant, clock: DateTime<Local>) -> Value {
        let number = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let yes = |k: &str| m.get(k).and_then(Value::as_bool) == Some(true);
        let first = self.shown.is_none();
        let since = *self.shown.get_or_insert(now);
        if first && self.settings.fill && yes("in_front") {
            self.ask("full_screen", vec![("on", true.into())]);
        }
        let song = m.get("song").filter(|s| !s.str_of("path").is_empty());
        let path = song.map_or("", |s| s.str_of("path"));
        if path != self.song {
            self.song = path.to_string();
            let data = if path.is_empty() { None } else { self.ask("song_data", vec![("path", path.into())]) };
            self.lines = data.map(|d| lyrics::read(d.str_of("lyrics"))).unwrap_or_default();
        }
        self.timer.tick(now);
        let untouched = number("untouched");
        let playing = m.str_of("state") == "playing";
        let by_hand = !yes("by_idle");
        let buttons = by_hand && untouched < BUTTONS;
        let age = now.duration_since(since).as_secs_f64();
        let (line, next, until) = lyrics::now(&self.lines, number("position"));
        let left = self.timer.left(self.whole(), now);
        let view = View {
            w: number("width").max(200.0),
            h: number("height").max(150.0),
            ja: self.ja,
            settings: &self.settings,
            time: format!("{}:{:02}", clock.hour(), clock.minute()),
            date: text::date(self.ja, clock.weekday().num_days_from_monday() as usize, clock.day(), clock.month()),
            song: song.map(|s| (path.to_string(), s.str_of("title").to_string(), s.str_of("artist").to_string())),
            playing,
            lyrics: (line.to_string(), next.to_string()),
            timer: self.timer,
            left: (timer::clock(left), left.as_secs_f64() / self.whole().as_secs_f64()),
            buttons,
            panel: by_hand && self.panel,
            full_screen: yes("full_screen"),
            black: 1.0 - age / FADE,
        };
        let shapes = screen::picture(&view);
        // the next picture is due when something on this one changes
        let shows = |w: Widget| self.settings.place(w).is_some();
        let mut every: f64 = 20.0;
        if shows(Widget::Clock) {
            every = every.min(60.0 - clock.second() as f64 + 0.05);
        }
        if let Timer::Running { .. } = self.timer {
            every = every.min(left.as_secs_f64().fract() + 0.02);
        }
        if let (true, true, Some(s)) = (shows(Widget::Lyrics), playing, until) {
            every = every.min(s.max(0.05));
        }
        if buttons {
            every = every.min(BUTTONS - untouched + 0.05);
        }
        if age < FADE {
            every = 0.0;
        }
        *lock(&self.seen) = Some(now + Duration::from_secs_f64(every + SEEN));
        obj(vec![(
            "stage",
            obj(vec![
                ("bar", false.into()),
                ("awake", true.into()),
                ("pointer", (buttons || (by_hand && self.panel)).into()),
                ("every", every.into()),
                ("background", self.background()),
                ("shapes", Value::Arr(shapes)),
            ]),
        )])
    }

    /// The screen is gone.
    fn closed(&mut self) {
        (self.shown, self.panel) = (None, false);
        *lock(&self.seen) = None;
        // (that it has ended was on the screen)
        if self.timer == Timer::Up {
            self.timer = Timer::Ready;
        }
    }

    /// What the user did on the screen.
    fn input(&mut self, m: &Value) -> Option<Value> {
        let key = m.str_of("key");
        let now = Instant::now();
        let before = self.settings.clone();
        let mut parts = key.split(':');
        match (parts.next()?, parts.next().unwrap_or(""), parts.next().unwrap_or("")) {
            ("close", ..) => return Some(obj(vec![("stage", false.into())])),
            ("play", ..) => drop(self.ask("play_pause", vec![])),
            (go @ ("previous" | "next"), ..) => drop(self.ask(go, vec![])),
            ("panel", ..) => self.panel = !self.panel,
            ("panel-close", ..) => self.panel = false,
            ("full", ..) => {
                // (a second press takes it back: the player says with each picture how it is)
                let on = !self.full;
                drop(self.ask("full_screen", vec![("on", on.into())]));
            }
            ("fire", ..) => self.settings.behind = Behind::Fire,
            ("own", ..) => self.settings.behind = Behind::Own,
            ("cover", ..) => self.settings.behind = Behind::Cover,
            ("file", ..) => {
                let file = m.str_of("value");
                if !file.is_empty() {
                    (self.settings.file, self.settings.behind) = (file.to_string(), Behind::Own);
                }
            }
            ("dark", ..) => {
                self.settings.dark = (m.get("value").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0) * 90.0).round();
                if m.get("moving").and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                self.save();
                return None;
            }
            ("place", name, at) => {
                let (widget, at) = (WIDGETS.into_iter().find(|w| w.key() == name)?, at.parse::<usize>().ok().filter(|a| *a < 9)?);
                let place = self.settings.place_mut(widget);
                *place = if *place == Some(at) { None } else { Some(at) };
            }
            ("timer", what @ ("less" | "more"), _) => {
                self.settings.timer = step(&TIMES, self.settings.timer, what == "more");
                self.timer = Timer::Ready;
                self.set_alarm();
            }
            ("timer", "reset", _) => {
                self.timer = Timer::Ready;
                self.set_alarm();
            }
            ("timer", ..) => {
                self.timer.press(self.whole(), now);
                self.set_alarm();
            }
            ("after", what, _) => {
                self.settings.after = step(&AFTER, self.settings.after, what == "more");
                self.wait();
            }
            ("fill", ..) => self.settings.fill = !self.settings.fill,
            _ => {}
        }
        if self.settings != before {
            self.save();
        }
        None
    }
}

impl Addon for Idle {
    fn info(&self) -> String {
        obj(vec![
            ("id", "ump.idle-screen".into()),
            ("name", "Idle screen".into()),
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("author", "Universal Music Player".into()),
            ("description", "When a song plays and nobody uses the player, a fireplace fills its window, or your own picture or video, with a clock, a timer, the song and its lyrics. Open its screen to set it up.".into()),
            ("homepage", "https://github.com/SU2H1/Universal-Music-Player-Addons".into()),
            ("settings", Settings::described()),
            ("stage", true.into()),
            ("icon", "flame".into()),
        ])
        .to_string()
    }

    fn handle(&mut self, message: &str) -> Option<String> {
        let m = parse(message)?;
        let answer = match m.str_of("type") {
            "start" => {
                self.ja = m.str_of("language") == "ja";
                self.settings = Settings::read(m.get("settings"));
                self.wait();
                None
            }
            "settings" => {
                let new = Settings::read(m.get("settings"));
                let (after, minutes) = (new.after != self.settings.after, new.timer != self.settings.timer);
                self.settings = new;
                if after {
                    self.wait();
                }
                if minutes {
                    self.timer = Timer::Ready;
                    self.set_alarm();
                }
                None
            }
            "idle" => Some(obj(vec![("stage", true.into())])),
            "stage" if m.str_of("event") == "closed" => {
                self.closed();
                None
            }
            "stage" => {
                self.full = m.get("full_screen").and_then(Value::as_bool) == Some(true);
                Some(self.frame(&m, Instant::now(), Local::now()))
            }
            "input" => self.input(&m),
            _ => None,
        };
        answer.map(|a| a.to_string())
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        // (the timer's thread does not call the player from here on)
        *lock(&self.gate) = false;
        self.alarm = None;
        if self.lit {
            fire::remove();
        }
    }
}

ump_addon::export_addon!(Idle::new);

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::{c_char, c_void, CStr, CString};
    use ump_addon::{UmpHost, API_VERSION};

    /// A player that keeps what it was asked and knows one song's lyrics.
    unsafe extern "C" fn call(ctx: *mut c_void, request: *const c_char) -> *mut c_char {
        let asked = &*(ctx as *const Mutex<Vec<String>>);
        let request = CStr::from_ptr(request).to_string_lossy().into_owned();
        let answer = if request.contains("song_data") { r#"{"lyrics": "[00:01.00]First line\n[00:05.00]Second line"}"# } else { r#"{"ok": true}"# };
        asked.lock().unwrap().push(request);
        CString::new(answer).unwrap().into_raw()
    }

    unsafe extern "C" fn free(_: *mut c_void, text: *mut c_char) {
        drop(CString::from_raw(text));
    }

    struct Stand {
        idle: Idle,
        asked: &'static Mutex<Vec<String>>,
    }

    impl Stand {
        fn new(settings: &str) -> Stand {
            let asked: &'static Mutex<Vec<String>> = Box::leak(Box::default());
            let ctx = asked as *const _ as *mut c_void;
            let host = Box::leak(Box::new(UmpHost { api_version: API_VERSION, ctx, call: Some(call), free_string: Some(free), log: None }));
            let mut idle = Idle::new(unsafe { Host::from_raw(host) });
            idle.handle(&format!(r#"{{"type": "start", "language": "en", "settings": {settings}}}"#));
            Stand { idle, asked }
        }

        fn asked(&self) -> Vec<String> {
            std::mem::take(&mut *self.asked.lock().unwrap())
        }

        fn says(&mut self, message: &str) -> Value {
            self.idle.handle(message).and_then(|a| parse(&a)).unwrap_or(Value::Null)
        }

        /// A picture `more` says more about, after the fade.
        fn picture(&mut self, more: &str) -> Value {
            if let Some(s) = &mut self.idle.shown {
                *s = Instant::now() - Duration::from_secs(9);
            }
            let song = r#"{"path": "/m/a.flac", "title": "A song", "artist": "Somebody"}"#;
            let v = self.says(&format!(r#"{{"type": "stage", "event": "frame", "width": 1280, "height": 720, "song": {song}, "state": "playing", {more}}}"#));
            v.get("stage").unwrap().clone()
        }
    }

    fn words(stage: &Value) -> Vec<String> {
        stage.get("shapes").unwrap().as_array().iter().filter(|s| s.str_of("kind") == "text").map(|s| s.str_of("text").to_string()).collect()
    }

    fn keys(stage: &Value) -> Vec<String> {
        let mut out = vec![];
        for s in stage.get("shapes").unwrap().as_array() {
            out.extend(s.get("shapes").map(|v| v.as_array()).unwrap_or(&[]).iter().chain([s]).map(|s| s.str_of("key").to_string()).filter(|k| !k.is_empty()));
        }
        out
    }

    const IDLE: &str = r#""position": 6, "by_idle": true, "untouched": 200, "in_front": true"#;
    const HAND: &str = r#""position": 6, "by_idle": false, "untouched": 0.5, "in_front": true"#;

    #[test]
    fn it_comes_by_itself_with_the_fireplace_and_nothing_to_press() {
        std::env::set_var(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_CACHE_HOME" }, std::env::temp_dir().join("ump-idle-screen-test"));
        let mut p = Stand::new("{}");
        assert_eq!(p.asked(), [r#"{"call":"idle_after","seconds":180}"#]);
        assert_eq!(p.says(r#"{"type": "idle", "seconds": 180}"#).get("stage").and_then(Value::as_bool), Some(true));
        // out of black
        let first = p.picture(IDLE);
        assert_eq!(first.get("every").and_then(Value::as_f64), Some(0.0));
        assert!(!p.asked().iter().any(|a| a.contains("full_screen")), "only when it was asked for");
        let s = p.picture(IDLE);
        assert_eq!((s.get("bar").unwrap().as_bool(), s.get("awake").unwrap().as_bool(), s.get("pointer").unwrap().as_bool()), (Some(false), Some(true), Some(false)));
        let video = s.get("background").unwrap().str_of("file").to_string();
        assert!(std::path::Path::new(&video).is_file(), "{video}");
        assert!(keys(&s).is_empty());
        let w = words(&s);
        assert!(w.contains(&"A song".to_string()) && w.contains(&"Somebody".to_string()) && w.iter().any(|w| w.contains(':')), "{w:?}");
        assert!(!w.iter().any(|w| w == "Second line" || w == "25:00"));
        // the clock is right again when the minute is over, and not sooner
        assert!((0.0..=60.1).contains(&s.get("every").and_then(Value::as_f64).unwrap()));
        drop(p);
        assert!(!std::path::Path::new(&video).exists(), "taken away with the add-on");
    }

    #[test]
    fn it_is_set_up_on_its_own_screen() {
        let mut p = Stand::new(r#"{"background": "The song's cover", "fill": true, "after": 0}"#);
        assert_eq!(p.asked(), [r#"{"call":"idle_after","seconds":0}"#]);
        let s = p.picture(HAND);
        assert!(s.get("background").unwrap().get("file").is_none());
        assert_eq!(keys(&s), ["previous", "play", "next", "panel", "full", "close"]);
        assert!(p.asked().iter().any(|a| a == r#"{"call":"full_screen","on":true}"#));
        // the pointer rests: nothing but the picture
        assert!(keys(&p.picture(r#""position": 6, "untouched": 3.5"#)).is_empty());
        p.says(r#"{"type": "input", "key": "panel", "value": true}"#);
        let s = p.picture(HAND);
        let all = keys(&s);
        let mut once = all.clone();
        once.sort();
        once.dedup();
        assert_eq!(all.len(), once.len(), "every key stands once");
        for key in ["fire", "file", "cover", "dark", "place:lyrics:4", "after:more", "fill", "set-up"] {
            assert!(all.iter().any(|k| k == key), "{key}");
        }
        // lyrics in the middle, the clock away, a video of the user's
        p.asked();
        p.says(r#"{"type": "input", "key": "place:lyrics:4", "value": true}"#);
        p.says(r#"{"type": "input", "key": "place:clock:2", "value": true}"#);
        p.says(r#"{"type": "input", "key": "file", "value": "/v/sea.mp4"}"#);
        p.says(r#"{"type": "input", "key": "dark", "value": 0.5, "moving": true}"#);
        assert_eq!(p.asked().len(), 3, "a slider still held is not saved");
        p.says(r#"{"type": "input", "key": "dark", "value": 0.5, "moving": false}"#);
        let saved = p.asked().pop().unwrap();
        assert!(saved.contains("save_settings") && saved.contains(r#""file":"/v/sea.mp4""#) && saved.contains(r#""darkness":45"#), "{saved}");
        let s = p.picture(HAND);
        assert_eq!(s.get("background").unwrap().str_of("file"), "/v/sea.mp4");
        assert!(words(&s).contains(&"Second line".to_string()));
        assert_eq!(p.idle.settings.place(Widget::Clock), None);
        // it comes after a minute from now on
        p.says(r#"{"type": "input", "key": "after:more", "value": true}"#);
        assert!(p.asked().contains(&r#"{"call":"idle_after","seconds":60}"#.to_string()));
        assert_eq!(p.says(r#"{"type": "input", "key": "close", "value": true}"#).get("stage").and_then(Value::as_bool), Some(false));
    }

    #[test]
    fn the_timer_runs_on_without_the_screen_and_then_says_so() {
        let mut p = Stand::new(r#"{"background": "The song's cover", "timer": "Top", "minutes": 25}"#);
        assert!(words(&p.picture(HAND)).contains(&"25:00".to_string()));
        p.says(r#"{"type": "input", "key": "timer", "value": true}"#);
        let s = p.picture(IDLE);
        assert!(s.get("every").and_then(Value::as_f64).unwrap() < 1.1, "a second at a time");
        // seen: the screen says it itself
        let end = |p: &mut Stand| {
            p.idle.timer = Timer::Running { end: Instant::now() + Duration::from_millis(80) };
            p.idle.set_alarm();
            p.asked();
            std::thread::sleep(Duration::from_millis(600));
        };
        end(&mut p);
        assert!(p.asked().is_empty());
        assert!(words(&p.picture(IDLE)).contains(&"Time is up".to_string()));
        p.says(r#"{"type": "stage", "event": "closed"}"#);
        assert_eq!(p.idle.timer, Timer::Ready);
        // not seen: a message does
        end(&mut p);
        assert_eq!(p.asked(), [r#"{"call":"notify","text":"The timer has ended."}"#]);
    }

    #[test]
    fn the_players_list_has_all_of_it() {
        let info = parse(&Idle::new(unsafe { Host::from_raw(std::ptr::null()) }).info()).unwrap();
        assert_eq!((info.str_of("id"), info.str_of("version"), info.get("stage").unwrap().as_bool()), ("ump.idle-screen", env!("CARGO_PKG_VERSION"), Some(true)));
    }
}
