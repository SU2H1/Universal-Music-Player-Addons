//! Karaoke for Universal Music Player: any song of the library without its singer, its synced
//! lyrics large with readings, and a score for the singing at the microphone.
//!
//! * `wave`, `net`, `separate`: the song's sound and the network that finds the voice in it;
//! * `pitch`, `melody`: the notes to sing, read from that voice; `readings`, `words`: the lyrics
//!   with furigana and a time for each piece;
//! * `sound`: what is heard; `mic`, `score`: what is sung, and how well;
//! * `screen`, `text`: what is shown; this file ties them to the player (`Karaoke`).
//!
//! A song is prepared in a thread of its own when the screen opens with it (about five
//! seconds for each minute of music on four cores; the music waits); nothing is kept on the disk.

pub mod melody;
pub mod mic;
pub mod net;
pub mod pitch;
pub mod readings;
pub mod score;
pub mod screen;
pub mod separate;
pub mod sound;
pub mod text;
pub mod wave;
pub mod words;

/// The licences of the works inside the file, which every copy must hold.
#[used]
static NOTICES: &str = include_str!("../NOTICES.txt");

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use ump_addon::json::{obj, parse, Value};
use ump_addon::{export_addon, Addon, Host, LOG_WARNING};

use melody::Melody;
use mic::{Clock, Mic, Trouble};
use net::Net;
use readings::Dictionary;
use score::{Judged, Sung};
use screen::Paint;
use separate::Mask;
use sound::{Sound, Wish};
use text::{text, T};
use words::Line;

#[cfg(karaoke_data)]
static MODEL: &[u8] = include_bytes!("../data/model.bin");
#[cfg(karaoke_data)]
static READINGS: &[u8] = include_bytes!("../data/readings.bin");
#[cfg(not(karaoke_data))]
static MODEL: &[u8] = &[];
#[cfg(not(karaoke_data))]
static READINGS: &[u8] = &[];

const KEYS: i32 = 6;

fn network() -> Option<&'static Net> {
    static NET: OnceLock<Option<Net>> = OnceLock::new();
    NET.get_or_init(|| Net::read(MODEL)).as_ref()
}

fn dictionary() -> Option<&'static Dictionary> {
    static D: OnceLock<Option<Dictionary>> = OnceLock::new();
    D.get_or_init(|| Dictionary::read(READINGS)).as_ref()
}

/// A lock that a panic elsewhere cannot close.
fn lock<X>(m: &Mutex<X>) -> MutexGuard<'_, X> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A song ready to be sung.
pub struct Song {
    pub mask: Mask,
    pub melody: Melody,
    pub lines: Vec<Line>,
    pub pages: Vec<(f64, f64)>,
}

/// Prepares a song: `lyrics` is its .lrc text ("": none).
pub fn prepare(ffmpeg: &str, path: &str, lyrics: &str, stop: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Song, T> {
    let net = network().ok_or(T::NoData)?;
    let x = wave::decode(ffmpeg, path, stop).map_err(|_| T::Failed)?;
    let length = x.len() as f64 / 2.0 / wave::RATE as f64;
    if length > wave::LONGEST_S {
        return Err(T::TooLong);
    }
    progress(0.1);
    let parts = separate::separate(net, &x, stop, &|p| progress(0.1 + 0.75 * p)).ok_or(T::Failed)?;
    drop(x);
    let line = pitch::track(&parts.voice, separate::VOICE_RATE);
    let flux = melody::flux(&parts.voice);
    progress(0.93);
    // the words first: with them only what is sung in a line is a note to sing (not the
    // choirs and shouts between the lines)
    let all = melody::read(&line, &flux, separate::VOICE_RATE, |_| true);
    let lines = words::lines(lyrics, dictionary(), &all, length);
    let melody = if lines.is_empty() {
        all
    } else {
        melody::read(&line, &flux, separate::VOICE_RATE, |at| {
            let i = lines.partition_point(|l| l.start - 0.15 <= at);
            i > 0 && at < lines[i - 1].end + 0.3
        })
    };
    let pages = screen::pages(&melody, &lines);
    Ok(Song { mask: parts.mask, melody, lines, pages })
}

enum Ready {
    No,
    /// being prepared (0 to 1)
    Soon(f32),
    Yes(Arc<Song>),
    Not(T),
}

/// What the player's thread, the sound, the microphone and the preparing share.
struct Shared {
    /// the song on the screen and whether it can be sung
    song: Mutex<(String, Ready)>,
    clock: Mutex<Clock>,
    sung: Mutex<Vec<Sung>>,
    /// the singer's loudness (0 to 1, f32 bits) and the key
    level: AtomicU32,
    key: AtomicI32,
    /// the rate of the sound that plays
    rate: AtomicU32,
}

struct Settings {
    vocals: f32,
    microphone: String,
    myself: f32,
    background: String,
}

impl Settings {
    fn read(v: Option<&Value>) -> Settings {
        let number = |k: &str, d: f64| v.and_then(|v| v.get(k)).and_then(Value::as_f64).unwrap_or(d).clamp(0.0, 100.0) as f32;
        let words = |k: &str| v.map(|v| v.str_of(k).trim().to_string()).unwrap_or_default();
        Settings { vocals: number("vocals", 0.0), microphone: words("microphone"), myself: number("myself", 0.0), background: words("background") }
    }

    fn json(&self) -> Value {
        obj(vec![
            ("vocals", (self.vocals as f64).into()),
            ("microphone", self.microphone.clone().into()),
            ("myself", (self.myself as f64).into()),
            ("background", self.background.clone().into()),
        ])
    }
}

pub struct Karaoke {
    host: Host,
    ja: bool,
    shared: Arc<Shared>,
    settings: Settings,
    /// the screen is open
    open: bool,
    /// a song is on the screen: the microphone is heard and the sound goes through here
    on: bool,
    /// a song's menu asked for the screen
    asked: bool,
    /// the list of songs is on the screen
    choosing: bool,
    /// the music rests while another song is chosen
    resting: bool,
    /// the song chosen here, until the player plays it
    chosen: Option<String>,
    /// the player's own songs follow (not one song chosen here)
    follow: bool,
    /// the player has a song that could be sung
    current: bool,
    title: String,
    artist: String,
    /// stops the preparing of a song that is no longer asked for
    stop: Arc<AtomicBool>,
    /// the song was told to begin (once it is ready)
    begun: bool,
    /// the song was over when it was told to begin: until it plays, what the player tells is
    /// about its end
    anew: bool,
    /// the result is on the screen
    finished: bool,
    mic: Option<Mic>,
    mics: Vec<String>,
    late: f64,
    judged: Judged,
    judged_at: Option<Instant>,
    delay_at: Instant,
    sound: Option<Sound>,
    /// the song and second the sound's next block should begin at
    follows: (String, f64),
}

impl Karaoke {
    pub fn new(host: Host) -> Karaoke {
        let shared = Shared {
            song: Mutex::new((String::new(), Ready::No)),
            clock: Mutex::default(),
            sung: Mutex::default(),
            level: AtomicU32::new(0f32.to_bits()),
            key: AtomicI32::new(0),
            rate: AtomicU32::new(0),
        };
        Karaoke {
            host,
            ja: false,
            shared: Arc::new(shared),
            settings: Settings::read(None),
            open: false,
            on: false,
            asked: false,
            choosing: false,
            resting: false,
            chosen: None,
            follow: false,
            current: false,
            title: String::new(),
            artist: String::new(),
            stop: Arc::default(),
            begun: false,
            anew: false,
            finished: false,
            mic: None,
            mics: vec![],
            late: 0.0,
            judged: Judged::default(),
            judged_at: None,
            delay_at: Instant::now(),
            sound: None,
            follows: (String::new(), 0.0),
        }
    }

    fn t(&self, t: T) -> &'static str {
        text(self.ja, t)
    }

    fn ask(&self, call: &str, more: Vec<(&str, Value)>) -> Option<Value> {
        let mut v = vec![("call", Value::from(call))];
        v.extend(more);
        parse(&self.host.call(&obj(v).to_string())?)
    }

    fn save(&self) {
        self.ask("save_settings", vec![("settings", self.settings.json())]);
    }

    /// The song from its beginning (or the sound again from where it is).
    fn begin(&mut self, path: &str) {
        lock(&self.shared.sung).clear();
        self.judged = Judged::default();
        self.judged_at = None;
        self.finished = false;
        self.begun = true;
        self.anew = true;
        self.ask("play_song", vec![("path", path.into()), ("position", 0.0.into())]);
    }

    fn listen(&mut self) {
        let shared = self.shared.clone();
        self.mic = Some(Mic::open(&self.settings.microphone, self.settings.myself / 100.0, move |when, h| {
            let Some(at) = lock(&shared.clock).song(when) else { return };
            let key = shared.key.load(Ordering::Relaxed) as f32;
            hear(&mut lock(&shared.sung), Sung { at, pitch: h.pitch.map(|p| p - key), level: h.level });
        }));
    }

    /// The microphone and the sound: only while a song is on the screen.
    fn perform(&mut self, on: bool) {
        if self.on == on {
            return;
        }
        self.on = on;
        if on {
            self.mics = mic::names();
            self.listen();
        } else {
            self.mic = None;
            self.sound = None;
            lock(&self.shared.clock).runs = false;
        }
        self.ask("sound_active", vec![("active", on.into())]);
    }

    /// The user chose a song of the list: it is prepared, then played from its beginning.
    fn choose(&mut self, song: &Value) {
        let path = song.str_of("path").to_string();
        if path.is_empty() {
            return;
        }
        (self.choosing, self.follow) = (false, false);
        let ready = {
            let s = lock(&self.shared.song);
            s.0 == path && matches!(s.1, Ready::Yes(_))
        };
        if ready {
            self.begin(&path);
        } else {
            self.take(song);
        }
        self.chosen = Some(path);
    }

    /// A new song on the screen: it is prepared while the music waits.
    fn take(&mut self, song: &Value) {
        self.perform(true);
        let path = song.str_of("path").to_string();
        self.title = song.str_of("title").to_string();
        self.artist = song.str_of("artist").to_string();
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.begun = false;
        self.finished = false;
        self.shared.key.store(0, Ordering::Relaxed);
        lock(&self.shared.sung).clear();
        self.judged = Judged::default();
        *lock(&self.shared.song) = (path.clone(), Ready::Soon(0.0));
        let data = self.ask("song_data", vec![("path", path.as_str().into())]).unwrap_or(Value::Null);
        let (ffmpeg, lyrics) = (data.str_of("ffmpeg").to_string(), data.str_of("lyrics").to_string());
        let (shared, stop, host) = (self.shared.clone(), self.stop.clone(), self.host);
        let started = std::thread::Builder::new().name("karaoke-prepare".into()).spawn(move || {
            let tell = |r: Ready| {
                let mut s = lock(&shared.song);
                if s.0 == path && !stop.load(Ordering::Relaxed) {
                    s.1 = r;
                }
            };
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(&ffmpeg, &path, &lyrics, &stop, &|p| tell(Ready::Soon(p)))));
            match made.unwrap_or(Err(T::Failed)) {
                Ok(song) => tell(Ready::Yes(Arc::new(song))),
                Err(why) => {
                    if !stop.load(Ordering::Relaxed) {
                        host.log(LOG_WARNING, text(false, why));
                    }
                    tell(Ready::Not(why));
                }
            }
        });
        if started.is_err() {
            lock(&self.shared.song).1 = Ready::Not(T::Failed);
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.stop.store(true, Ordering::Relaxed);
        self.perform(false);
        (self.choosing, self.resting, self.chosen) = (false, false, None);
        *lock(&self.shared.song) = (String::new(), Ready::No);
        lock(&self.shared.sung).clear();
    }

    /// The screen as it is now: the player asks for each picture.
    fn stage(&mut self, m: &Value) -> Value {
        if m.str_of("event") == "closed" {
            if self.open {
                self.close();
            }
            return Value::Null;
        }
        if !self.open {
            self.open = true;
            // (opened by itself, it begins with the list of songs)
            self.choosing = !std::mem::take(&mut self.asked);
        }
        let (w, h) = (m.get("width").and_then(Value::as_f64).unwrap_or(1280.0), m.get("height").and_then(Value::as_f64).unwrap_or(720.0));
        let sounds = m.str_of("state") == "playing";
        let mut playing = sounds;
        let mut ended = m.get("ended").and_then(Value::as_bool).unwrap_or(false);
        let mut position = m.get("position").and_then(Value::as_f64).unwrap_or(0.0);
        let song = m.get("song").filter(|s| !s.str_of("path").is_empty());
        let heard = song.map(|s| s.str_of("path").to_string()).unwrap_or_default();
        self.current = song.is_some();
        if self.chosen.as_ref() == Some(&heard) {
            self.chosen = None;
        }
        if self.choosing {
            let own = lock(&self.shared.song).0.clone();
            let back = !own.is_empty() && self.resting && playing && heard == own;
            self.resting |= !playing;
            if !back {
                lock(&self.shared.clock).runs = false;
                return self.list(own.is_empty());
            }
            // (the bar's Play goes back to the song)
            self.choosing = false;
        }
        if self.chosen.is_some() {
            // what the player tells is about the song before
            (playing, ended, position) = (false, false, 0.0);
        } else if let Some(song) = song {
            if heard != lock(&self.shared.song).0 {
                self.take(song);
            }
        }
        // (sung again: the player has not begun yet, and the end of the song is not a new score)
        self.anew &= ended;
        if self.anew {
            (playing, position) = (false, 0.0);
        }
        // what is heard left the transforms a window later than it went in
        let rate = self.shared.rate.load(Ordering::Relaxed);
        let now = position - if rate > 0 { sound::late(rate) } else { 0.0 };
        let mut p = Paint::new(w, h, self.ja);
        enum Is {
            Empty,
            Soon(f32),
            Ready(Arc<Song>),
            Not(T),
        }
        let (path, is) = {
            let s = lock(&self.shared.song);
            let is = match &s.1 {
                Ready::No => Is::Empty,
                Ready::Soon(share) => Is::Soon(*share),
                Ready::Yes(song) => Is::Ready(song.clone()),
                Ready::Not(why) => Is::Not(*why),
            };
            (s.0.clone(), is)
        };
        let singing = matches!(is, Is::Ready(_)) && self.begun && playing && !self.finished;
        *lock(&self.shared.clock) = Clock { at: now, when: Instant::now(), runs: singing };
        match is {
            Is::Empty => p.message(h * 0.5, self.t(T::Choose)),
            Is::Not(why) => p.message(h * 0.5, self.t(why)),
            Is::Soon(share) => {
                if sounds {
                    self.ask("pause", vec![]);
                }
                p.preparing(share, &self.title, &self.artist);
            }
            Is::Ready(song) => {
                if !self.begun {
                    self.begin(&path);
                }
                let ended = ended && !self.anew;
                self.judge(&song, now, ended);
                if ended && !self.finished && !song.melody.notes.is_empty() {
                    self.finished = true;
                }
                if self.finished {
                    p.result(&self.judged, &self.title, &self.artist);
                    if self.judged.total <= 0.0 {
                        p.message(h * 0.549, self.t(T::NotHeard));
                    }
                } else {
                    self.sing(&mut p, &song, now, h);
                }
            }
        }
        let file = match self.settings.background.as_str() {
            "" => Value::Null,
            f => f.into(),
        };
        let stage = obj(vec![
            ("hold", true.into()),
            ("background", obj(vec![("file", file), ("dim", if self.finished { 0.5 } else { 0.3 }.into())])),
            ("shapes", Value::Arr(p.shapes)),
            ("controls", self.controls()),
        ]);
        obj(vec![("stage", stage)])
    }

    /// The player's list of songs, to choose the one to sing (`alone`: no song is on the screen
    /// yet, so the music that may play goes on until one is chosen).
    fn list(&self, alone: bool) -> Value {
        let button = |key: &str, title: T| obj(vec![("key", key.into()), ("title", self.t(title).into())]);
        let buttons = match alone {
            false => vec![button("back", T::Back)],
            true if self.current => vec![button("current", T::Current)],
            true => vec![],
        };
        let controls = if buttons.is_empty() { vec![] } else { vec![obj(vec![("kind", "buttons".into()), ("buttons", Value::Arr(buttons))])] };
        let file = Some(self.settings.background.as_str()).filter(|f| !f.is_empty()).map_or(Value::Null, Value::from);
        let stage = obj(vec![
            ("hold", (!alone).into()),
            ("background", obj(vec![("file", file), ("dim", 0.5.into())])),
            ("shapes", Value::Arr(vec![])),
            ("songs", obj(vec![("key", "song".into()), ("title", self.t(T::Choose).into())])),
            ("controls", Value::Arr(controls)),
        ]);
        obj(vec![("stage", stage)])
    }

    fn sing(&self, p: &mut Paint, song: &Song, now: f64, h: f64) {
        let notes = &song.melody.notes;
        if let Some(page) = screen::page(&song.pages, now) {
            p.bar(&song.melody, page, &self.judged, &lock(&self.shared.sung), self.late, now);
            p.counts(&self.judged, notes, now);
        }
        let trouble = self.mic.as_ref().map_or(Trouble::Failed, Mic::trouble);
        let hint = match trouble {
            _ if notes.is_empty() => Some(T::NoNotes),
            Trouble::Missing => Some(T::NoMic),
            Trouble::Refused => Some(T::MicRefused),
            Trouble::Failed => Some(T::MicFailed),
            Trouble::None => None,
        };
        if let Some(t) = hint {
            p.message(h * 0.46, self.t(t));
        }
        let first = song.lines.first().map_or(f64::MAX, |l| l.start);
        if song.lines.is_empty() {
            p.message(h * 0.7, self.t(T::NoLyrics));
        } else if now < first - 5.0 {
            p.title(&self.title, &self.artist);
        }
        p.lyrics(&song.lines, now);
    }

    /// Judges what was sung so far, four times a second (`all`: the song is over).
    fn judge(&mut self, song: &Song, now: f64, all: bool) {
        if self.finished || !all && self.judged_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return;
        }
        self.judged_at = Some(Instant::now());
        let sung = lock(&self.shared.sung);
        if all || self.delay_at.elapsed() > Duration::from_secs(5) {
            self.delay_at = Instant::now();
            if let Some(d) = score::delay(&song.melody, &sung) {
                self.late = d;
            }
        }
        self.judged = score::judge(&song.melody, &sung, self.late, if all { f64::MAX } else { now });
    }

    fn controls(&self) -> Value {
        let button = |key: &str, title: &str, on: bool| obj(vec![("key", key.into()), ("title", title.into()), ("on", on.into())]);
        let buttons = |b: Vec<Value>| obj(vec![("kind", "buttons".into()), ("buttons", Value::Arr(b))]);
        let number = |key: &str, label: &str, value: f32| {
            obj(vec![
                ("kind", "number".into()),
                ("key", key.into()),
                ("label", label.into()),
                ("value", (value as f64).into()),
                ("min", 0.0.into()),
                ("max", 100.0.into()),
                ("unit", "%".into()),
            ])
        };
        if self.finished {
            let mut b = vec![button("again", self.t(T::Again), true), button("choose", self.t(T::Another), true)];
            if self.follow {
                b.push(button("next", self.t(T::Next), true));
            }
            return Value::Arr(vec![buttons(b)]);
        }
        let key = self.shared.key.load(Ordering::Relaxed);
        let shown = if key == 0 { "0".to_string() } else { format!("{key:+}") };
        let system = self.t(T::SystemMic);
        let mut mics = vec![Value::from(system)];
        mics.extend(self.mics.iter().map(|m| m.as_str().into()));
        let mic = &self.settings.microphone;
        if !mic.is_empty() && !self.mics.contains(mic) {
            mics.push(mic.as_str().into());
        }
        let chosen = if mic.is_empty() { system } else { mic };
        Value::Arr(vec![
            number("vocals", self.t(T::Vocals), self.settings.vocals),
            buttons(vec![button("down", self.t(T::KeyDown), key > -KEYS), button("keep", &shown, key != 0), button("up", self.t(T::KeyUp), key < KEYS)]),
            obj(vec![("kind", "choice".into()), ("key", "microphone".into()), ("label", self.t(T::Microphone).into()), ("value", chosen.into()), ("choices", Value::Arr(mics))]),
            number("myself", self.t(T::Myself), self.settings.myself),
            obj(vec![
                ("kind", "file".into()),
                ("key", "background".into()),
                ("label", self.t(T::Background).into()),
                ("value", self.settings.background.as_str().into()),
                ("choose", self.t(T::ChooseFile).into()),
                ("none", self.t(T::Cover).into()),
                ("types", Value::Arr(["jpg", "jpeg", "png", "webp", "gif", "mp4", "mkv", "mov", "webm", "avi", "m4v"].map(Value::from).to_vec())),
            ]),
            buttons(vec![button("choose", self.t(T::Another), true), button("again", self.t(T::Again), self.begun), button("finish", self.t(T::Finish), self.begun)]),
        ])
    }

    fn input(&mut self, m: &Value) {
        let value = m.get("value");
        let number = value.and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 100.0) as f32;
        let words = value.and_then(Value::as_str).unwrap_or("").to_string();
        let path = lock(&self.shared.song).0.clone();
        let key = self.shared.key.load(Ordering::Relaxed);
        let turn = |to: i32| {
            self.shared.key.store(to.clamp(-KEYS, KEYS), Ordering::Relaxed);
            self.ask("restart_sound", vec![]);
        };
        match m.str_of("key") {
            "vocals" => {
                self.settings.vocals = number;
                self.apply();
                self.ask("restart_sound", vec![]);
                self.save();
            }
            "down" => turn(key - 1),
            "up" => turn(key + 1),
            "keep" => turn(0),
            "microphone" => {
                self.settings.microphone = if words == self.t(T::SystemMic) { String::new() } else { words };
                self.late = 0.0;
                self.mic = None;
                self.listen();
                self.save();
            }
            "myself" => {
                self.settings.myself = number;
                self.apply();
                self.save();
            }
            "background" => {
                self.settings.background = words;
                self.save();
            }
            "song" => {
                if let Some(song) = value {
                    self.choose(song);
                }
            }
            "current" => (self.choosing, self.follow) = (false, true),
            "choose" => {
                (self.choosing, self.resting) = (true, false);
                self.ask("pause", vec![]);
            }
            "back" => {
                self.choosing = false;
                if self.begun && !self.finished {
                    self.ask("play", vec![]);
                }
            }
            "again" if !path.is_empty() => self.begin(&path),
            "next" => {
                self.finished = false;
                self.ask("next", vec![]);
            }
            "finish" => {
                let song = match &lock(&self.shared.song).1 {
                    Ready::Yes(s) => Some(s.clone()),
                    _ => None,
                };
                if let Some(song) = song.filter(|s| !s.melody.notes.is_empty()) {
                    self.ask("pause", vec![]);
                    let at = lock(&self.shared.clock).at;
                    self.judged_at = None;
                    self.judge(&song, at, false);
                    self.finished = true;
                }
            }
            _ => {}
        }
    }

    fn apply(&self) {
        self.shared.level.store((self.settings.vocals / 100.0).to_bits(), Ordering::Relaxed);
        if let Some(m) = &self.mic {
            m.hear_myself(self.settings.myself / 100.0);
        }
    }
}

/// Adds a moment to the line: going back in the song forgets what was sung after it.
fn hear(sung: &mut Vec<Sung>, s: Sung) {
    while sung.last().is_some_and(|l| l.at >= s.at) {
        sung.pop();
    }
    sung.push(s);
}

impl Addon for Karaoke {
    fn info(&self) -> String {
        let setting = |key: &str, label: T, kind: &str, help: T| {
            let mut v = vec![("key", key.into()), ("label", text(false, label).into()), ("kind", kind.into()), ("help", text(false, help).into())];
            if kind == "number" {
                v.extend([("default", 0.0.into()), ("min", 0.0.into()), ("max", 100.0.into())]);
            }
            obj(v)
        };
        obj(vec![
            ("id", "ump.karaoke".into()),
            ("name", "Karaoke".into()),
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("author", "Universal Music Player".into()),
            ("description", text(false, T::About).into()),
            ("homepage", "https://github.com/SU2H1/Universal-Music-Player-Addons".into()),
            ("commands", Value::Arr(vec![obj(vec![("id", "sing".into()), ("title", text(false, T::Sing).into())])])),
            (
                "settings",
                Value::Arr(vec![
                    setting("vocals", T::Vocals, "number", T::VocalsHelp),
                    setting("microphone", T::Microphone, "text", T::MicrophoneHelp),
                    setting("myself", T::Myself, "number", T::MyselfHelp),
                    setting("background", T::Background, "text", T::BackgroundHelp),
                ]),
            ),
            ("dsp", true.into()),
            ("stage", true.into()),
        ])
        .to_string()
    }

    fn handle(&mut self, message: &str) -> Option<String> {
        let m = parse(message)?;
        match m.str_of("type") {
            "start" => {
                self.ja = m.str_of("language") == "ja";
                self.settings = Settings::read(m.get("settings"));
                self.apply();
                // (the sound goes by untouched, and bit-perfect, until the screen opens)
                self.ask("sound_active", vec![("active", false.into())]);
                None
            }
            "settings" => {
                let microphone = self.settings.microphone.clone();
                self.settings = Settings::read(m.get("settings"));
                self.apply();
                if self.on && self.settings.microphone != microphone {
                    self.mic = None;
                    self.listen();
                }
                None
            }
            "command" => {
                // (several songs are sung one after the other)
                let songs: Vec<String> = m.get("songs")?.as_array().iter().map(|s| s.str_of("path").to_string()).filter(|p| !p.is_empty()).collect();
                // (the same song again begins anew)
                if lock(&self.shared.song).0 == *songs.first()? {
                    self.begun = false;
                }
                (self.asked, self.follow) = (!self.open, songs.len() > 1);
                let songs = Value::Arr(songs.into_iter().map(Value::from).collect());
                Some(obj(vec![("stage", true.into()), ("play", songs)]).to_string())
            }
            "stage" => Some(self.stage(&m).to_string()).filter(|s| s != "null"),
            "input" => {
                self.input(&m);
                None
            }
            _ => None,
        }
    }

    fn process(&mut self, x: &mut [f32], channels: u32, rate: u32) {
        if !self.on {
            return;
        }
        let Some(at) = self.ask("sound_position", vec![]) else { return };
        let (path, second) = (at.str_of("path").to_string(), at.get("position").and_then(Value::as_f64).unwrap_or(0.0));
        let channels = channels as usize;
        let mut sound = self.sound.take().filter(|s| s.fits(channels, rate)).unwrap_or_else(|| Sound::new(channels, rate));
        self.shared.rate.store(rate, Ordering::Relaxed);
        // (a jump in a song begins anew; the next song follows without a gap)
        if path == self.follows.0 && (second - self.follows.1).abs() > 0.05 {
            sound.clear();
        }
        let song = {
            let s = lock(&self.shared.song);
            match &s.1 {
                Ready::Yes(song) if s.0 == path => Some(song.clone()),
                _ => None,
            }
        };
        let wish = Wish {
            voice: song.as_ref().map(|s| (&s.mask, second)),
            level: f32::from_bits(self.shared.level.load(Ordering::Relaxed)),
            key: self.shared.key.load(Ordering::Relaxed),
        };
        sound.run(x, wish);
        self.follows = (path, second + (x.len() / channels.max(1)) as f64 / rate.max(1) as f64);
        self.sound = Some(sound);
    }
}

impl Drop for Karaoke {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

export_addon!(Karaoke::new);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_back_in_the_song_forgets_what_was_sung_after() {
        let s = |at: f64| Sung { at, pitch: None, level: -20.0 };
        let mut sung = vec![];
        for at in [1.0, 1.1, 1.2, 1.3, 0.5, 1.1] {
            hear(&mut sung, s(at));
        }
        assert_eq!(sung.iter().map(|s| s.at).collect::<Vec<_>>(), [0.5, 1.1]);
    }

    /// Sing again on the score: the player still tells the song's end until it plays again.
    #[test]
    fn singing_again_after_the_end_begins_the_song() {
        let mut k = Karaoke::new(unsafe { Host::from_raw(std::ptr::null()) });
        let melody = Melody { notes: vec![melody::Note { start: 1.0, end: 2.0, semitone: 60 }], ..Melody::default() };
        let song = Song { mask: Mask::flat(4, 0), melody, lines: vec![], pages: vec![] };
        *lock(&k.shared.song) = ("/a.flac".into(), Ready::Yes(Arc::new(song)));
        (k.open, k.on, k.begun) = (true, true, true);
        let frame = |state: &str, at: f64, ended: bool| {
            parse(&format!(r#"{{"event": "frame", "state": "{state}", "position": {at}, "duration": 9, "ended": {ended}, "song": {{"path": "/a.flac"}}}}"#)).unwrap()
        };
        let again = parse(r#"{"key": "again", "value": true}"#).unwrap();
        k.stage(&frame("playing", 8.9, false));
        assert!(!k.finished);
        k.stage(&frame("stopped", 9.0, true));
        assert!(k.finished);
        k.input(&again);
        for (state, at, ended) in [("stopped", 9.0, true), ("stopped", 9.0, true), ("playing", 0.1, false), ("playing", 8.9, false)] {
            k.stage(&frame(state, at, ended));
            assert!(!k.finished, "{state} {at}");
        }
        k.stage(&frame("stopped", 9.0, true));
        assert!(k.finished);
    }
}
