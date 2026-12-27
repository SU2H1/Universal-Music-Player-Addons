//! Karaoke for Universal Music Player: any song of the library without its singer, its synced
//! lyrics large with readings, and a score for the singing at the microphone.
//!
//! * `wave`, `net`, `separate`: the song's sound and the network that finds the voice in it;
//! * `ear`, `singer`: whether it is the singer who is heard in it, or a guitar;
//! * `pitch`, `melody`: the notes to sing, read from that voice; `readings`, `words`: the lyrics
//!   with furigana and a time for each piece (`align`: wrong times in the lyrics put right;
//!   `speech`: when each word is heard);
//! * `sound`: what is heard; `mic`, `score`: what is sung, and how well; `scores`: the scores
//!   that are kept;
//! * `screen`, `look`, `text`: what is shown (Karaoke is the whole screen: the player draws no
//!   bar and no list of its own), and `phone`: the same where Karaoke itself runs on a phone;
//!   `queue`: the songs that are reserved; `remote`: what a phone or another computer shows to
//!   work the Karaoke of a computer; this file ties them to the player (`Karaoke`).
//!
//! A song is prepared in a thread of its own (`work`) when the screen opens with it (about six
//! seconds for each minute of music on four cores; the music waits), the first reserved one while
//! the song before it is sung.  Of all this only the scores are kept on the disk.

pub mod align;
pub mod ear;
pub mod heights;
pub mod leak;
pub mod look;
pub mod melody;
pub mod mic;
pub mod net;
pub mod phone;
pub mod pitch;
pub mod queue;
pub mod readings;
pub mod remote;
pub mod score;
pub mod scores;
pub mod screen;
pub mod separate;
pub mod singer;
pub mod sound;
pub mod speech;
pub mod text;
pub mod wave;
pub mod words;
pub mod work;

/// The licences of the works inside the file, which every copy must hold.
#[used]
static NOTICES: &str = include_str!("../NOTICES.txt");

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use ump_addon::json::{obj, parse, Value};
use ump_addon::{export_addon, Addon, Host, LOG_WARNING};

use ear::Ear;
use heights::Heights;
use leak::{Leak, Played};
use look::{Entry, Found, Grid, Setup, Steering};
use melody::Melody;
use mic::{Clock, May, Mic, Trouble};
use net::Net;
use phone::{Library, Page, Phone};
use queue::Queue;
use readings::Dictionary;
use remote::View;
use score::{Judged, Sung};
use scores::{Score, Scores};
use screen::{Beside, Paint, Plan, Skip};
use separate::Mask;
use sound::{Sound, Wish};
use speech::Speech;
use text::{text, T};
use words::Line;
use work::Work;

#[cfg(karaoke_data)]
static MODEL: &[u8] = include_bytes!("../data/model.bin");
#[cfg(karaoke_data)]
static READINGS: &[u8] = include_bytes!("../data/readings.bin");
#[cfg(karaoke_data)]
static EAR: &[u8] = include_bytes!("../data/ear.bin");
#[cfg(karaoke_data)]
static HEIGHTS: &[u8] = include_bytes!("../data/heights.bin");
#[cfg(karaoke_data)]
static SPEECH: &[u8] = include_bytes!("../data/speech.bin");
#[cfg(not(karaoke_data))]
static MODEL: &[u8] = &[];
#[cfg(not(karaoke_data))]
static READINGS: &[u8] = &[];
#[cfg(not(karaoke_data))]
static EAR: &[u8] = &[];
#[cfg(not(karaoke_data))]
static HEIGHTS: &[u8] = &[];
#[cfg(not(karaoke_data))]
static SPEECH: &[u8] = &[];

const KEYS: i32 = 6;

/// This is the add-on of a phone.  (The feature shows a phone's screen on a computer, to look at
/// it there.)
const ON_PHONE: bool = cfg!(any(target_os = "android", feature = "phone"));

/// What only the preparing of a song needs: read when a song needs it (in a tenth of a second) and
/// gone from the memory after the last one, for a phone has little of it.
struct Shelf<X>(Mutex<Weak<X>>);

impl<X> Shelf<X> {
    const fn new() -> Self {
        Shelf(Mutex::new(Weak::new()))
    }

    fn take(&self, read: impl FnOnce() -> Option<X>) -> Option<Arc<X>> {
        let mut there = lock(&self.0);
        if let Some(x) = there.upgrade() {
            return Some(x);
        }
        let x = Arc::new(read()?);
        *there = Arc::downgrade(&x);
        Some(x)
    }
}

fn network() -> Option<Arc<Net>> {
    static NET: Shelf<Net> = Shelf::new();
    NET.take(|| Net::read(MODEL))
}

fn listener() -> Option<Arc<Ear>> {
    static EARS: Shelf<Ear> = Shelf::new();
    EARS.take(|| Ear::read(EAR))
}

fn reader() -> Option<Arc<Speech>> {
    static S: Shelf<Speech> = Shelf::new();
    S.take(|| Speech::read(SPEECH))
}

fn dictionary() -> Option<Arc<Dictionary>> {
    static D: Shelf<Dictionary> = Shelf::new();
    D.take(|| Dictionary::read(READINGS))
}

/// (The microphone needs it, too, all the time.)
fn heights() -> Option<&'static Heights> {
    static H: OnceLock<Option<Heights>> = OnceLock::new();
    H.get_or_init(|| Heights::read(HEIGHTS)).as_ref()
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

impl Song {
    /// The second at which there is something to sing (None: never).
    fn first(&self) -> Option<f64> {
        let (line, note) = (self.lines.first().map(|l| l.start), self.melody.notes.first().map(|n| n.start));
        line.into_iter().chain(note).min_by(f64::total_cmp)
    }

    /// The second from which on there is nothing more.
    fn last(&self) -> Option<f64> {
        let (line, note) = (self.lines.last().map(|l| l.end), self.melody.notes.last().map(|n| n.end));
        line.into_iter().chain(note).max_by(f64::total_cmp)
    }
}

/// A picture is on the screen this many seconds after the player asked for it: two or three
/// frames later.  It shows the song as it is by then, or the words would light up late.
const SEEN: f64 = 0.05;
/// A song that begins with singing waits until there are this many seconds to get ready.
const READY_S: f64 = 3.0;
/// A song does not wait longer than this for the page of its video to open.
const OPENING: Duration = Duration::from_secs(10);
/// The next reserved song begins by itself so long after the score of the one before, and so long
/// after one without a score. Nobody has less than the second to get to the microphone.
const REST: Duration = Duration::from_secs(15);
const SHORTLY: Duration = Duration::from_secs(5);
/// A line about what somebody reserved stays so long.
const NEWS: Duration = Duration::from_secs(6);
/// On a phone the microphone is closed so long after the last picture of a song: another app is on
/// the display, or it is off.
const AWAY: Duration = Duration::from_secs(2);

/// A song was sung to its end when this share of its notes has gone by.
const WHOLE: f64 = 0.9;

/// A line with notes for less of its time than this is looked at again.
const POOR: f64 = 0.4;

/// The notes to sing and the lyrics' lines, from the voice's `line`: only what the singer
/// sings, not the instruments the voice still holds (`odds` of `singer.rs`).
fn sung(line: &pitch::Line, flux: &[f32], odds: &[f32], tone: &[f32], lyrics: &str, length: f64, listen: Option<&words::Listen>) -> (Melody, Vec<Line>) {
    let read = |more: &dyn Fn(f64) -> f32, allowed: &dyn Fn(f64) -> bool, faint: &dyn Fn(f64) -> bool, syllables: &[f64]| {
        let sings = singer::sings(odds, more);
        let at = |f| pitch::seconds(f, separate::VOICE_RATE);
        let pitch = (0..sings.len()).map(|f| if faint(at(f)) { line.faint[f] } else { line.pitch[f] }.filter(|_| sings[f])).collect();
        (melody::read(&pitch::Line { pitch, faint: vec![], level: line.level.clone(), sure: line.sure.clone() }, flux, separate::VOICE_RATE, allowed, syllables), sings)
    };
    let readings = dictionary();
    let lines_of = |(all, sings): &(Melody, Vec<bool>), listen| {
        words::lines(lyrics, readings.as_deref(), all, &singer::heard(line, sings), length, listen)
    };
    // the words first: they say where the singer is to be heard, and only what is sung in a
    // line is a note to sing (not the choirs and shouts between the lines)
    let mut all = read(&|_| 0.0, &|_| true, &|_| false, &[]);
    let mut lines = lines_of(&all, None);
    // a voice that does not sound like most (a synthetic one, a whisper) is known by where the
    // lines begin; without lyrics, by there being next to nothing else
    let begins: Vec<f64> = lines.iter().map(|l| l.start).collect();
    let unlike = singer::unlike(odds, &begins);
    if unlike > 0.0 {
        all = read(&|_| unlike, &|_| true, &|_| false, &[]);
    }
    if unlike > 0.0 || listen.is_some() {
        lines = lines_of(&all, listen);
    }
    let odds: Vec<f32> = odds.iter().map(|o| if *o == 0.0 { 0.0 } else { o + unlike }).collect();
    let mut syllables: Vec<f64> = lines.iter().flat_map(|l| &l.syllables).copied().collect();
    syllables.sort_by(f64::total_cmp);
    let done = |mut melody: Melody, mut lines: Vec<Line>| {
        singer::trust(&mut melody.notes, line, &odds, tone);
        // whether a syllable begins with a note or in it
        let spoken = |n: &melody::Note| {
            let next = syllables.partition_point(|s| *s <= n.start - 0.12);
            syllables.is_empty() || syllables.get(next).is_some_and(|s| *s < n.end - 0.03)
        };
        melody.notes.retain(|n| n.sure >= if spoken(n) { singer::CLEAR } else { singer::CLEAR_ALONE });
        let mut more = words::missing(&lines, &melody, line);
        singer::trust(&mut more, line, &odds, tone);
        melody.notes.extend(more);
        melody.notes.sort_by(|a, b| a.start.total_cmp(&b.start));
        words::finish(&mut lines, &mut melody);
        (melody, lines)
    };
    if lines.is_empty() {
        return done(all.0, lines);
    }
    let within = |at: f64| {
        let i = lines.partition_point(|l| l.start - 0.05 <= at);
        (i > 0 && at < lines[i - 1].end + 0.3).then(|| i - 1)
    };
    let inside = |at: f64| within(at).is_some();
    let said = |at: f64| match syllables[..syllables.partition_point(|s| s - 0.05 <= at)].last() {
        Some(s) if at < s + singer::SYLLABLE => singer::AT_A_SYLLABLE,
        _ => 0.0,
    };
    let melody = read(&|at| unlike + if inside(at) { singer::IN_A_LINE + said(at) } else { 0.0 }, &inside, &|_| false, &syllables).0;
    // a line that is sung has notes: where next to none were found (a hoarse voice, rap, many
    // voices at once), what may be one counts too
    let poor: Vec<bool> = lines.iter().map(|l| melody.sung(l.start, l.end) < POOR * (l.end - l.start)).collect();
    if !poor.contains(&true) {
        return done(melody, lines);
    }
    let faint = |at: f64| within(at).is_some_and(|i| poor[i]);
    let more = |at: f64| match within(at) {
        Some(i) if poor[i] => singer::IN_A_POOR_LINE + said(at),
        Some(_) => singer::IN_A_LINE + said(at),
        None => 0.0,
    };
    let melody = read(&|at| unlike + more(at), &inside, &faint, &syllables).0;
    done(melody, lines)
}

/// Prepares a song: `lyrics` is its .lrc text ("": none).
pub fn prepare(ffmpeg: &str, path: &str, lyrics: &str, work: &Work, progress: &(dyn Fn(f32) + Sync)) -> Result<Song, T> {
    let net = network().ok_or(T::NoData)?;
    let x = wave::decode(ffmpeg, path, work).map_err(|_| T::Failed)?;
    let length = x.len() as f64 / 2.0 / wave::RATE as f64;
    if length > wave::LONGEST_S {
        return Err(T::TooLong);
    }
    progress(0.07);
    let parts = separate::separate(&net, &x, work, &|p| progress(0.07 + 0.33 * p)).ok_or(T::Failed)?;
    let song = singer::small(&x);
    drop(x);
    let little = singer::small_voice(&parts.voice);
    let mut line = match heights() {
        Some(h) => heights::line(&parts.voice, &h.track(&little, work)),
        None => pitch::track(&parts.voice, separate::VOICE_RATE),
    };
    singer::raise(&mut line, &parts.voice);
    let flux = melody::flux(&parts.voice);
    let tone = singer::tone(&line, &parts.voice);
    drop(net);
    progress(0.53);
    let odds = singer::odds(listener().as_deref(), &line, &parts.voice, &little, &song, work);
    if work.stopped() {
        return Err(T::Failed);
    }
    progress(0.65);
    let sounds = melody::sounds(&parts.voice, &line, &flux, separate::VOICE_RATE);
    let reader = reader();
    let listen = reader.as_ref().map(|r| |lines: &[words::Asked]| r.words(&little, &sounds, lines, work, &|p| progress(0.65 + 0.35 * p)));
    let (melody, lines) = sung(&line, &flux, &odds, &tone, lyrics, length, listen.as_ref().map(|l| l as &words::Listen));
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
    /// the first reserved song, which is prepared meanwhile (locked after `song`)
    next: Mutex<(String, Ready)>,
    clock: Mutex<Clock>,
    sung: Mutex<Vec<Sung>>,
    /// the singer's loudness (0 to 1, f32 bits) and the key
    level: AtomicU32,
    key: AtomicI32,
    /// the singer keeps the colour of their voice in another key
    natural: AtomicBool,
    /// the rate of the sound that plays, and on a phone that sound itself
    rate: AtomicU32,
    played: Arc<Mutex<Played>>,
    devices: Mutex<Devices>,
}

impl Shared {
    /// How far the preparing of a song is, wherever the song is by now: on the screen, or still
    /// among the reserved ones.
    fn tell(&self, path: &str, work: &Work, how: Ready) {
        let (mut song, mut next) = (lock(&self.song), lock(&self.next));
        if work.stopped() {
            return;
        }
        let waits = |s: &(String, Ready)| s.0 == path && matches!(s.1, Ready::Soon(_));
        if waits(&song) {
            song.1 = how;
        } else if waits(&next) {
            next.1 = how;
        }
    }
}

/// The computer's microphones and outputs, as they were listed last.
#[derive(Clone, Default)]
struct Devices {
    microphones: Vec<String>,
    /// the player's outputs and the one it uses ("": the computer's own choice); None: not
    /// told yet
    outputs: Option<Vec<String>>,
    output: String,
}

struct Settings {
    vocals: f32,
    natural: bool,
    microphone: String,
    myself: f32,
    background: String,
}

impl Settings {
    fn read(v: Option<&Value>) -> Settings {
        let number = |k: &str, d: f64| v.and_then(|v| v.get(k)).and_then(Value::as_f64).unwrap_or(d).clamp(0.0, 100.0) as f32;
        let words = |k: &str| v.map(|v| v.str_of(k).trim().to_string()).unwrap_or_default();
        let natural = v.and_then(|v| v.get("natural")).and_then(Value::as_bool).unwrap_or(true);
        Settings { vocals: number("vocals", 0.0), natural, microphone: words("microphone"), myself: number("myself", 0.0), background: words("background") }
    }

    fn json(&self) -> Value {
        obj(vec![
            ("vocals", (self.vocals as f64).into()),
            ("natural", self.natural.into()),
            ("microphone", self.microphone.clone().into()),
            ("myself", (self.myself as f64).into()),
            ("background", self.background.clone().into()),
        ])
    }
}

/// The song's own music video, as the player tells it with each picture (from 2.57 on).
#[derive(Clone, Debug, Default, PartialEq)]
enum Video {
    #[default]
    None,
    /// from a page: the player shows it in a place of its own, and nothing may lie over it
    Linked { open: bool },
    /// a file, which lies behind everything and goes along with the song
    File(String),
}

impl Video {
    fn read(m: &Value) -> Video {
        match (m.str_of("video_file"), m.str_of("video")) {
            ("", "ready") => Video::Linked { open: false },
            ("", "loading" | "shown") => Video::Linked { open: true },
            ("", _) => Video::None,
            (file, _) => Video::File(file.to_string()),
        }
    }

    /// Its page is still to open. The player's window stands still for so long, up to some seconds
    /// for the first one, and the music goes on.
    fn opens(&self) -> bool {
        *self == Video::Linked { open: false }
    }
}

/// A song that rests at its beginning: until the page of its video is open, and for as long as it
/// takes to get ready to sing.
#[derive(Clone, Copy, Debug)]
struct Wait {
    since: Instant,
    /// the seconds to get ready (0: the song itself gives them)
    count: f64,
    /// when it plays (None: they do not count yet)
    until: Option<Instant>,
    /// the music rests, and the picture of the song is there: the page may open now
    still: bool,
}

impl Wait {
    fn new(count: f64) -> Wait {
        Wait { since: Instant::now(), count, until: None, still: false }
    }

    fn counts(&mut self) {
        self.until = Some(Instant::now() + Duration::from_secs_f64(self.count));
    }

    /// The seconds until the song plays.
    fn left(&self) -> f64 {
        self.until.map_or(self.count, |t| t.saturating_duration_since(Instant::now()).as_secs_f64())
    }

    fn over(&self) -> bool {
        self.until.is_some_and(|t| t <= Instant::now())
    }
}

/// What is on the screen between its bars.
enum Shows {
    /// only these words: there is no song, or one that cannot be sung
    Words(T),
    /// a song that is prepared, and how far it is (0 to 1)
    Soon(f32),
    /// a song, at this second of it
    Song(Arc<Song>, f64),
    Score,
}

/// The screen at a moment, however it is laid out.
struct Moment {
    shows: Shows,
    /// what there is to announce
    says: Option<String>,
    /// the song on the screen can be worked, as it is now
    works: Steering,
    /// it is in a part without lyrics
    skips: bool,
}

/// The way to the player for the threads, which may still work when the add-on is closed: the
/// player's functions are gone then.
#[derive(Clone)]
struct Player(Arc<Mutex<Option<Host>>>);

impl Player {
    fn with<T>(&self, does: impl FnOnce(&Host) -> T) -> Option<T> {
        lock(&self.0).as_ref().map(does)
    }

    fn close(&self) {
        *lock(&self.0) = None;
    }
}

pub struct Karaoke {
    host: Host,
    player: Player,
    ja: bool,
    on_phone: bool,
    shared: Arc<Shared>,
    settings: Settings,
    /// the screen is open
    open: bool,
    /// a song is on the screen: the microphone is heard and the sound goes through here
    on: bool,
    /// a song's menu asked for the screen
    asked: bool,
    /// a phone or another computer asked for it, to sing the first reserved song
    opens: bool,
    /// the list of songs is on the screen
    choosing: bool,
    /// the music rests while another song is chosen
    resting: bool,
    /// the song chosen here, until the player plays it
    chosen: Option<String>,
    /// the player's own songs follow (not one song chosen here)
    follow: bool,
    /// the songs that are reserved; the panel with them is open
    queue: Queue,
    queued: bool,
    /// when the first of them begins by itself (None: a song is sung, or none was yet)
    after: Option<Instant>,
    /// what somebody reserved with a phone or another computer, and when
    news: Option<(String, Instant)>,
    /// what each of those shows
    views: HashMap<String, View>,
    /// what the player told with the last picture: the music plays, how long the song is, the
    /// window is full screen
    playing: bool,
    duration: f64,
    full: bool,
    /// the words in the search box, which stay after a song, how often they were taken out with
    /// its cross, and the songs that match them
    query: String,
    emptied: u32,
    found: Option<Found>,
    /// the place in the song (0 to 1) the user drags the slider to
    seeking: Option<f64>,
    /// the panel for the microphone and the background is open
    setup: bool,
    title: String,
    artist: String,
    /// the video of the song on the screen, and whether the player tells of videos at all
    video: Video,
    tells: bool,
    /// the preparing of the song on the screen, and of the one after it
    work: Arc<Work>,
    ahead: Arc<Work>,
    /// the song was told to begin (once it is ready)
    begun: bool,
    /// it rests at its beginning until it is told to play
    waits: Option<Wait>,
    /// a song chosen here was told to play: its video is known once the player has it
    fresh: Option<Instant>,
    /// the song was over when it was told to begin: until it plays, what the player tells is
    /// about its end
    anew: bool,
    /// the result is on the screen
    finished: bool,
    scores: Scores,
    /// this time's score was counted: it is among them (`kept`), or nothing was heard
    counted: bool,
    kept: bool,
    /// it could not be written
    unsaved: bool,
    /// the song whose scores are looked at
    looked_at: Option<Entry>,
    mic: Option<Mic>,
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
            next: Mutex::new((String::new(), Ready::No)),
            clock: Mutex::default(),
            sung: Mutex::default(),
            level: AtomicU32::new(0f32.to_bits()),
            key: AtomicI32::new(0),
            natural: AtomicBool::new(true),
            rate: AtomicU32::new(0),
            played: Arc::default(),
            devices: Mutex::default(),
        };
        Karaoke {
            host,
            player: Player(Arc::new(Mutex::new(Some(host)))),
            ja: false,
            on_phone: ON_PHONE,
            shared: Arc::new(shared),
            settings: Settings::read(None),
            open: false,
            on: false,
            asked: false,
            opens: false,
            choosing: false,
            resting: false,
            chosen: None,
            follow: false,
            queue: Queue::default(),
            queued: false,
            after: None,
            news: None,
            views: HashMap::new(),
            playing: false,
            duration: 0.0,
            full: false,
            query: String::new(),
            emptied: 0,
            found: None,
            seeking: None,
            setup: false,
            title: String::new(),
            artist: String::new(),
            video: Video::None,
            tells: false,
            work: Arc::default(),
            ahead: Arc::default(),
            begun: false,
            waits: None,
            fresh: None,
            anew: false,
            finished: false,
            scores: Scores::default(),
            counted: false,
            kept: false,
            unsaved: false,
            looked_at: None,
            mic: None,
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
        (self.finished, self.counted, self.kept, self.unsaved) = (false, false, false, false);
        (self.begun, self.after) = (true, None);
        let first = match &lock(&self.shared.song).1 {
            Ready::Yes(song) => song.first(),
            _ => None,
        };
        let count = (READY_S - first.unwrap_or(READY_S)).max(0.0);
        // (the player tells of the video of a song chosen here once it has the song)
        let comes = self.chosen.is_some() && self.tells;
        if count == 0.0 && (comes || !self.video.opens()) {
            self.play(path, 0.0);
            self.fresh = comes.then(Instant::now);
            return;
        }
        let mut wait = Wait::new(count);
        if comes {
            self.ask("play_song", vec![("path", path.into())]);
            self.ask("pause", vec![]);
        } else if !self.video.opens() {
            wait.still = true;
            wait.counts();
        }
        (self.waits, self.fresh) = (Some(wait), None);
    }

    /// The player plays the song from a second of it on.
    fn play(&mut self, path: &str, from: f64) {
        (self.waits, self.fresh) = (None, None);
        self.anew = true;
        self.ask("play_song", vec![("path", path.into()), ("position", from.into())]);
    }

    /// Lists the microphones and the outputs, on a thread of its own: it can take a moment.
    fn list_devices(&self) {
        let (shared, player) = (self.shared.clone(), self.player.clone());
        let before = lock(&shared.devices).output.clone();
        let _ = std::thread::Builder::new().name("karaoke-devices".into()).spawn(move || {
            let microphones = mic::names();
            let told = player.with(|host| host.call(r#"{"call":"sound_outputs"}"#)).flatten().and_then(|a| parse(&a));
            let outputs = told.as_ref().and_then(|t| t.get("outputs")).map(|o| o.as_array().iter().filter_map(Value::as_str).filter(|n| !n.is_empty()).map(String::from).collect());
            let mut d = lock(&shared.devices);
            // (one chosen here meanwhile stays)
            let output = if d.output == before { told.map(|t| t.str_of("output").to_string()).unwrap_or_default() } else { d.output.clone() };
            *d = Devices { microphones, outputs, output };
        });
    }

    fn listen(&mut self) {
        let shared = self.shared.clone();
        let output = lock(&shared.devices).output.clone();
        // (a phone asks its user whether an app may hear it, and an app that is not on the display
        // hears nothing)
        let (seen, player, on_phone) = (self.shared.clone(), self.player.clone(), self.on_phone);
        let may = move || {
            if !on_phone {
                return May::Listen;
            }
            let seen = lock(&seen.clock).when.elapsed();
            allowed(seen, || player.with(|host| host.call(r#"{"call":"microphone"}"#)).flatten())
        };
        // (what a phone's microphone hears cannot be played by an add-on)
        let myself = if on_phone { 0.0 } else { self.settings.myself / 100.0 };
        // (a phone's microphone hears its loudspeakers)
        let leak = self.on_phone.then(|| Leak::new(shared.played.clone()));
        let clock = self.shared.clone();
        let clock = move |when| lock(&clock.clock).song(when);
        self.mic = Some(Mic::open(&self.settings.microphone, &output, myself, may, clock, leak, move |at, h| {
            let key = shared.key.load(Ordering::Relaxed) as f32;
            hear(&mut lock(&shared.sung), Sung { at, pitch: h.pitch.map(|p| p - key), other: h.other.map(|p| p - key), level: h.level });
        }));
    }

    /// The scores that were kept, from the add-on's own folder.
    fn remember(&mut self) {
        let told = self.ask("folders", vec![]).map(|f| f.str_of("data").to_string()).filter(|d| !d.is_empty());
        let Some(folder) = told.map(PathBuf::from).or_else(scores::folder) else { return };
        let (scores, read) = Scores::open(&folder);
        if let Err(e) = read {
            self.host.log(LOG_WARNING, &format!("The scores could not be read: {e}"));
        }
        self.scores = scores;
    }

    /// The microphone and the sound: only while a song is on the screen.
    fn perform(&mut self, on: bool) {
        if self.on == on {
            return;
        }
        self.on = on;
        if on {
            if self.on_phone {
                // (a song is about to be prepared: time enough to answer the phone's question)
                self.ask("microphone", vec![("ask", "once".into())]);
            } else {
                self.list_devices();
            }
            self.listen();
        } else {
            self.mic = None;
            self.sound = None;
            lock(&self.shared.clock).runs = false;
        }
        self.ask("sound_active", vec![("active", on.into())]);
    }

    /// The user chose a song of the list: it is prepared, then played from its beginning.
    fn choose(&mut self, song: &Entry) {
        let path = song.path.clone();
        if path.is_empty() {
            return;
        }
        (self.choosing, self.follow, self.duration) = (false, false, song.duration);
        self.chosen = Some(path.clone());
        let ready = {
            let s = lock(&self.shared.song);
            s.0 == path && matches!(s.1, Ready::Yes(_))
        };
        if ready {
            self.begin(&path);
        } else {
            self.prepare(song);
        }
    }

    /// A new song on the screen: it is prepared while the music waits.
    fn prepare(&mut self, song: &Entry) {
        self.perform(true);
        let path = song.path.clone();
        self.title = song.title.clone();
        self.artist = song.artist.clone();
        self.work.stop();
        (self.begun, self.waits, self.fresh, self.finished, self.after) = (false, None, None, false, None);
        self.shared.key.store(0, Ordering::Relaxed);
        lock(&self.shared.sung).clear();
        self.judged = Judged::default();
        // a song that was reserved is ready by now, or on its way
        let ahead = {
            let (mut song, mut next) = (lock(&self.shared.song), lock(&self.shared.next));
            let ahead = next.0 == path;
            *song = if ahead { std::mem::replace(&mut *next, (String::new(), Ready::No)) } else { (path.clone(), Ready::Soon(0.0)) };
            ahead
        };
        if ahead {
            self.work = std::mem::take(&mut self.ahead);
            self.work.hurry();
        } else {
            self.work = Arc::default();
            self.start(path, &self.work);
        }
    }

    /// Prepares the song at `path` in a thread of its own, which tells how far it is.
    fn start(&self, path: String, work: &Arc<Work>) {
        let (shared, mine, player, own) = (self.shared.clone(), work.clone(), self.player.clone(), path.clone());
        let started = std::thread::Builder::new().name("karaoke-prepare".into()).spawn(move || {
            let tell = |r: Ready| shared.tell(&path, &mine, r);
            // (another computer may have to be asked for the lyrics)
            let ask = obj(vec![("call", "song_data".into()), ("path", path.as_str().into())]).to_string();
            let data = player.with(|host| host.call(&ask)).flatten().and_then(|a| parse(&a)).unwrap_or(Value::Null);
            if !data.str_of("lyrics_error").is_empty() {
                return tell(Ready::Not(T::NoAnswer));
            }
            let (ffmpeg, lyrics) = (data.str_of("ffmpeg"), data.str_of("lyrics"));
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(ffmpeg, &path, lyrics, &mine, &|p| tell(Ready::Soon(p)))));
            match made.unwrap_or(Err(T::Failed)) {
                Ok(song) => tell(Ready::Yes(Arc::new(song))),
                Err(why) => {
                    if !mine.stopped() {
                        player.with(|host| host.log(LOG_WARNING, text(false, why)));
                    }
                    tell(Ready::Not(why));
                }
            }
        });
        if started.is_err() {
            self.shared.tell(&own, work, Ready::Not(T::Failed));
        }
    }

    /// Prepares the first reserved song while another one is sung.
    fn get_ready(&mut self) {
        let wanted = {
            let (song, next) = (lock(&self.shared.song), lock(&self.shared.next));
            // (the one on the screen is there already, or is waited for)
            let wanted = self.queue.first().map(|r| r.song.path.as_str()).filter(|p| *p != song.0).unwrap_or("");
            if matches!(song.1, Ready::Soon(_)) || next.0 == wanted {
                return;
            }
            wanted.to_string()
        };
        self.ahead.stop();
        self.ahead = Arc::new(Work::aside());
        *lock(&self.shared.next) = (wanted.clone(), if wanted.is_empty() { Ready::No } else { Ready::Soon(0.0) });
        if !wanted.is_empty() {
            self.start(wanted, &self.ahead);
        }
    }

    /// Sings the first reserved song now, if there is one.
    fn next_reserved(&mut self) -> bool {
        let first = self.queue.take();
        if let Some(r) = &first {
            self.queued = false;
            self.choose(&r.song);
        }
        first.is_some()
    }

    /// The next song waits: none is reserved, or somebody looks for one, at the reservations or at
    /// the scores.
    fn held(&self) -> bool {
        self.queue.is_empty() || self.choosing || self.queued || self.looked_at.is_some()
    }

    /// Lets the first reserved song begin when its time has come.
    fn turn(&mut self) {
        let Some(at) = self.after else { return };
        let now = Instant::now();
        if self.held() {
            self.after = Some(at.max(now + SHORTLY));
        } else if at <= now {
            self.next_reserved();
        }
    }

    /// The seconds until the first reserved song begins by itself (None: it does not).
    fn left(&self) -> Option<f64> {
        self.after.filter(|_| !self.held()).map(|at| at.saturating_duration_since(Instant::now()).as_secs_f64())
    }

    /// Nothing is sung, or about to be: a song that somebody reserves need not wait.
    fn idle(&self) -> bool {
        let nothing = matches!(lock(&self.shared.song).1, Ready::No | Ready::Not(_));
        self.open && self.chosen.is_none() && (nothing || self.choosing && self.after.is_some())
    }

    fn close(&mut self) {
        self.open = false;
        self.work.stop();
        self.ahead.stop();
        self.perform(false);
        (self.choosing, self.resting, self.chosen, self.waits, self.fresh, self.after) = (false, false, None, None, None, None);
        (self.setup, self.queued, self.seeking, self.found, self.looked_at) = (false, false, None, None, None);
        *lock(&self.shared.song) = (String::new(), Ready::No);
        *lock(&self.shared.next) = (String::new(), Ready::No);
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
            if std::mem::take(&mut self.opens) {
                self.next_reserved();
            }
        }
        let number = |k: &str| m.get(k).and_then(Value::as_f64);
        let (w, h) = (number("width").unwrap_or(1280.0), number("height").unwrap_or(720.0));
        let sounds = m.str_of("state") == "playing";
        let mut playing = sounds;
        let mut ended = m.get("ended").and_then(Value::as_bool).unwrap_or(false);
        let mut position = number("position").unwrap_or(0.0);
        self.full = m.get("full_screen").and_then(Value::as_bool).unwrap_or(false);
        self.playing = playing;
        // (a page with a video has no place on a phone)
        self.tells = !self.on_phone && m.get("video").is_some();
        let song = m.get("song").filter(|s| !s.str_of("path").is_empty());
        let heard = song.map(|s| s.str_of("path").to_string()).unwrap_or_default();
        if self.chosen.as_ref() == Some(&heard) {
            self.chosen = None;
        }
        // (until the player has the song that was chosen here, it tells the length of another one)
        if self.chosen.is_none() {
            self.duration = number("duration").unwrap_or(0.0);
        }
        self.turn();
        self.get_ready();
        let mut p = Paint::new(w, h, self.ja);
        if self.choosing {
            let own = lock(&self.shared.song).0.clone();
            let back = !own.is_empty() && self.resting && playing && heard == own;
            self.resting |= !playing;
            if !back {
                lock(&self.shared.clock).runs = false;
                return self.list(p, m, &own, song.map(Entry::read));
            }
            // (the keyboard's Play goes back to the song)
            self.choosing = false;
        }
        if self.chosen.is_some() {
            // what the player tells is about the song before
            (playing, ended, position) = (false, false, 0.0);
        } else if let Some(song) = song {
            if heard != lock(&self.shared.song).0 {
                self.prepare(&Entry::read(song));
            }
        }
        // (while another song is chosen, the player still tells of the one before)
        self.video = if self.chosen.is_none() { Video::read(m) } else { Video::None };
        if self.on_phone && matches!(self.video, Video::Linked { .. }) {
            self.video = Video::None;
        }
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
        let begins = matches!(is, Is::Ready(_)) && !self.begun;
        if begins {
            self.begin(&path);
        }
        // the player has the song that was chosen here: its video has to open as well
        if self.chosen.is_none() && self.fresh.take().is_some() && self.video.opens() {
            self.waits = Some(Wait::new(0.0));
        }
        // the song rests at its beginning, and the seconds before it count
        let left = self.waits.map_or(0.0, |w| w.left());
        let rests = begins || self.waits.is_some();
        if let Some(wait) = self.waits {
            if wait.over() {
                self.play(&path, 0.0);
            } else if sounds {
                self.ask("pause", vec![]);
            }
        }
        if rests {
            // (the player still tells where the song was before)
            (playing, ended, position) = (false, false, 0.0);
        } else {
            // (sung again: the player has not begun yet, and the end of the song is not a new score)
            self.anew &= ended;
            if self.anew {
                (playing, position) = (false, 0.0);
            }
        }
        // what is heard left the transforms a window later than it went in
        let rate = self.shared.rate.load(Ordering::Relaxed);
        let now = if left > 0.0 { -left } else { position - if rate > 0 { sound::late(rate) } else { 0.0 } };
        let singing = matches!(is, Is::Ready(_)) && self.begun && playing && !self.finished;
        *lock(&self.shared.clock) = Clock { at: now, when: Instant::now(), runs: singing };
        if singing && !ended {
            self.after = None;
        }
        if let Some(mic) = &self.mic {
            mic.speak_through(&lock(&self.shared.devices).output);
        }
        // the player does not have the song yet: its picture comes once it is known what it shows
        let comes = self.chosen.is_some() && match self.waits {
            Some(w) => w.until.is_none(),
            None => self.fresh.is_some_and(|t| t.elapsed() < OPENING),
        };
        // (after its last note or word nothing more is sung)
        let mut sung = false;
        let shows = match is {
            Is::Empty => Shows::Words(T::Choose),
            Is::Not(why) => {
                self.after.get_or_insert_with(|| Instant::now() + SHORTLY);
                Shows::Words(why)
            }
            Is::Soon(share) => {
                if sounds {
                    self.ask("pause", vec![]);
                }
                Shows::Soon(share)
            }
            Is::Ready(_) if comes => Shows::Soon(1.0),
            Is::Ready(song) => {
                let ended = ended && !self.anew;
                self.judge(&song, now, ended);
                if ended && song.melody.notes.is_empty() {
                    self.after.get_or_insert_with(|| Instant::now() + SHORTLY);
                } else if ended && !self.finished {
                    self.over(&song, f64::MAX);
                }
                sung = self.finished || song.last().is_some_and(|l| now > l + 1.0);
                if self.finished { Shows::Score } else { Shows::Song(song, if playing { now + SEEN } else { now }) }
            }
        };
        let steers = matches!(shows, Shows::Song(..));
        let works = Steering {
            playing,
            at: position,
            duration: self.duration,
            seeking: self.seeking,
            key: self.shared.key.load(Ordering::Relaxed),
            keys: KEYS,
            vocals: self.settings.vocals,
            natural: self.settings.natural,
        };
        // (not before the player has begun the song)
        let skips = steers && !self.anew && self.chosen.is_none() && self.waits.is_none() && self.skip(position).is_some();
        let b = Moment { says: self.announces(sung), works, skips, shows };
        let place = match self.phone(&p) {
            Some(f) => self.small(&mut p, &f, m, &b),
            None => self.large(&mut p, m, &b),
        };
        // (whether the video may open now, or with the next picture)
        let opens = place && self.video.opens();
        if let Some(w) = &mut self.waits {
            w.still |= steers && !sounds;
            if w.until.is_none() && (!(comes || opens) || w.since.elapsed() > OPENING) {
                w.counts();
            }
        }
        // (while a song is prepared there is nothing to go along with)
        let video = match &self.video {
            Video::File(f) if steers || self.finished => Some(f.as_str()),
            _ => None,
        };
        // who sings touches nothing: the display stays on until then, and until the next song
        let awake = singing || self.waits.is_some() || matches!(b.shows, Shows::Soon(_)) || self.left().is_some();
        // (a phone's battery: no more pictures than can be told apart)
        let every = match b.shows {
            Shows::Song(..) if singing => 0.033,
            Shows::Song(..) if self.waits.is_none() => 0.5,
            _ => 0.2,
        };
        let mut more = vec![("awake", awake.into())];
        if self.on_phone {
            more.extend([("every", every.into()), ("back", "leave".into())]);
        }
        self.show(p, video, if self.finished { 0.5 } else { 0.3 }, true, more)
    }

    /// How a phone's screen is divided (None: this is a computer).
    fn phone(&self, p: &Paint) -> Option<Phone> {
        self.on_phone.then(|| Phone::of(p.full.0, p.full.1))
    }

    /// The screen of a computer; whether there is a place for the song's video on it.
    fn large(&self, p: &mut Paint, m: &Value, b: &Moment) -> bool {
        let (top, height) = look::middle(p.full.0, p.full.1);
        p.within(top, height);
        let mut place = false;
        match &b.shows {
            Shows::Words(why) => p.message(height * 0.5, self.t(*why)),
            Shows::Soon(share) => p.preparing(*share, &self.path(), &self.title, &self.artist),
            Shows::Song(song, now) => place = self.sing(p, song, *now, None),
            Shows::Score => {
                p.result(&self.judged, &self.title, &self.artist, &self.beside());
                if self.judged.total <= 0.0 {
                    p.message(height * 0.549, self.t(T::NotHeard));
                }
            }
        }
        let steers = matches!(b.shows, Shows::Song(..));
        let bright = steers && (matches!(self.video, Video::File(_)) || !self.settings.background.is_empty());
        let name = self.entry().name();
        let says = b.says.as_deref().map(|s| (s, screen::GOOD)).or(steers.then_some((name.as_str(), screen::WHITE)));
        // (the score has its own button to choose another song)
        p.top(!self.finished, self.queue.all().len(), says, self.full, bright);
        match b.shows {
            Shows::Score => {
                p.after(self.coming(), !self.scores.of(&self.entry()).is_empty());
                self.look(p);
            }
            Shows::Song(..) => {
                p.steering(&b.works);
                if b.skips {
                    p.skipping();
                }
                if self.setup {
                    let (microphones, outputs) = (self.microphones(), self.outputs());
                    let d = lock(&self.shared.devices);
                    let outputs = outputs.as_deref().map(|all| (all, d.output.as_str()));
                    p.setup(&Setup { microphones: &microphones, microphone: &self.settings.microphone, outputs, myself: self.settings.myself, mute: self.mic.as_ref().is_some_and(|m| m.mute()), background: &self.settings.background });
                }
            }
            _ => {}
        }
        if self.queued {
            p.reservations(self.queue.all(), scrolled(m, "reserved"));
        }
        place
    }

    /// The screen of a phone, which has no place for a video.
    fn small(&self, p: &mut Paint, f: &Phone, m: &Value, b: &Moment) -> bool {
        p.within(0.0, p.full.1);
        if matches!(b.shows, Shows::Words(_) | Shows::Soon(_)) {
            p.hall(phone::MORE);
        }
        match &b.shows {
            Shows::Words(why) => p.nothing(f, self.t(*why)),
            Shows::Soon(share) => p.waited_for(f, *share, (&self.path(), &self.title, &self.artist), self.t(T::Headphones)),
            Shows::Song(song, now) => {
                self.sing(p, song, *now, Some(&f.page()));
                p.below(f, &b.works, b.skips);
            }
            Shows::Score => p.result_page(f, &self.judged, &self.beside(), self.coming(), !self.scores.of(&self.entry()).is_empty()),
        }
        let (steers, soon) = (matches!(b.shows, Shows::Song(..)), matches!(b.shows, Shows::Soon(_)));
        let says = match &b.says {
            Some(s) => (s.as_str(), "", screen::GOOD),
            // (it is on the page already)
            None if soon => ("", "", screen::WHITE),
            None => (self.title.as_str(), self.artist.as_str(), screen::WHITE),
        };
        p.head(f, steers || soon, says, self.queue.all().len(), steers);
        if self.finished {
            if let Some(song) = &self.looked_at {
                p.scores_sheet(f, song, &self.scores.of(song));
            }
        } else if steers && self.setup {
            let refused = self.mic.as_ref().is_some_and(|m| m.trouble() == Trouble::NotYet);
            p.settings_sheet(f, self.settings.vocals, self.settings.natural, refused);
        }
        if self.queued {
            p.reserved_sheet(f, self.queue.all(), scrolled(m, "reserved"));
        }
        false
    }

    /// What this score is next to the song's others.
    fn beside(&self) -> Beside {
        let mut beside = if self.kept { look::compared(self.ja, &self.scores.of(&self.entry())) } else { Beside::default() };
        if self.unsaved {
            (beside.now, beside.better) = (self.t(T::NotKept).to_string(), false);
        }
        beside
    }

    /// Whether another song follows the score, and in how many seconds, when it begins by itself.
    fn coming(&self) -> Option<Option<f64>> {
        if self.queue.is_empty() { self.follow.then_some(None) } else { Some(self.left()) }
    }

    /// What there is to announce: what somebody has just reserved, or the song that comes next
    /// (`sung`: this one is over, or as good as).
    fn announces(&self, sung: bool) -> Option<String> {
        if let Some(words) = self.news() {
            return Some(words.to_string());
        }
        let next = self.queue.first()?.song.name();
        // (the score's own button shows the seconds)
        if let Some(left) = self.left().filter(|_| !self.finished) {
            return Some(self.t(T::NextIn).replacen("{}", &format!("{:.0}", left.ceil()), 1).replacen("{}", &next, 1));
        }
        sung.then(|| self.t(T::NextIs).replacen("{}", &next, 1))
    }

    /// What somebody has just reserved with a phone or another computer.
    fn news(&self) -> Option<&str> {
        self.news.as_ref().filter(|n| n.1.elapsed() < NEWS).map(|n| n.0.as_str())
    }

    /// The panel with a song's scores, if it is open.
    fn look(&self, p: &mut Paint) {
        if let Some(song) = &self.looked_at {
            p.scores(song, &self.scores.of(song));
        }
    }

    fn path(&self) -> String {
        lock(&self.shared.song).0.clone()
    }

    /// The song on the screen.
    fn entry(&self) -> Entry {
        Entry { path: self.path(), title: self.title.clone(), artist: self.artist.clone(), duration: self.duration }
    }

    /// What is said of a song without words: where to get them.
    fn unwritten(&self) -> T {
        match self.path().starts_with("http") {
            true => T::FarNoLyrics,
            false if self.on_phone => T::PhoneNoLyrics,
            false => T::NoLyrics,
        }
    }

    /// The song is over, or was ended at this second: its result is shown, and kept.
    fn over(&mut self, song: &Song, at: f64) {
        (self.finished, self.waits, self.after) = (true, None, Some(Instant::now() + REST));
        // (the player may tell the end once more before it goes on to the next song)
        if std::mem::replace(&mut self.counted, true) || self.judged.total <= 0.0 {
            return;
        }
        let whole = song.melody.sung(0.0, at) >= WHOLE * song.melody.sung(0.0, f64::MAX);
        let key = self.shared.key.load(Ordering::Relaxed);
        let score = Score::new(self.entry(), &self.judged, key, (!whole).then_some(at));
        self.kept = true;
        if let Err(e) = self.scores.add(score, &self.judged) {
            self.host.log(LOG_WARNING, &format!("A score could not be saved: {e}"));
            self.unsaved = true;
        }
    }

    /// The whole screen: the picture, without a bar of the player's. `video`: the file of the
    /// song's own, which goes along with it (None: the background that was chosen for all songs).
    fn show(&self, p: Paint, video: Option<&str>, dim: f64, hold: bool, more: Vec<(&str, Value)>) -> Value {
        let file = video.or(Some(self.settings.background.as_str())).filter(|f| !f.is_empty()).map_or(Value::Null, Value::from);
        let background = obj(vec![("file", file), ("follow", video.is_some().into()), ("dim", dim.into())]);
        let mut stage = vec![("bar", false.into()), ("hold", hold.into()), ("background", background), ("shapes", Value::Arr(p.shapes))];
        stage.extend(more);
        obj(vec![("stage", obj(stage))])
    }

    /// The microphones there are, with the one chosen even while it is not connected.
    fn microphones(&self) -> Vec<String> {
        with(lock(&self.shared.devices).microphones.clone(), &self.settings.microphone)
    }

    /// The outputs in the same way (None: not told by the player).
    fn outputs(&self) -> Option<Vec<String>> {
        let d = lock(&self.shared.devices);
        d.outputs.clone().map(|o| with(o, &d.output))
    }

    /// The list of songs, to choose the one to sing. `own`: the song on the screen before (none:
    /// the music that may play goes on until one is chosen); `heard`: the player's song.
    fn list(&mut self, mut p: Paint, m: &Value, own: &str, heard: Option<Entry>) -> Value {
        let alone = own.is_empty();
        let back = || (Entry { path: own.to_string(), title: self.title.clone(), artist: self.artist.clone(), duration: 0.0 }, "back", T::GoOn);
        // the song that rests, or the first reserved one
        let waiting = match self.queue.first() {
            Some(r) if alone || self.after.is_some() => Some((r.song.clone(), "next", T::SingNow)),
            _ if alone => heard.map(|h| (h, "current", T::Current)),
            _ => Some(back()),
        };
        if let Some(found) = m.get("songs") {
            self.found = Some(Found::read(found));
        }
        let waiting = waiting.as_ref().map(|(e, key, name)| (e, *key, *name));
        let (from, count) = match self.phone(&p) {
            Some(f) => {
                // (its box to search in is a new one once it was emptied: it keeps what is typed)
                let field = if self.emptied > 0 { format!("query:{}", self.emptied) } else { "query".into() };
                let b = Library { says: self.news(), field: &field, query: &self.query, found: self.found.as_ref(), waiting, reserved: self.queue.all(), queued: self.queued };
                let wanted = p.library(&f, &b, &|e| self.scores.of(e), &|key| scrolled(m, key));
                if let Some(song) = &self.looked_at {
                    p.scores_sheet(&f, song, &self.scores.of(song));
                }
                wanted
            }
            None => {
                let grid = Grid::new(p.full.0, p.full.1, waiting.is_some());
                p.choice(&grid, &self.query, self.found.as_ref(), waiting, &|e| (self.scores.of(e), self.queue.place(&e.path)));
                p.top(false, self.queue.all().len(), self.news().map(|n| (n, screen::GOOD)), self.full, false);
                self.look(&mut p);
                if self.queued {
                    p.reservations(self.queue.all(), scrolled(m, "reserved"));
                }
                grid.wanted(scrolled(m, &look::list_key(&self.query)))
            }
        };
        let find = obj(vec![("query", self.query.as_str().into()), ("from", (from as f64).into()), ("count", (count as f64).into())]);
        let mut more = vec![("find", find)];
        if self.on_phone {
            // (the songs that were asked for come with the next picture)
            let there = m.get("songs").is_some_and(|s| s.str_of("query") == self.query && s.get("from").and_then(Value::as_f64) == Some(from as f64));
            more.push(("every", if there { 0.5 } else { 0.05 }.into()));
            if self.queued || self.looked_at.is_some() {
                more.push(("back", "leave".into()));
            }
        }
        self.show(p, None, 0.4, !alone, more)
    }

    /// The jump over the part without lyrics at this second of the song, if it is in one.
    fn skip(&self, now: f64) -> Option<Skip> {
        match &lock(&self.shared.song).1 {
            Ready::Yes(song) => screen::skip(&song.lines, &song.melody.notes, now, self.duration),
            _ => None,
        }
    }

    /// The song at this second of it, on a computer's screen or on the `page` of a phone's;
    /// whether there is a place for its video.
    fn sing(&self, p: &mut Paint, song: &Song, now: f64, page: Option<&Page>) -> bool {
        let notes = &song.melody.notes;
        let trouble = self.mic.as_ref().map_or(Trouble::Failed, Mic::trouble);
        let hint = match trouble {
            _ if notes.is_empty() => Some(T::NoNotes),
            Trouble::NotYet => Some(T::PhoneMic),
            Trouble::Missing => Some(T::NoMic),
            Trouble::Refused => Some(T::MicRefused),
            Trouble::Failed => Some(T::MicFailed),
            Trouble::None => None,
        };
        let plan = page.map_or_else(|| Plan::new(p.w, p.h, matches!(self.video, Video::Linked { .. }), hint.is_some(), look::over_the_bar(p.full, self.natural_shown())), |f| f.plan);
        if let Some(area) = plan.video {
            // (a panel lies over everything: the video goes away for so long)
            let shown = !self.setup && !self.queued && self.waits.is_none_or(|w| w.still);
            p.video(area, &self.path(), shown);
        }
        if let Some(part) = screen::page(&song.pages, now) {
            p.bar(&plan, &song.melody, part, &self.judged, &lock(&self.shared.sung), self.late, now);
            if page.is_none_or(|f| f.counted) {
                p.counts(&plan, &self.judged, notes, now);
            }
        }
        // (a song that begins with singing is counted in)
        let until = song.first().filter(|f| *f < READY_S && now < *f).map(|f| (f - now).ceil());
        if let Some(t) = hint {
            match page {
                Some(f) => p.told(f, self.t(t), t == T::PhoneMic),
                None => p.hint(&plan, self.t(t)),
            }
        } else if let Some(until) = until {
            p.count(&plan, until as usize);
        }
        let first = song.lines.first().map_or(f64::MAX, |l| l.start);
        if song.lines.is_empty() {
            let why = self.t(self.unwritten());
            match page {
                Some(f) => p.unwritten(f, why),
                None => p.message(plan.words, why),
            }
        } else if now < first - 5.0 {
            p.title(&plan, &self.title, &self.artist);
        }
        match page {
            Some(f) => p.folded(f, &song.lines, now),
            None => p.lyrics(&plan, &song.lines, now),
        }
        plan.video.is_some() && !self.setup && !self.queued
    }

    /// The switch for the singer's own colour is on the screen: there is a voice in another key.
    fn natural_shown(&self) -> bool {
        self.settings.vocals > 0.0 && self.shared.key.load(Ordering::Relaxed) != 0
    }

    /// Judges what was sung so far, four times a second (`all`: the song is over).
    fn judge(&mut self, song: &Song, now: f64, all: bool) {
        if self.finished || !all && self.judged_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return;
        }
        self.judged_at = Some(Instant::now());
        let sung = lock(&self.shared.sung);
        // (soon after there is enough to know it by, so the first line is judged right as well)
        let wait = if self.late == 0.0 { 1 } else { 5 };
        if all || self.delay_at.elapsed() > Duration::from_secs(wait) {
            self.delay_at = Instant::now();
            if let Some(d) = score::delay(&song.melody, &sung) {
                self.late = d;
            } else if self.late == 0.0 {
                // (what the microphone hears of the song itself is as late as who sings to it)
                self.late = lock(&self.shared.played).found.unwrap_or(0.0);
            }
        }
        self.judged = score::judge(&song.melody, &sung, self.late, if all { f64::MAX } else { now });
        // (a phone takes a moment of its own loudspeaker for singing now and then)
        if all && self.on_phone && sung.iter().filter(|s| s.pitch.is_some()).count() * 50 < sung.len() {
            self.judged.total = 0.0;
        }
    }

    /// What the user did on the screen; the answer for the player, if there is one.
    fn input(&mut self, m: &Value) -> Option<Value> {
        let value = m.get("value");
        let number = value.and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0);
        let words = value.and_then(Value::as_str).unwrap_or("").to_string();
        let moving = m.get("moving").and_then(Value::as_bool).unwrap_or(false);
        let path = lock(&self.shared.song).0.clone();
        let key = self.shared.key.load(Ordering::Relaxed);
        let turn = |to: i32| {
            self.shared.key.store(to.clamp(-KEYS, KEYS), Ordering::Relaxed);
            self.ask("restart_sound", vec![]);
        };
        match m.str_of("key") {
            "close" => return Some(obj(vec![("stage", false.into())])),
            "full" => {
                self.ask("full_screen", vec![("on", (!self.full).into())]);
            }
            // (who is ready need not wait)
            "play" if self.waits.is_some() => self.play(&path, 0.0),
            "play" => {
                self.ask(if self.playing { "pause" } else { "play" }, vec![]);
            }
            "seek" => {
                self.seeking = Some(number).filter(|_| moving);
                if !moving {
                    let at = number * self.duration;
                    if self.waits.is_some() {
                        self.play(&path, at);
                    } else {
                        self.ask("seek", vec![("position", at.into())]);
                    }
                }
            }
            "vocals" => {
                self.settings.vocals = (number * 100.0).round() as f32;
                self.apply();
                if !moving {
                    self.ask("restart_sound", vec![]);
                    self.save();
                }
            }
            // the song as it is, or without its singer; the notes and the score stay
            "singer" | "singer-on" => {
                self.settings.vocals = if self.settings.vocals > 0.0 { 0.0 } else { 100.0 };
                self.apply();
                self.ask("restart_sound", vec![]);
                self.save();
            }
            "natural" => {
                self.settings.natural = !self.settings.natural;
                self.apply();
                self.ask("restart_sound", vec![]);
                self.save();
            }
            "down" => turn(key - 1),
            "up" => turn(key + 1),
            "keep" => turn(0),
            "setup" => {
                self.setup = !self.setup;
                if self.setup && !self.on_phone {
                    self.list_devices();
                }
            }
            "setup-close" | "setup-away" => self.setup = false,
            "myself" => {
                self.settings.myself = (number * 100.0).round() as f32;
                self.apply();
                if !moving {
                    self.save();
                }
            }
            "background" if !words.is_empty() => {
                self.settings.background = words;
                self.save();
            }
            "cover" => {
                self.settings.background.clear();
                self.save();
            }
            k if k == "query" || k.starts_with("query:") => self.query = words,
            "clear" => {
                self.query.clear();
                self.emptied += 1;
            }
            "current" => (self.choosing, self.follow) = (false, true),
            "choose" => self.browse(),
            // a phone's back gesture: what was opened last is closed, then it goes to the list
            "leave" => {
                let sheet = std::mem::take(&mut self.queued) || self.looked_at.take().is_some() || std::mem::take(&mut self.setup);
                if !sheet && !self.choosing {
                    self.browse();
                }
            }
            "allow" => {
                self.ask("microphone", vec![("ask", true.into())]);
            }
            "reservations" => self.queued = true,
            "queue-close" | "queue-away" => self.queued = false,
            "queue-clear" => self.queue.clear(),
            "back" => {
                self.choosing = false;
                if self.waits.is_some() {
                    self.begin(&path);
                } else if self.begun && !self.finished {
                    self.ask("play", vec![]);
                }
            }
            "again" if !path.is_empty() => self.begin(&path),
            // the first reserved song, or the player's own next one
            "next" => {
                if !self.next_reserved() && self.follow {
                    self.finished = false;
                    self.ask("next", vec![]);
                }
            }
            "skip" => {
                let now = lock(&self.shared.clock).at;
                match self.skip(now) {
                    Some(Skip::To(at)) => {
                        self.ask("seek", vec![("position", at.into())]);
                    }
                    Some(Skip::End) => self.finish(),
                    None => {}
                }
            }
            "finish" => self.finish(),
            "scores" => self.looked_at = Some(self.entry()),
            "scores-close" | "scores-away" => self.looked_at = None,
            k if k.starts_with("scores:") => self.looked_at = self.found.as_ref().and_then(|f| f.song(k, Entry::scores_key)).cloned(),
            k if k.starts_with("song:") => {
                if let Some(song) = self.found.as_ref().and_then(|f| f.song(k, Entry::key)).cloned() {
                    self.queue.cancel(&song.path);
                    self.choose(&song);
                }
            }
            // (nothing begins by itself here: whoever reserves songs may be about to reserve more)
            k if k.starts_with("reserve:") => {
                let song = self.found.as_ref().and_then(|f| f.song(k, Entry::reserve_key)).cloned()?;
                if self.queue.place(&song.path).is_some() {
                    self.queue.cancel(&song.path);
                } else if !self.queue.add(song, "", false) {
                    return Some(obj(vec![("notice", self.t(T::TooMany).into())]));
                }
            }
            k if self.arrange(k) => {}
            k => {
                // (0: the computer's own)
                let one = |start: &str, all: &[String]| {
                    let n = k.strip_prefix(start)?.parse::<usize>().ok()?;
                    n.checked_sub(1).map_or(Some(String::new()), |n| all.get(n).cloned())
                };
                if let Some(name) = one("mic:", &self.microphones()).filter(|n| *n != self.settings.microphone) {
                    self.settings.microphone = name;
                    self.late = 0.0;
                    self.mic = None;
                    self.listen();
                    self.save();
                } else if let Some(name) = self.outputs().and_then(|all| one("out:", &all)) {
                    self.send_through(name);
                }
            }
        }
        None
    }

    /// Another song is looked for, and the music rests meanwhile.
    fn browse(&mut self) {
        (self.choosing, self.resting, self.setup) = (true, false, false);
        self.ask("pause", vec![]);
    }

    /// A button of a reserved song: moves it up, or takes it out (false: it is none).
    fn arrange(&mut self, key: &str) -> bool {
        let of = |start: &str| key.strip_prefix(start).and_then(|id| id.parse::<u32>().ok());
        match (of("lift:"), of("drop:")) {
            (Some(id), _) => self.queue.raise(id),
            (_, Some(id)) => self.queue.remove(id),
            _ => return false,
        }
        true
    }

    /// The score of what was sung so far.
    fn finish(&mut self) {
        let song = match &lock(&self.shared.song).1 {
            Ready::Yes(s) => s.clone(),
            _ => return,
        };
        self.ask("pause", vec![]);
        if song.melody.notes.is_empty() {
            // (there is none: the next reserved song can begin)
            self.after.get_or_insert_with(|| Instant::now() + SHORTLY);
            return;
        }
        let at = lock(&self.shared.clock).at;
        self.judged_at = None;
        self.judge(&song, at, false);
        self.over(&song, at);
    }

    /// The music and the singer's own voice come out of this output from now on.  It is the
    /// player's setting, not one of the add-on's.
    fn send_through(&mut self, output: String) {
        if lock(&self.shared.devices).output == output {
            return;
        }
        let told = self.ask("sound_output", vec![("output", output.as_str().into())]);
        if told.is_some_and(|t| t.get("ok").and_then(Value::as_bool) == Some(true)) {
            // (another output is heard sooner or later than the one before)
            self.late = 0.0;
            lock(&self.shared.devices).output = output;
        } else {
            // it is gone since it was listed
            self.list_devices();
        }
    }

    fn apply(&self) {
        self.shared.level.store((self.settings.vocals / 100.0).to_bits(), Ordering::Relaxed);
        self.shared.natural.store(self.settings.natural, Ordering::Relaxed);
        if let Some(m) = &self.mic {
            m.hear_myself(self.settings.myself / 100.0);
        }
    }
}

/// Whether a phone's microphone may be open: `seen`: how long ago somebody saw the song; `told`:
/// the player's answer whether its user allows it (an older player does not know).
fn allowed(seen: Duration, told: impl FnOnce() -> Option<String>) -> May {
    if seen > AWAY {
        return May::Wait;
    }
    let no = told().and_then(|a| parse(&a)).is_some_and(|t| t.get("allowed").and_then(Value::as_bool) == Some(false));
    if no { May::NotYet } else { May::Listen }
}

/// How far a part of the last picture was scrolled.
fn scrolled(m: &Value, key: &str) -> f64 {
    m.get("scroll").and_then(|s| s.get(key)).and_then(Value::as_f64).unwrap_or(0.0)
}

/// The names with the one chosen, also while it is not connected.
fn with(mut all: Vec<String>, chosen: &str) -> Vec<String> {
    if !chosen.is_empty() && !all.iter().any(|n| n == chosen) {
        all.push(chosen.to_string());
    }
    all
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
            match kind {
                "number" => v.extend([("default", 0.0.into()), ("min", 0.0.into()), ("max", 100.0.into())]),
                "toggle" => v.push(("default", true.into())),
                _ => {}
            }
            obj(v)
        };
        let mut settings = vec![setting("vocals", T::Vocals, "number", T::VocalsHelp), setting("natural", T::Natural, "toggle", T::NaturalHelp)];
        // (a phone has one microphone, chooses the output itself and lets no add-on browse its files)
        if !self.on_phone {
            settings.extend([
                setting("microphone", T::Microphone, "text", T::MicrophoneHelp),
                setting("myself", T::Myself, "number", T::MyselfHelp),
                setting("background", T::Background, "text", T::BackgroundHelp),
            ]);
        }
        obj(vec![
            ("id", "ump.karaoke".into()),
            ("name", "Karaoke".into()),
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("author", "Universal Music Player".into()),
            ("description", text(false, T::About).into()),
            ("homepage", "https://github.com/SU2H1/Universal-Music-Player-Addons".into()),
            ("commands", Value::Arr(vec![obj(vec![("id", "sing".into()), ("title", text(false, T::Sing).into())])])),
            ("settings", Value::Arr(settings)),
            ("dsp", true.into()),
            ("stage", true.into()),
            ("remote", true.into()),
            ("phone", true.into()),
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
                self.remember();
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
                let mut songs = m.get("songs")?.as_array().iter().map(Entry::read).filter(|e| !e.path.is_empty());
                let first = songs.next()?.path;
                // (the same song again begins anew)
                if lock(&self.shared.song).0 == first {
                    self.begun = false;
                }
                (self.asked, self.follow) = (!self.open, false);
                // several songs are sung one after the other
                for song in songs {
                    self.queue.add(song, "", false);
                }
                Some(obj(vec![("stage", true.into()), ("play", Value::Arr(vec![first.into()]))]).to_string())
            }
            "stage" => Some(self.stage(&m).to_string()).filter(|s| s != "null"),
            "input" => self.input(&m).map(|a| a.to_string()),
            "remote" => Some(self.remote(&m).to_string()),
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
            // (between the notes: about as high as people sing)
            natural: self.shared.natural.load(Ordering::Relaxed).then(|| song.as_ref().and_then(|s| s.melody.height(second)).unwrap_or(260.0)),
        };
        sound.run(x, wish);
        if self.on_phone {
            lock(&self.shared.played).put(x, channels, rate, second, sound::late(rate));
        }
        self.follows = (path, second + (x.len() / channels.max(1)) as f64 / rate.max(1) as f64);
        self.sound = Some(sound);
    }
}

impl Drop for Karaoke {
    fn drop(&mut self) {
        self.work.stop();
        self.ahead.stop();
        self.player.close();
    }
}

export_addon!(Karaoke::new);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_preparing_needs_goes_after_the_last_song() {
        static S: Shelf<u8> = Shelf::new();
        let (a, b) = (S.take(|| Some(1)).unwrap(), S.take(|| panic!("it is there")).unwrap());
        assert!(Arc::ptr_eq(&a, &b));
        drop((a, b));
        assert_eq!(S.take(|| None), None);
        assert_eq!(S.take(|| Some(2)).as_deref(), Some(&2));
    }

    #[test]
    fn going_back_in_the_song_forgets_what_was_sung_after() {
        let s = |at: f64| Sung { at, pitch: None, other: None, level: -20.0 };
        let mut sung = vec![];
        for at in [1.0, 1.1, 1.2, 1.3, 0.5, 1.1] {
            hear(&mut sung, s(at));
        }
        assert_eq!(sung.iter().map(|s| s.at).collect::<Vec<_>>(), [0.5, 1.1]);
    }

    /// A line of lyrics, a guitar solo right after it, and a line again.
    #[test]
    fn a_solo_gives_no_notes_to_sing() {
        let step = pitch::seconds(1, separate::VOICE_RATE);
        let n = (14.0 / step) as usize;
        let at = |f: usize| f as f64 * step;
        // (sung on C and D, played an octave higher)
        let part = |t: f64| match t {
            t if (1.0..4.0).contains(&t) => Some((if t < 2.5 { 60.0 } else { 62.0 }, 3.0)),
            t if (4.1..9.0).contains(&t) => Some((74.0 + (t * 2.0).floor() as f32 % 3.0, -3.0)),
            t if (10.0..13.0).contains(&t) => Some((60.0, 3.0)),
            _ => None,
        };
        let line = pitch::Line { pitch: (0..n).map(|f| part(at(f)).map(|p| p.0)).collect(), faint: vec![None; n], level: vec![-20.0; n], sure: vec![] };
        let odds: Vec<f32> = (0..n).map(|f| part(at(f)).map_or(0.0, |p| p.1)).collect();
        let (flux, tone) = (vec![0.0; n], vec![0.7; n]);
        for lyrics in ["", "[00:01.00]Sing it to me now\n[00:10.00]And again once more"] {
            let (m, lines) = sung(&line, &flux, &odds, &tone, lyrics, 14.0, None);
            let heights: Vec<i32> = m.notes.iter().map(|n| n.semitone).collect();
            assert_eq!(heights, [60, 62, 60], "{lyrics:?} {:?}", m.notes);
            assert!((m.notes[1].end - 4.0).abs() < 0.1, "{:?}", m.notes);
            // the line's words do not wait for the solo to end
            assert!(lines.first().is_none_or(|l| (l.end - 4.0).abs() < 0.2), "{lines:?}");
        }
        // without the listening network everything the voice holds is there
        let (m, _) = sung(&line, &flux, &vec![0.0; n], &tone, "", 14.0, None);
        assert!(m.notes.iter().any(|n| n.semitone > 70));
    }

    #[test]
    fn a_line_with_next_to_no_notes_takes_what_may_be_one() {
        let step = pitch::seconds(1, separate::VOICE_RATE);
        let n = (14.0 / step) as usize;
        let at = |f: usize| f as f64 * step;
        // the first line is heard well, the second one hardly, and so is something after it
        let clear = |t: f64| (1.0..4.0).contains(&t).then_some(60.0);
        let faint = |t: f64| ((5.0..7.0).contains(&t) || (10.0..12.0).contains(&t)).then_some(64.0);
        let line = pitch::Line {
            pitch: (0..n).map(|f| clear(at(f))).collect(),
            faint: (0..n).map(|f| clear(at(f)).or(faint(at(f)))).collect(),
            level: vec![-20.0; n],
            sure: vec![],
        };
        let odds: Vec<f32> = (0..n).map(|f| if clear(at(f)).is_some() { 3.0 } else { 0.0 }).collect();
        let (m, lines) = sung(&line, &vec![0.0; n], &odds, &vec![1.0; n], "[00:01.00]Sing it to me now\n[00:05.00]And again once more\n[00:07.50]", 14.0, None);
        assert_eq!(lines.len(), 2);
        let heights: Vec<i32> = m.notes.iter().map(|n| n.semitone).collect();
        assert_eq!(heights, [60, 64], "{:?}", m.notes);
        assert!((m.notes[1].start - 5.0).abs() < 0.1 && (m.notes[1].end - 7.0).abs() < 0.1, "{:?}", m.notes);
        assert!((m.sung(2.0, 6.0) - 3.0).abs() < 0.1 && m.sung(8.0, 14.0) == 0.0, "{}", m.sung(2.0, 6.0));
    }

    #[test]
    fn a_hoarse_word_is_not_sure_and_a_shout_is_no_note() {
        let step = pitch::seconds(1, separate::VOICE_RATE);
        let n = (10.0 / step) as usize;
        let at = |f: usize| f as f64 * step;
        // hoarse at the end of the first line, and shouted all through the second one
        let part = |t: f64| match t {
            t if (1.0..3.0).contains(&t) => Some((60.0, 0)),
            t if (3.1..3.8).contains(&t) => Some((67.0, 1)),
            t if (6.0..8.0).contains(&t) => Some((64.0, 2)),
            _ => None,
        };
        let of = |ways: [f32; 3]| (0..n).map(|f| part(at(f)).map_or(0.0, |p| ways[p.1])).collect::<Vec<f32>>();
        let pitch: Vec<Option<f32>> = (0..n).map(|f| part(at(f)).map(|p| p.0)).collect();
        let line = pitch::Line { faint: pitch.clone(), pitch, level: vec![-20.0; n], sure: of([0.9, 0.4, 0.3]) };
        let (m, lines) = sung(&line, &vec![0.0; n], &of([3.0, 2.4, 2.0]), &of([0.7, 0.36, 0.2]), "[00:01.00]Sing it to me now\n[00:06.00]And shout\n[00:08.50]", 10.0, None);
        assert_eq!(lines.len(), 2);
        assert_eq!(m.notes.iter().map(|n| n.semitone).collect::<Vec<_>>(), [60, 67], "{:?}", m.notes);
        assert!(m.notes[0].sure > 0.95 && m.notes[1].sure < 0.65, "{:?}", m.notes);
    }

    #[test]
    fn a_sound_without_a_syllable_must_be_clear_to_be_a_note() {
        let step = pitch::seconds(1, separate::VOICE_RATE);
        let n = (6.0 / step) as usize;
        let at = |f: usize| f as f64 * step;
        // sung from 1 to 2 seconds and from 3 to 4, and something hoarse between them
        let part = |t: f64| match t {
            t if (1.0..2.0).contains(&t) || (3.0..4.0).contains(&t) => Some((60.0, 0)),
            t if (2.2..2.7).contains(&t) => Some((67.0, 1)),
            _ => None,
        };
        let of = |ways: [f32; 2]| (0..n).map(|f| part(at(f)).map_or(0.0, |p| ways[p.1])).collect::<Vec<f32>>();
        let line = pitch::Line { pitch: (0..n).map(|f| part(at(f)).map(|p| p.0)).collect(), faint: vec![None; n], level: vec![-20.0; n], sure: of([0.9, 0.4]) };
        let heights = |said: words::Said| {
            let listen = |l: &[words::Asked]| vec![said.clone(); l.len()];
            let (m, _) = sung(&line, &vec![0.0; n], &of([3.0, 2.4]), &of([0.7, 0.35]), "[00:01.00]Sing it now", 6.0, Some(&listen));
            m.notes.iter().map(|n| n.semitone).collect::<Vec<_>>()
        };
        assert_eq!(heights(vec![(0, 1.0), (5, 2.2), (8, 3.0)]), [60, 67, 60]);
        assert_eq!(heights(vec![(0, 1.0), (5, 1.5), (8, 3.0)]), [60, 60, 60]);
    }

    #[test]
    fn the_button_that_skips_comes_and_goes_with_the_parts_without_lyrics() {
        let mut k = Karaoke::new(unsafe { Host::from_raw(std::ptr::null()) });
        let melody = Melody { notes: vec![melody::Note { start: 20.0, end: 22.0, semitone: 60, sure: 1.0 }], step: 0.0116, ..Melody::default() };
        let lines = vec![words::Line { start: 20.0, end: 22.0, pieces: vec![], syllables: vec![] }];
        let song = Song { mask: Mask::flat(4, 0), melody, lines, pages: vec![] };
        *lock(&k.shared.song) = ("/a.flac".into(), Ready::Yes(Arc::new(song)));
        (k.open, k.on, k.begun) = (true, true, true);
        let frame = |k: &mut Karaoke, state: &str, at: f64| {
            let m = parse(&format!(r#"{{"event": "frame", "state": "{state}", "position": {at}, "duration": 40, "song": {{"path": "/a.flac"}}}}"#)).unwrap();
            k.stage(&m).to_string().contains(r#""skip""#)
        };
        // (paused too)
        let shown = [("playing", 2.0), ("paused", 2.0), ("playing", 15.0), ("playing", 21.0), ("playing", 23.0), ("playing", 25.0)].map(|(s, at)| frame(&mut k, s, at));
        assert_eq!(shown, [true, true, false, false, false, true]);
        // a click after the last line shows the score; before a line it does not
        let click = parse(r#"{"key": "skip", "value": true}"#).unwrap();
        for (at, score) in [(2.0, false), (21.0, false), (25.0, true)] {
            frame(&mut k, "playing", at);
            k.input(&click);
            assert_eq!(k.finished, score, "{at}");
        }
        assert!(!frame(&mut k, "playing", 26.0));
    }

    /// The outputs of a player, the one it uses, and what else it was asked for.
    pub(crate) type Asked = Mutex<(Vec<&'static str>, String, Vec<String>)>;

    /// A player that keeps them in `ctx`.
    pub(crate) fn player(outputs: &Asked) -> ump_addon::UmpHost {
        use std::ffi::{c_char, c_void, CStr, CString};
        unsafe extern "C" fn call(ctx: *mut c_void, request: *const c_char) -> *mut c_char {
            let (outputs, m) = unsafe { (&*(ctx as *const Asked), CStr::from_ptr(request).to_str().unwrap()) };
            let (m, mut o) = (parse(m).unwrap(), lock(outputs));
            let answer = match m.str_of("call") {
                "sound_outputs" if !o.0.is_empty() => obj(vec![("outputs", Value::Arr(o.0.iter().map(|n| Value::from(*n)).collect())), ("output", o.1.as_str().into())]),
                "sound_output" if o.0.contains(&m.str_of("output")) => {
                    o.1 = m.str_of("output").to_string();
                    obj(vec![("ok", true.into())])
                }
                // (asked by the thread that prepares a song, whenever it gets to it)
                "song_data" => obj(vec![("error", "unknown".into())]),
                call => {
                    o.2.push(call.to_string());
                    obj(vec![("error", "unknown".into())])
                }
            };
            CString::new(answer.to_string()).unwrap().into_raw()
        }
        unsafe extern "C" fn free(_: *mut c_void, text: *mut c_char) {
            drop(unsafe { CString::from_raw(text) });
        }
        ump_addon::UmpHost { api_version: 1, ctx: outputs as *const _ as *mut c_void, call: Some(call), free_string: Some(free), log: None }
    }

    #[test]
    fn the_output_is_chosen_from_the_players() {
        let outputs = Mutex::new((vec!["", "Speakers", "Headphones"], "Speakers".to_string(), vec![]));
        let host = player(&outputs);
        let mut k = Karaoke::new(unsafe { Host::from_raw(&host) });
        let press = |k: &mut Karaoke, key: &str| k.input(&parse(&format!(r#"{{"key": "{key}", "value": true}}"#)).unwrap());
        let listed = |k: &Karaoke, are: fn(&Devices) -> bool| {
            for _ in 0..500 {
                let d = lock(&k.shared.devices).clone();
                if are(&d) {
                    return d;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("the devices were not listed");
        };
        press(&mut k, "setup");
        let d = listed(&k, |d| d.outputs.is_some());
        assert_eq!((d.outputs.unwrap(), d.output.as_str()), (vec!["Speakers".to_string(), "Headphones".into()], "Speakers"));
        press(&mut k, "out:2");
        assert_eq!((lock(&outputs).1.as_str(), lock(&k.shared.devices).output.as_str()), ("Headphones", "Headphones"));
        press(&mut k, "out:0");
        press(&mut k, "out:9");
        assert_eq!((lock(&outputs).1.as_str(), lock(&k.shared.devices).output.as_str()), ("", ""));
        // one that is gone since then is not chosen, and the list is made again
        lock(&outputs).0.pop();
        press(&mut k, "out:2");
        let d = listed(&k, |d| d.outputs.as_ref().is_some_and(|o| o.len() == 1));
        assert_eq!((d.output.as_str(), lock(&outputs).1.as_str()), ("", ""));
        // a player that does not tell them
        lock(&outputs).0.clear();
        k.list_devices();
        listed(&k, |d| d.outputs.is_none());
        assert!(k.outputs().is_none());
        // one that is not connected is shown as well
        assert_eq!(with(vec!["A".into()], "B"), ["A", "B"]);
        assert_eq!(with(vec!["A".into()], "A"), ["A"]);
    }

    #[test]
    fn a_song_that_begins_with_singing_is_counted_in() {
        let asked = Mutex::new((vec![], String::new(), vec![]));
        let host = player(&asked);
        let mut k = Karaoke::new(unsafe { Host::from_raw(&host) });
        let song = |first: f64| {
            let melody = Melody { notes: vec![melody::Note { start: first, end: first + 1.0, semitone: 60, sure: 1.0 }], ..Melody::default() };
            Song { mask: Mask::flat(4, 0), melody, lines: vec![], pages: vec![] }
        };
        (k.open, k.on) = (true, true);
        let frame = |k: &mut Karaoke, state: &str, at: f64| {
            let m = parse(&format!(r#"{{"event": "frame", "state": "{state}", "position": {at}, "duration": 9, "song": {{"path": "/a.flac"}}}}"#)).unwrap();
            k.stage(&m);
            std::mem::take(&mut lock(&asked).2)
        };
        let press = |k: &mut Karaoke, key: &str| {
            k.input(&parse(&format!(r#"{{"key": "{key}", "value": true}}"#)).unwrap());
            std::mem::take(&mut lock(&asked).2)
        };
        // there is time enough
        *lock(&k.shared.song) = ("/a.flac".into(), Ready::Yes(Arc::new(song(3.0))));
        assert_eq!(frame(&mut k, "paused", 0.4), ["play_song"]);
        assert!(k.waits.is_none());
        // sung at once: the music rests at the beginning, whatever the player still tells
        *lock(&k.shared.song) = ("/a.flac".into(), Ready::Yes(Arc::new(song(0.6))));
        k.begun = false;
        assert_eq!(frame(&mut k, "playing", 0.4), ["pause"]);
        let left = k.waits.unwrap().left();
        assert!((1.5..=2.4).contains(&left), "{left}");
        assert_eq!(frame(&mut k, "playing", 0.4), ["pause"]);
        let clock = lock(&k.shared.clock).at;
        assert!((-2.4..-1.5).contains(&clock), "{clock}");
        // then it plays, once
        let over = Wait { until: Some(Instant::now()), ..Wait::new(2.4) };
        k.waits = Some(over);
        assert_eq!(frame(&mut k, "paused", 0.4), ["play_song"]);
        assert_eq!(frame(&mut k, "playing", 0.0), [""; 0]);
        // who is ready need not wait, and sings it again after the same time
        assert_eq!(press(&mut k, "again"), [""; 0]);
        assert_eq!(press(&mut k, "play"), ["play_song"]);
        assert!(k.waits.is_none());
        // another song is chosen meanwhile, or not
        press(&mut k, "again");
        // (what was typed to find this one is still there)
        k.query = "aimer".into();
        press(&mut k, "choose");
        assert!(k.choosing && k.query == "aimer");
        k.waits = Some(over);
        assert_eq!(press(&mut k, "back"), [""; 0]);
        assert!(k.waits.is_some_and(|w| w.left() > 1.0));
    }

    /// The player's window with the song `/a.flac` and its video, as far as Karaoke has to do with
    /// it: opening the video's page stops it for a while.
    struct Window<'a> {
        k: Karaoke,
        asked: &'a Asked,
        song: &'static str,
        plays: bool,
        /// what it tells of the video (nothing: an older player)
        video: &'static str,
        /// the last picture had a place for the video
        place: bool,
    }

    impl Window<'_> {
        /// Does what it was asked for.
        fn obey(&mut self) -> Vec<String> {
            let asked = std::mem::take(&mut lock(self.asked).2);
            for call in &asked {
                match call.as_str() {
                    "play_song" => (self.song, self.plays) = ("/a.flac", true),
                    "pause" => self.plays = false,
                    _ => {}
                }
            }
            asked
        }

        /// One picture; what it was asked for, and whether the page opened.
        fn picture(&mut self) -> (Vec<String>, bool) {
            let state = if self.plays { "playing" } else { "paused" };
            let video = match (self.video, self.song) {
                ("", _) => String::new(),
                (video, "/a.flac") => format!(r#", "video": "{video}""#),
                _ => r#", "video": "none""#.into(),
            };
            let m = format!(r#"{{"event": "frame", "width": 1280, "height": 800, "state": "{state}", "position": 0.1, "duration": 40, "song": {{"path": "{}"}}{video}}}"#, self.song);
            let v = self.k.stage(&parse(&m).unwrap());
            let asked = self.obey();
            let shapes = v.get("stage").unwrap().get("shapes").unwrap().as_array();
            let opens = self.video == "ready" && shapes.iter().any(|s| s.str_of("kind") == "video");
            if opens {
                assert!(!self.plays, "the music goes on while the page opens");
                assert!(self.place, "the window stands still before the song's picture is there");
                std::thread::sleep(Duration::from_millis(400));
                self.video = "loading";
            }
            self.place = shapes.iter().any(|s| s.str_of("kind") == "cover" && s.get("round").and_then(Value::as_f64) == Some(0.0));
            (asked, opens)
        }
    }

    #[test]
    fn a_song_waits_until_the_page_of_its_video_is_open() {
        let asked = Mutex::new((vec![], String::new(), vec![]));
        let host = player(&asked);
        let song = |first: f64| {
            let melody = Melody { notes: vec![melody::Note { start: first, end: first + 1.0, semitone: 60, sure: 1.0 }], step: 0.0116, ..Melody::default() };
            Arc::new(Song { mask: Mask::flat(4, 0), melody, lines: vec![], pages: vec![] })
        };
        let entry = Entry { path: "/a.flac".into(), title: "A".into(), artist: "B".into(), duration: 40.0 };
        let window = |first: f64, song_now: &'static str, video: &'static str| {
            let mut k = Karaoke::new(unsafe { Host::from_raw(&host) });
            *lock(&k.shared.song) = ("/a.flac".into(), Ready::Yes(song(first)));
            (k.open, k.on, k.choosing) = (true, true, song_now != "/a.flac");
            let mut w = Window { k, asked: &asked, song: song_now, plays: true, video, place: false };
            // (chosen in the list, over which another song may play)
            if w.k.choosing {
                w.picture();
                w.k.choose(&entry);
            }
            w
        };
        // one that begins with singing, or after a while; one chosen in the list, or the player's
        for (first, count, chosen) in [(0.6, 2.4, true), (0.6, 2.4, false), (8.0, 0.0, true), (8.0, 0.0, false)] {
            let mut w = window(first, if chosen { "/b.flac" } else { "/a.flac" }, "ready");
            w.obey();
            let pictures = (0..20).position(|_| w.picture().1).expect("the page opens");
            assert!(pictures <= 4, "{pictures}");
            // the time to get ready begins now
            w.picture();
            let left = w.k.waits.expect("it rests until then").left();
            assert!((count - 0.2..=count).contains(&left), "{left} of {count}");
            w.k.waits.as_mut().unwrap().until = Some(Instant::now());
            assert_eq!(w.picture(), (vec!["play_song".to_string()], false));
            assert_eq!((w.picture(), w.k.waits.is_none(), w.plays), ((vec![], false), true, true));
            // sung again with the page there: at once, or after the same time
            let again = parse(r#"{"key": "again", "value": true}"#).unwrap();
            w.k.input(&again);
            assert_eq!(w.obey().len(), usize::from(count == 0.0));
            assert_eq!(w.k.waits.is_some_and(|w| w.until.is_some()), count > 0.0);
        }
        // a song without one, and an older player, which does not tell of any
        for video in ["none", ""] {
            let mut w = window(8.0, "/b.flac", video);
            assert_eq!(w.obey(), ["play_song"], "{video}");
            assert_eq!((w.picture(), w.picture()), ((vec![], false), (vec![], false)));
            let mut w = window(0.6, "/b.flac", video);
            let calls: &[&str] = if video.is_empty() { &[] } else { &["play_song", "pause"] };
            assert_eq!(w.obey(), calls, "{video}");
            w.picture();
            assert!(w.k.waits.is_some_and(|w| w.until.is_some()), "{video}");
        }
        // a page that does not open is not waited for, nor one without a place for it
        let mut w = window(8.0, "/a.flac", "ready");
        w.k.setup = true;
        w.picture();
        assert!(w.k.waits.is_some_and(|w| w.over()));
        let mut w = window(8.0, "/a.flac", "ready");
        w.picture();
        assert!(w.k.waits.is_some_and(|w| w.until.is_none()));
        w.k.waits.as_mut().unwrap().since = Instant::now().checked_sub(OPENING * 2).unwrap();
        w.picture();
        assert!(w.k.waits.is_some_and(|w| w.over()));
    }

    #[test]
    fn the_songs_own_video_goes_along_with_it() {
        let mut k = Karaoke::new(unsafe { Host::from_raw(std::ptr::null()) });
        let melody = Melody { notes: vec![melody::Note { start: 5.0, end: 6.0, semitone: 60, sure: 1.0 }], step: 0.0116, ..Melody::default() };
        let song = Arc::new(Song { mask: Mask::flat(4, 0), melody, lines: vec![], pages: vec![] });
        *lock(&k.shared.song) = ("/a.flac".into(), Ready::Yes(song.clone()));
        (k.open, k.on, k.begun, k.settings.background) = (true, true, true, "/v/sea.mp4".into());
        // the file behind the picture and whether it goes along; the places for a video from a page
        let frame = |k: &mut Karaoke, video: &str| {
            let m = parse(&format!(r#"{{"event": "frame", "width": 1280, "height": 800, "state": "playing", "position": 3, "duration": 40, "song": {{"path": "/a.flac"}}{video}}}"#)).unwrap();
            let v = k.stage(&m);
            let (back, shapes) = (v.get("stage").unwrap().get("background").unwrap(), v.get("stage").unwrap().get("shapes").unwrap().as_array());
            let follow = back.get("follow").and_then(Value::as_bool).unwrap();
            (back.str_of("file").to_string(), follow, shapes.iter().filter(|s| s.str_of("kind") == "video").count())
        };
        let (file, page, open) = (r#", "video": "none", "video_file": "/v/a.mkv""#, r#", "video": "ready""#, r#", "video": "shown""#);
        let sea = |places: usize| ("/v/sea.mp4".to_string(), false, places);
        for none in ["", r#", "video": "none""#, r#", "video": "failed""#] {
            assert_eq!(frame(&mut k, none), sea(0), "{none}");
        }
        assert_eq!(frame(&mut k, file), ("/v/a.mkv".into(), true, 0));
        assert_eq!((frame(&mut k, page), frame(&mut k, open)), (sea(1), sea(1)));
        // a panel lies over everything, but not over a page of the system
        k.setup = true;
        assert_eq!((frame(&mut k, file), frame(&mut k, page)), (("/v/a.mkv".into(), true, 0), sea(0)));
        k.setup = false;
        // not on the list of songs, nor before another song has begun, or is prepared
        k.choosing = true;
        assert_eq!((frame(&mut k, file), frame(&mut k, page)), (sea(0), sea(0)));
        (k.choosing, k.chosen) = (false, Some("/b.flac".into()));
        assert_eq!((frame(&mut k, file), frame(&mut k, page)), (sea(0), sea(0)));
        k.chosen = None;
        lock(&k.shared.song).1 = Ready::Soon(0.5);
        assert_eq!((frame(&mut k, file), frame(&mut k, page)), (sea(0), sea(0)));
        // the score lies over the end of a file, and in the place of a page
        lock(&k.shared.song).1 = Ready::Yes(song);
        k.finished = true;
        assert_eq!((frame(&mut k, file), frame(&mut k, page)), (("/v/a.mkv".into(), true, 0), sea(0)));
    }

    /// A song with four notes of a second each, from the second 5 on, and somebody who sings them
    /// all.
    pub(crate) fn sung_well() -> (Song, Vec<Sung>) {
        let notes: Vec<_> = (0..4).map(|i| melody::Note { start: 5.0 + i as f64, end: 5.9 + i as f64, semitone: 60 + i, sure: 1.0 }).collect();
        let sung = (0..900).map(|i| i as f64 * 0.01).map(|at| Sung { at, pitch: (at >= 5.0).then(|| 60.0 + (at - 5.0).floor() as f32), other: None, level: -20.0 }).collect();
        (Song { mask: Mask::flat(4, 0), melody: Melody { notes, step: 0.0116, level: vec![-20.0; 900], ..Melody::default() }, lines: vec![], pages: vec![] }, sung)
    }

    #[test]
    fn every_song_that_is_finished_keeps_its_score_once() {
        let folder = std::env::temp_dir().join(format!("ump-karaoke-finished-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut k = Karaoke::new(unsafe { Host::from_raw(std::ptr::null()) });
        k.scores = Scores::open(&folder).0;
        let (song, sung) = sung_well();
        *lock(&k.shared.song) = ("/m/a.flac".into(), Ready::Yes(Arc::new(song)));
        (k.open, k.on, k.begun, k.title, k.artist) = (true, true, true, "A".into(), "B".into());
        let frame = |k: &mut Karaoke, state: &str, at: f64, ended: bool| {
            let m = parse(&format!(r#"{{"event": "frame", "state": "{state}", "position": {at}, "duration": 10, "ended": {ended}, "song": {{"path": "/m/a.flac"}}}}"#)).unwrap();
            k.stage(&m).to_string()
        };
        let press = |k: &mut Karaoke, key: &str| k.input(&parse(&format!(r#"{{"key": "{key}", "value": true}}"#)).unwrap());
        let kept = |k: &Karaoke| k.scores.of(&k.entry()).iter().map(|s| (s.points, s.until, s.key)).collect::<Vec<_>>();
        // sung to its end
        *lock(&k.shared.sung) = sung.clone();
        frame(&mut k, "playing", 9.0, false);
        assert_eq!(kept(&k), []);
        let shown = frame(&mut k, "stopped", 10.0, true);
        assert!(shown.contains("Your first score for this song") && shown.contains(r#""scores""#), "{shown}");
        let first = kept(&k);
        assert!(first.len() == 1 && first[0].0 > 60.0 && first[0].1.is_none(), "{first:?}");
        // the player tells the end again before the next song: no other score
        k.follow = true;
        press(&mut k, "next");
        frame(&mut k, "stopped", 10.0, true);
        assert_eq!(kept(&k), first);
        // sung again, in another key, and ended after half of it
        press(&mut k, "again");
        frame(&mut k, "playing", 6.0, false);
        k.shared.key.store(-3, Ordering::Relaxed);
        *lock(&k.shared.sung) = sung;
        frame(&mut k, "playing", 7.2, false);
        press(&mut k, "finish");
        assert_eq!(kept(&k).len(), 2);
        assert_eq!((kept(&k)[1].1, kept(&k)[1].2), (Some(7.2), -3));
        assert!(frame(&mut k, "paused", 7.2, false).contains("Ended at 0:07"));
        // nothing was heard: there is nothing to keep
        press(&mut k, "again");
        frame(&mut k, "playing", 6.0, false);
        frame(&mut k, "stopped", 10.0, true);
        assert!(k.finished && kept(&k).len() == 2);
        // the panel with all of them opens and closes
        let open = |k: &mut Karaoke| frame(k, "stopped", 10.0, true).contains(r#"-list""#);
        assert!(!open(&mut k));
        press(&mut k, "scores");
        assert!(open(&mut k));
        press(&mut k, "scores-close");
        assert!(!open(&mut k));
        // they are there when the player starts again
        assert_eq!(Scores::open(&folder).0.of(&k.entry()).len(), 2);
        // a folder that cannot be written to
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, "").unwrap();
        press(&mut k, "again");
        frame(&mut k, "playing", 6.0, false);
        let (_, sung) = sung_well();
        *lock(&k.shared.sung) = sung;
        assert!(frame(&mut k, "stopped", 10.0, true).contains("could not be saved"));
        std::fs::remove_file(&folder).unwrap();
    }

    #[test]
    fn the_list_of_songs_opens_the_scores_of_one() {
        let mut k = Karaoke::new(unsafe { Host::from_raw(std::ptr::null()) });
        let of = |path: &str, title: &str| Entry { path: path.into(), title: title.into(), artist: "B".into(), duration: 200.0 };
        let (a, b) = (of("/m/a.flac", "A"), of("/m/b.flac", "B"));
        k.scores.add(Score { song: a.clone(), when: 1, points: 91.5, ..Score::default() }, &Judged::default()).unwrap();
        let frame = |k: &mut Karaoke| {
            let list = [&a, &b].map(|e| format!(r#"{{"path": "{}", "title": "{}", "artist": "B", "duration": 200}}"#, e.path, e.title)).join(", ");
            k.stage(&parse(&format!(r#"{{"event": "frame", "state": "stopped", "songs": {{"from": 0, "total": 2, "list": [{list}]}}}}"#)).unwrap()).to_string()
        };
        let press = |k: &mut Karaoke, key: &str| k.input(&parse(&format!(r#"{{"key": "{key}", "value": true}}"#)).unwrap());
        let shown = frame(&mut k);
        assert!(shown.contains("Best 91.500") && shown.contains(&a.scores_key()) && !shown.contains(&b.scores_key()), "{shown}");
        press(&mut k, &a.scores_key());
        assert!(k.choosing && k.looked_at == Some(a.clone()) && frame(&mut k).contains(r#"-list""#));
        press(&mut k, "scores-away");
        assert!(k.looked_at.is_none() && !frame(&mut k).contains(r#"-list""#));
    }

    /// Three songs, of which the first one is sung, with a player that does what it is asked for.
    pub(crate) fn evening(host: &ump_addon::UmpHost) -> (Karaoke, [Entry; 3]) {
        let songs = ["a", "b", "c"].map(|t| Entry { path: format!("/m/{t}.flac"), title: t.to_uppercase(), artist: "Band".into(), duration: 10.0 });
        let mut k = Karaoke::new(unsafe { Host::from_raw(host) });
        k.found = Some(Found { from: 0, total: 3, list: songs.to_vec() });
        *lock(&k.shared.song) = (songs[0].path.clone(), Ready::Yes(Arc::new(sung_well().0)));
        (k.open, k.on, k.begun, k.title, k.artist) = (true, true, true, "A".into(), "Band".into());
        (k, songs)
    }

    /// One picture of the song at `path`, and what the player was asked for.
    pub(crate) fn picture(k: &mut Karaoke, asked: &Asked, path: &str, state: &str, at: f64, ended: bool) -> (String, Vec<String>) {
        let m = parse(&format!(r#"{{"event": "frame", "state": "{state}", "position": {at}, "duration": 10, "ended": {ended}, "song": {{"path": "{path}"}}}}"#)).unwrap();
        let shown = k.stage(&m).to_string();
        (shown, std::mem::take(&mut lock(asked).2))
    }

    /// Lets the reserved song be ready (nothing can be prepared without its file).
    pub(crate) fn ready(k: &Karaoke) {
        lock(&k.shared.next).1 = Ready::Yes(Arc::new(sung_well().0));
    }

    #[test]
    fn reserved_songs_are_sung_one_after_the_other() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, b, c]) = evening(&host);
        let press = |k: &mut Karaoke, key: &str| k.input(&parse(&format!(r#"{{"key": "{key}", "value": true}}"#)).unwrap());
        for song in [&b, &c, &a] {
            press(&mut k, &song.reserve_key());
        }
        // (a second click takes it back)
        press(&mut k, &a.reserve_key());
        assert_eq!(k.queue.all().iter().map(|r| r.song.title.as_str()).collect::<Vec<_>>(), ["B", "C"]);
        // the next one is prepared while the first one is sung
        let shown = picture(&mut k, &asked, &a.path, "playing", 6.0, false).0;
        assert!(shown.contains("Reservations · 2") && !shown.contains("Next"), "{shown}");
        assert_eq!(lock(&k.shared.next).0, b.path);
        ready(&k);
        assert_eq!(picture(&mut k, &asked, &a.path, "playing", 7.0, false).1, [""; 0]);
        // when its last note is over, the next one is named
        assert!(picture(&mut k, &asked, &a.path, "playing", 9.95, false).0.contains("Next: B — Band"));
        // the score stays for a while, then the next song begins by itself
        let (shown, _) = picture(&mut k, &asked, &a.path, "stopped", 10.0, true);
        assert!(k.finished && shown.contains("Next song · 15") && shown.contains("Next: B — Band"), "{shown}");
        // (not while somebody looks at the reservations, for another song, or at the scores)
        for open in [|k: &mut Karaoke, on: bool| k.queued = on, |k: &mut Karaoke, on: bool| k.choosing = on, |k: &mut Karaoke, on: bool| k.looked_at = on.then(Entry::default)] {
            k.after = Some(Instant::now());
            open(&mut k, true);
            assert_eq!(picture(&mut k, &asked, &a.path, "stopped", 10.0, true).1, [""; 0]);
            open(&mut k, false);
            let left = k.left().unwrap();
            assert!((4.0..=5.0).contains(&left), "{left}");
        }
        k.after = Some(Instant::now());
        let (_, calls) = picture(&mut k, &asked, &a.path, "stopped", 10.0, true);
        assert!(calls.contains(&"play_song".to_string()) && !k.finished && k.after.is_none(), "{calls:?}");
        assert_eq!((lock(&k.shared.song).0.as_str(), k.title.as_str(), k.queue.all().len()), (b.path.as_str(), "B", 1));
        // and the one after it is prepared
        picture(&mut k, &asked, &b.path, "playing", 1.0, false);
        assert_eq!(lock(&k.shared.next).0, c.path);
        // the button of the score need not wait for it; one that is not ready yet is waited for
        press(&mut k, "finish");
        assert!(picture(&mut k, &asked, &b.path, "paused", 1.0, false).0.contains("Next song · 15"));
        press(&mut k, "next");
        assert_eq!((lock(&k.shared.song).0.as_str(), k.queue.is_empty(), k.finished), (c.path.as_str(), true, false));
        assert_eq!(lock(&k.shared.next).0, "");
        // one that cannot be sung does not hold up the others
        press(&mut k, &b.reserve_key());
        lock(&k.shared.song).1 = Ready::Not(T::TooLong);
        k.chosen = None;
        assert!(picture(&mut k, &asked, &c.path, "paused", 0.0, false).0.contains("cannot be sung"));
        assert!(picture(&mut k, &asked, &c.path, "paused", 0.0, false).0.contains("Next in 5 s: B — Band"));
        k.after = Some(Instant::now());
        picture(&mut k, &asked, &c.path, "paused", 0.0, false);
        assert_eq!(lock(&k.shared.song).0, b.path);
        // they are there as long as the player runs
        press(&mut k, &c.reserve_key());
        k.stage(&parse(r#"{"event": "closed"}"#).unwrap());
        assert_eq!((k.queue.all().len(), lock(&k.shared.next).0.as_str()), (1, ""));
    }

    #[test]
    fn a_song_that_was_just_chosen_has_its_own_length() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, mut b, _]) = evening(&host);
        b.duration = 200.0;
        k.choose(&b);
        // (the player still has the other one, of ten seconds)
        for (song, length) in [(&a, 200.0), (&b, 10.0)] {
            picture(&mut k, &asked, &song.path, "playing", 5.0, false);
            assert_eq!(k.duration, length);
        }
    }

    #[test]
    fn a_song_that_goes_on_is_not_ended_by_a_reservation() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, b, _]) = evening(&host);
        // one without notes has no score: ended by the user, the next one would come
        let song = Song { mask: Mask::flat(4, 0), melody: Melody::default(), lines: vec![], pages: vec![] };
        lock(&k.shared.song).1 = Ready::Yes(Arc::new(song));
        picture(&mut k, &asked, &a.path, "playing", 6.0, false);
        k.input(&parse(r#"{"key": "finish", "value": true}"#).unwrap());
        assert!(k.after.is_some() && !k.finished);
        // but it goes on
        picture(&mut k, &asked, &a.path, "playing", 6.1, false);
        assert!(k.after.is_none());
        k.queue.add(b, "", false);
        assert!(!picture(&mut k, &asked, &a.path, "playing", 6.2, false).0.contains("Next in"));
        assert!(picture(&mut k, &asked, &a.path, "stopped", 10.0, true).0.contains("Next in 5 s"));
    }

    #[test]
    fn several_songs_of_the_library_are_reserved() {
        let asked = Asked::default();
        let host = player(&asked);
        let mut k = Karaoke::new(unsafe { Host::from_raw(&host) });
        let songs = ["a", "b", "c"].map(|t| format!(r#"{{"path": "/m/{t}.flac", "title": "{t}", "artist": "Band", "duration": 200}}"#)).join(", ");
        let answer = k.handle(&format!(r#"{{"type": "command", "id": "sing", "songs": [{songs}]}}"#)).unwrap();
        assert_eq!(answer, r#"{"stage":true,"play":["/m/a.flac"]}"#);
        assert_eq!(k.queue.all().iter().map(|r| r.song.name()).collect::<Vec<_>>(), ["b — Band", "c — Band"]);
        // the list does not lie over the song that was asked for
        picture(&mut k, &asked, "/m/a.flac", "playing", 0.0, false);
        assert!(!k.choosing && lock(&k.shared.song).0 == "/m/a.flac");
        assert!(k.handle(r#"{"type": "command", "id": "sing", "songs": []}"#).is_none());
    }

    #[test]
    fn the_first_reserved_song_waits_below_the_list() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, b, _]) = evening(&host);
        k.queue.add(b, "Phone", false);
        k.choosing = true;
        // (a song that rests comes first)
        k.resting = true;
        let shown = picture(&mut k, &asked, &a.path, "paused", 5.0, false).0;
        assert!(shown.contains(r#""back""#) && !shown.contains("Sing now"), "{shown}");
        k.finished = true;
        k.after = Some(Instant::now());
        assert!(picture(&mut k, &asked, &a.path, "stopped", 10.0, true).0.contains("Sing now"));
        // nothing was sung yet: the player's own song is there only when none is reserved
        *lock(&k.shared.song) = (String::new(), Ready::No);
        (k.finished, k.after) = (false, None);
        assert!(picture(&mut k, &asked, "/m/x.flac", "playing", 5.0, false).0.contains("Sing now"));
        // the panel has a way to take them back
        k.input(&parse(r#"{"key": "reservations", "value": true}"#).unwrap());
        let (shown, _) = picture(&mut k, &asked, "/m/x.flac", "playing", 5.0, false);
        assert!(shown.contains("Band · Phone") && shown.contains(r#""drop:1""#), "{shown}");
        k.input(&parse(r#"{"key": "drop:1", "value": true}"#).unwrap());
        let (shown, _) = picture(&mut k, &asked, "/m/x.flac", "playing", 5.0, false);
        assert!(shown.contains("No songs are reserved.") && shown.contains(r#""current""#), "{shown}");
    }

    /// Sing again on the score: the player still tells the song's end until it plays again.
    #[test]
    fn singing_again_after_the_end_begins_the_song() {
        let mut k = Karaoke::new(unsafe { Host::from_raw(std::ptr::null()) });
        let melody = Melody { notes: vec![melody::Note { start: 5.0, end: 6.0, semitone: 60, sure: 1.0 }], ..Melody::default() };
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

    /// One picture on a phone: what it tells the player besides the shapes, and the shapes.
    fn on_a_phone(k: &mut Karaoke, more: &str) -> (String, String) {
        let v = k.stage(&parse(&format!(r#"{{"event": "frame", "width": 412, "height": 880, "duration": 10, {more}}}"#)).unwrap());
        let mut stage = v.get("stage").unwrap().clone();
        let Value::Obj(all) = &mut stage else { panic!() };
        let i = all.iter().position(|(key, _)| key == "shapes").unwrap();
        let shapes = all.remove(i).1.to_string();
        (stage.to_string(), shapes)
    }

    /// The list, a song sung on the phone, and its score; the phone's back gesture goes the same way
    /// back.
    #[test]
    fn a_song_is_chosen_and_sung_on_a_phone() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, b, _]) = evening(&host);
        (k.on_phone, k.open, k.on, k.begun) = (true, false, false, false);
        *lock(&k.shared.song) = (String::new(), Ready::No);
        let press = |k: &mut Karaoke, key: &str| {
            k.input(&parse(&format!(r#"{{"key": "{key}", "value": true}}"#)).unwrap());
            std::mem::take(&mut lock(&asked).2)
        };
        let has = |told: &str, what: &str| told.contains(what);
        let (still, found) = (r#""state": "stopped""#, r#""state": "stopped", "songs": {"query": "", "from": 0, "total": 1, "list": [{"path": "/m/a.flac", "title": "A", "artist": "Band", "duration": 10}]}"#);
        // the songs come with the next picture, which is there soon; then nothing moves
        let (told, _) = on_a_phone(&mut k, still);
        assert!(has(&told, r#""every":0.05"#) && has(&told, r#""find""#), "{told}");
        // (on the list the gesture leaves Karaoke)
        assert!(!has(&told, r#""back""#) && !has(&told, "awake"), "{told}");
        let (told, shown) = on_a_phone(&mut k, found);
        assert!(has(&told, r#""every":0.5"#) && has(&shown, &a.key()), "{told}");
        // the box to search in is emptied: another one, as it keeps what is typed
        k.input(&parse(r#"{"key": "query", "value": "abc"}"#).unwrap());
        let (told, shown) = on_a_phone(&mut k, found);
        assert!(has(&told, r#""query":"abc""#) && has(&told, r#""every":0.05"#) && has(&shown, r#""clear""#), "{told}");
        press(&mut k, "clear");
        let (told, shown) = on_a_phone(&mut k, still);
        assert!(has(&told, r#""query":"""#) && has(&shown, r#""query:1""#) && !has(&shown, r#""query""#), "{shown}");
        k.input(&parse(r#"{"key": "query:1", "value": "x"}"#).unwrap());
        assert_eq!(std::mem::take(&mut k.query), "x");
        // the reservations take the list's place, and the gesture goes back to it
        press(&mut k, "reservations");
        let (told, shown) = on_a_phone(&mut k, found);
        assert!(has(&told, r#""back":"leave""#) && has(&shown, "No songs are reserved."), "{shown}");
        press(&mut k, "leave");
        assert!(!k.queued && k.choosing);
        // a song is chosen: the user is asked for the microphone now, and only then
        assert!(!k.on);
        press(&mut k, &a.key());
        assert!(!k.choosing && k.on && k.mic.is_some());
        let (told, shown) = on_a_phone(&mut k, still);
        assert!(has(&told, r#""awake":true"#) && has(&told, r#""every":0.2"#) && has(&told, r#""back":"leave""#), "{told}");
        assert!(has(&shown, "headphones") && !has(&shown, r#""setup""#), "{shown}");
        // it is ready, begins, and is sung
        lock(&k.shared.song).1 = Ready::Yes(Arc::new(sung_well().0));
        std::mem::take(&mut lock(&asked).2);
        on_a_phone(&mut k, still);
        assert!(lock(&asked).2.contains(&"play_song".to_string()));
        let sings = |at: f64| format!(r#""state": "playing", "position": {at}, "song": {{"path": "/m/a.flac"}}"#);
        let (told, shown) = on_a_phone(&mut k, &sings(6.0));
        assert!(has(&told, r#""awake":true"#) && has(&told, r#""every":0.033"#) && has(&told, r#""back":"leave""#), "{told}");
        assert!(["choose", "reservations", "setup", "close", "seek", "play", "again", "down", "up", "singer", "finish"].iter().all(|key| has(&shown, &format!(r#""key":"{key}""#))), "{shown}");
        // paused, the display may go off
        let (told, _) = on_a_phone(&mut k, r#""state": "paused", "position": 6.0, "song": {"path": "/m/a.flac"}"#);
        assert!(has(&told, r#""awake":false"#) && has(&told, r#""every":0.5"#), "{told}");
        // the settings lie over the song; the gesture closes them first
        press(&mut k, "setup");
        let (_, shown) = on_a_phone(&mut k, &sings(6.1));
        assert!(["vocals", "natural", "singer-on", "setup-close"].iter().all(|key| has(&shown, &format!(r#""key":"{key}""#))) && !has(&shown, "mic:") && !has(&shown, r#""key":"myself""#), "{shown}");
        press(&mut k, "singer-on");
        assert_eq!(k.settings.vocals, 100.0);
        assert_eq!(press(&mut k, "leave"), [""; 0]);
        assert!(!k.setup && !k.choosing);
        // then it goes to the list, and the song rests
        assert_eq!(press(&mut k, "leave"), ["pause"]);
        assert!(k.choosing);
        press(&mut k, "back");
        // its score, with the reserved song that follows
        assert!(k.queue.add(b, "", false));
        on_a_phone(&mut k, &sings(7.0));
        *lock(&k.shared.sung) = sung_well().1;
        let end = r#""state": "stopped", "position": 10.0, "ended": true, "song": {"path": "/m/a.flac"}"#;
        let (told, shown) = on_a_phone(&mut k, end);
        assert!(k.finished && has(&told, r#""awake":true"#) && has(&told, r#""every":0.2"#), "{told}");
        assert!(has(&shown, "Next song · 15") && has(&shown, r#""key":"scores""#) && !has(&shown, r#""key":"seek""#), "{shown}");
        press(&mut k, "scores");
        assert!(has(&on_a_phone(&mut k, end).1, "scores-close"));
        press(&mut k, "leave");
        assert!(k.looked_at.is_none() && k.finished);
        press(&mut k, "leave");
        assert!(k.choosing);
    }

    /// What a computer has and a phone has not: a list of microphones and outputs, one's own voice,
    /// a background, and the page of a linked video.
    #[test]
    fn a_phone_is_asked_for_nothing_it_does_not_have() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, ..]) = evening(&host);
        let keys = |k: &Karaoke| {
            let info = parse(&k.info()).unwrap();
            assert_eq!(info.get("phone").and_then(Value::as_bool), Some(true));
            info.get("settings").unwrap().as_array().iter().map(|s| s.str_of("key").to_string()).collect::<Vec<_>>()
        };
        assert_eq!(keys(&k), ["vocals", "natural", "microphone", "myself", "background"]);
        k.on_phone = true;
        assert_eq!(keys(&k), ["vocals", "natural"]);
        // the player says that the microphone is not allowed: the page has a button that asks for it
        k.mic = Some(Mic::open("", "", 0.0, || May::NotYet, |_| None, None, |_, _| {}));
        for _ in 0..100 {
            if k.mic.as_ref().unwrap().trouble() == Trouble::NotYet {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let sings = format!(r#""state": "playing", "position": 6.0, "song": {{"path": "{}"}}, "video": "ready""#, a.path);
        let (_, shown) = on_a_phone(&mut k, &sings);
        assert!(shown.contains(r#""key":"allow""#) && !shown.contains(r#""kind":"video""#), "{shown}");
        std::mem::take(&mut lock(&asked).2);
        k.input(&parse(r#"{"key": "allow", "value": true}"#).unwrap());
        assert_eq!(std::mem::take(&mut lock(&asked).2), ["microphone"]);
        // (nothing lists the devices there)
        k.input(&parse(r#"{"key": "setup", "value": true}"#).unwrap());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(std::mem::take(&mut lock(&asked).2), [""; 0]);
    }

    /// A song without synced lyrics is sung without words, and says where they are to be got: in
    /// its menu, on a phone under Properties there, and never here for another computer's song.
    #[test]
    fn a_song_without_words_says_where_to_get_them() {
        let asked = Asked::default();
        let host = player(&asked);
        let (mut k, [a, ..]) = evening(&host);
        let far = "http://127.0.0.1:5000/media/x.flac";
        for (path, on_phone, why) in [(a.path.as_str(), false, T::NoLyrics), (&a.path, true, T::PhoneNoLyrics), (far, true, T::FarNoLyrics), (far, false, T::FarNoLyrics)] {
            let mut song = sung_well().0;
            song.lines.clear();
            *lock(&k.shared.song) = (path.to_string(), Ready::Yes(Arc::new(song)));
            k.on_phone = on_phone;
            let (_, shown) = on_a_phone(&mut k, &format!(r#""state": "playing", "position": 6.0, "song": {{"path": "{path}"}}"#));
            assert!(shown.contains(k.t(why)), "{path} on a phone: {on_phone}: {shown}");
        }
    }

    #[test]
    fn a_phone_hears_nothing_while_nobody_looks_or_it_is_not_allowed() {
        let says = |answer: &str| Some(answer.to_string());
        assert_eq!(allowed(Duration::ZERO, || says(r#"{"allowed": true}"#)), May::Listen);
        assert_eq!(allowed(Duration::ZERO, || says(r#"{"allowed": false}"#)), May::NotYet);
        // (a player that does not know the question, or is about to close)
        assert_eq!(allowed(Duration::ZERO, || says(r#"{"error": "unknown"}"#)), May::Listen);
        assert_eq!(allowed(Duration::ZERO, || None), May::Listen);
        assert_eq!(allowed(AWAY * 2, || panic!("nobody looks at it")), May::Wait);
    }
}
