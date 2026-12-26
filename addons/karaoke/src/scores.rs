//! The scores that are kept: every song sung and scored is one line of JSON in a file of the
//! add-on's own, `scores.jsonl`.  Lines are only ever added to it, so nothing that is in it can
//! be lost while another score is kept.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, TimeZone};
use ump_addon::json::{obj, parse, Value};

use crate::look::Entry;
use crate::score::{Judged, Technique};

const FILE: &str = "scores.jsonl";

/// A song that was moved, or is there twice, is known by its name, and by lasting as long as
/// before within this many seconds.
const SAME_S: f64 = 3.0;

/// A song that was sung and scored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub song: Entry,
    /// seconds since 1970
    pub when: i64,
    pub points: f64,
    pub key: i32,
    /// the second of the song at which it was ended although there was more to sing
    pub until: Option<f64>,
}

impl Score {
    pub fn new(song: Entry, judged: &Judged, key: i32, until: Option<f64>) -> Score {
        let when = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Score { song, when, points: thousandths(judged.total), key, until }
    }

    fn read(v: &Value) -> Option<Score> {
        let number = |k: &str| v.get(k).and_then(Value::as_f64);
        Some(Score { song: Entry::read(v), when: number("when")? as i64, points: number("points")?, key: number("key").unwrap_or(0.0) as i32, until: number("until") })
    }

    /// What is written: the parts of the score too, and the version that counted it, since
    /// another one may count otherwise.
    fn json(&self, judged: &Judged) -> Value {
        let part = |v: f32| Value::Num(thousandths(v));
        let count = |t: Technique| Value::Num(judged.count(t) as f64);
        obj(vec![
            ("when", (self.when as f64).into()),
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("path", self.song.path.as_str().into()),
            ("title", self.song.title.as_str().into()),
            ("artist", self.song.artist.as_str().into()),
            ("duration", self.song.duration.into()),
            ("points", self.points.into()),
            ("pitch", part(judged.pitch)),
            ("timing", part(judged.timing)),
            ("steadiness", part(judged.steady)),
            ("expression", part(judged.expression)),
            ("technique", part(judged.technique)),
            ("scoops", count(Technique::Scoop)),
            ("kobushi", count(Technique::Kobushi)),
            ("falls", count(Technique::Fall)),
            ("vibrato", count(Technique::Vibrato)),
            ("key", (self.key as f64).into()),
            ("until", self.until.map_or(Value::Null, Value::from)),
        ])
    }

    /// The day and the time it was sung at, as the computer's clock told them.
    pub fn moment(&self, ja: bool) -> (String, String) {
        Local.timestamp_opt(self.when, 0).earliest().map(|t| told(&t, ja)).unwrap_or_default()
    }
}

fn told<Z: TimeZone>(t: &DateTime<Z>, ja: bool) -> (String, String)
where
    Z::Offset: std::fmt::Display,
{
    (t.format(if ja { "%Y年%-m月%-d日" } else { "%b %-d, %Y" }).to_string(), t.format("%H:%M").to_string())
}

fn thousandths(v: f32) -> f64 {
    (v as f64 * 1000.0).round() / 1000.0
}

/// The best of these scores: the highest one of a song that was sung to its end.
pub fn best<'a>(scores: &[&'a Score]) -> Option<&'a Score> {
    scores.iter().copied().filter(|s| s.until.is_none()).reduce(|a, b| if b.points > a.points { b } else { a })
}

/// All scores that are kept.
#[derive(Default)]
pub struct Scores {
    /// None: they are only remembered (the add-on has not started)
    file: Option<PathBuf>,
    all: Vec<Score>,
    /// the numbers of a song's scores, by its path and by its name
    paths: HashMap<String, Vec<usize>>,
    names: HashMap<String, Vec<usize>>,
}

impl Scores {
    /// Those kept in this folder so far, and why they could not be read.
    pub fn open(folder: &Path) -> (Scores, io::Result<()>) {
        let file = folder.join(FILE);
        let read = std::fs::read(&file);
        let mut s = Scores { file: Some(file), ..Scores::default() };
        let done = match read {
            Ok(text) => {
                // (a line that is no score stays in the file as it is)
                for line in text.split(|b| *b == b'\n') {
                    if let Some(score) = std::str::from_utf8(line).ok().and_then(parse).as_ref().and_then(Score::read) {
                        s.remember(score);
                    }
                }
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        (s, done)
    }

    /// Keeps a score.  Where it cannot be written, it is known until the player closes.
    pub fn add(&mut self, score: Score, judged: &Judged) -> io::Result<()> {
        let line = score.json(judged).to_string();
        self.remember(score);
        let Some(file) = &self.file else { return Ok(()) };
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut f = OpenOptions::new().read(true).append(true).create(true).open(file)?;
        // (a line that a crash cut off must not take this one with it)
        let mut last = *b"\n";
        if f.seek(SeekFrom::End(0))? > 0 {
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
        }
        let begin = if last == *b"\n" { "" } else { "\n" };
        f.write_all(format!("{begin}{line}\n").as_bytes())
    }

    fn remember(&mut self, score: Score) {
        let number = self.all.len();
        if !score.song.path.is_empty() {
            self.paths.entry(score.song.path.clone()).or_default().push(number);
        }
        if let Some(name) = name(&score.song) {
            self.names.entry(name).or_default().push(number);
        }
        self.all.push(score);
    }

    /// The scores of a song, the oldest first.
    pub fn of(&self, song: &Entry) -> Vec<&Score> {
        let named = name(song).and_then(|n| self.names.get(&n)).into_iter().flatten().filter(|i| (self.all[**i].song.duration - song.duration).abs() <= SAME_S);
        let mut numbers: Vec<usize> = self.paths.get(&song.path).into_iter().flatten().chain(named).copied().collect();
        numbers.sort_unstable();
        numbers.dedup();
        numbers.into_iter().map(|i| &self.all[i]).collect()
    }
}

/// What a song is called, however it is written (None: not enough to know it by).
fn name(song: &Entry) -> Option<String> {
    let (title, artist) = (song.title.trim().to_lowercase(), song.artist.trim().to_lowercase());
    (!title.is_empty() && !artist.is_empty()).then(|| format!("{title}\n{artist}"))
}

/// The folder for the add-on's own files, for a player before 2.56, which does not tell it: the
/// same one, inside the player's add-ons folder (`addons::folder()` there).
pub fn folder() -> Option<PathBuf> {
    folder_from(&|k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from))
}

fn folder_from(var: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let data = || {
        if cfg!(windows) {
            Some(var("LOCALAPPDATA").or_else(|| Some(var("USERPROFILE")?.join("AppData").join("Local")))?.join("RealHiRes"))
        } else if cfg!(target_os = "macos") {
            Some(var("HOME")?.join("Library").join("Application Support").join("RealHiRes"))
        } else {
            Some(var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local").join("share")))?.join("realhires"))
        }
    };
    let beside = || var("REALHIRES_PLAYER").and_then(|p| Some(p.parent()?.to_path_buf()));
    let addons = var("REALHIRES_ADDONS").or_else(|| Some(beside().or_else(data)?.join("addons")))?;
    Some(addons.join("data").join("ump.karaoke"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn song(path: &str, title: &str, duration: f64) -> Entry {
        Entry { path: path.into(), title: title.into(), artist: "松原みき".into(), duration }
    }

    fn judged(total: f32) -> Judged {
        Judged { total, pitch: 0.8126, marks: vec![(Technique::Vibrato, 3.0), (Technique::Vibrato, 9.0), (Technique::Fall, 12.0)], ..Judged::default() }
    }

    /// A folder of the test's own, which goes away with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let f = std::env::temp_dir().join(format!("ump-karaoke-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&f);
            Folder(f)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn points(s: &Scores, song: &Entry) -> Vec<f64> {
        s.of(song).iter().map(|s| s.points).collect()
    }

    #[test]
    fn scores_are_kept_line_by_line() {
        let folder = Folder::new("lines");
        let door = song("/m/真夜中の\"ドア\".flac", "真夜中のドア", 313.2);
        let (mut s, read) = Scores::open(&folder.0);
        assert!(read.is_ok() && s.of(&door).is_empty() && !folder.0.exists());
        s.add(Score::new(door.clone(), &judged(88.12), 0, None), &judged(88.12)).unwrap();
        s.add(Score::new(door.clone(), &judged(92.431), -2, Some(80.4)), &judged(92.431)).unwrap();
        let file = folder.0.join(FILE);
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        let first = parse(text.lines().next().unwrap()).unwrap();
        let of = |k: &str| first.get(k).and_then(Value::as_f64).unwrap();
        assert_eq!((of("points"), of("pitch"), of("vibrato"), of("falls"), of("scoops")), (88.12, 0.813, 2.0, 1.0, 0.0));
        assert_eq!((first.str_of("version"), first.get("until")), (env!("CARGO_PKG_VERSION"), Some(&Value::Null)));
        // the same after the player was closed
        let (again, read) = Scores::open(&folder.0);
        assert!(read.is_ok());
        assert_eq!(again.all, s.all);
        assert_eq!((again.all[1].key, again.all[1].until, &again.all[1].song), (-2, Some(80.4), &door));
        assert!((SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64 - again.all[1].when).abs() < 60);
        // what is in the file stays as it is: a line that was cut off, one of another kind
        let broken = format!("{text}{{\"a\": 1}}\n\n{{\"when\": 5, \"poi");
        std::fs::write(&file, &broken).unwrap();
        let (mut s, read) = Scores::open(&folder.0);
        assert!(read.is_ok());
        assert_eq!(points(&s, &door), [88.12, 92.431]);
        s.add(Score::new(door.clone(), &judged(70.0), 0, None), &judged(70.0)).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().starts_with(&format!("{broken}\n{{")));
        assert_eq!(points(&Scores::open(&folder.0).0, &door), [88.12, 92.431, 70.0]);
    }

    #[test]
    fn a_score_that_cannot_be_written_is_told_and_remembered() {
        let folder = Folder::new("wall");
        std::fs::write(&folder.0, "a file where the folder should be").unwrap();
        let (mut s, _) = Scores::open(&folder.0);
        let a = song("/m/a.flac", "A", 200.0);
        assert!(s.add(Score::new(a.clone(), &judged(81.0), 0, None), &judged(81.0)).is_err());
        assert_eq!(points(&s, &a), [81.0]);
        std::fs::remove_file(&folder.0).unwrap();
        // nowhere to keep them: nothing is written, and nothing is wrong
        assert!(Scores::default().add(Score::new(a, &judged(81.0), 0, None), &judged(81.0)).is_ok());
    }

    #[test]
    fn a_song_that_was_moved_keeps_its_scores() {
        let mut s = Scores::default();
        let mut add = |song: &Entry, total: f32| s.add(Score::new(song.clone(), &judged(total), 0, None), &judged(total)).unwrap();
        let door = song("/m/door.flac", "Stay With Me", 313.2);
        add(&door, 80.0);
        add(&song("/m/door.flac", "", 0.0), 81.0);
        add(&song("/other/door.mp3", "STAY with me ", 312.1), 82.0);
        // another recording of it, and a song whose tags say nothing
        add(&song("/m/live.flac", "Stay With Me", 401.0), 83.0);
        add(&Entry { path: "/m/1.flac".into(), title: "Track 1".into(), duration: 313.0, ..Entry::default() }, 84.0);
        assert_eq!(points(&s, &door), [80.0, 81.0, 82.0]);
        assert_eq!(points(&s, &song("/new/place.flac", "Stay With Me", 313.2)), [80.0, 82.0]);
        assert_eq!(points(&s, &song("/new/live.flac", "Stay With Me", 401.5)), [83.0]);
        assert_eq!(points(&s, &Entry { path: "/m/2.flac".into(), title: "Track 1".into(), duration: 313.0, ..Entry::default() }), [0.0; 0]);
    }

    #[test]
    fn the_best_score_is_of_a_whole_song() {
        let of = |points: f64, until: Option<f64>, when: i64| Score { points, until, when, ..Score::default() };
        let all = [of(80.0, None, 1), of(95.0, Some(60.0), 2), of(88.5, None, 3), of(88.5, None, 4), of(70.0, None, 5)];
        let all: Vec<&Score> = all.iter().collect();
        assert_eq!(best(&all).map(|s| s.when), Some(3));
        assert_eq!(best(&all[1..2]), None);
        assert_eq!(best(&[]), None);
    }

    #[test]
    fn a_moment_is_told_as_the_language_does() {
        let t = FixedOffset::east_opt(9 * 3600).unwrap().timestamp_opt(1_798_245_048, 0).unwrap();
        assert_eq!(told(&t, false), ("Dec 26, 2026".into(), "09:30".into()));
        assert_eq!(told(&t, true), ("2026年12月26日".into(), "09:30".into()));
        assert!(!Score::default().moment(false).0.is_empty());
    }

    #[test]
    fn the_folder_is_the_one_the_player_will_tell() {
        let of = |vars: &'static [(&str, &str)]| folder_from(&|k| vars.iter().find(|v| v.0 == k).map(|v| PathBuf::from(v.1)));
        let inside = |p: &str| Some(PathBuf::from(p).join("data").join("ump.karaoke"));
        assert_eq!(of(&[("REALHIRES_ADDONS", "/a"), ("REALHIRES_PLAYER", "/p/player.json"), ("HOME", "/h")]), inside("/a"));
        assert_eq!(of(&[("REALHIRES_PLAYER", "/p/player.json"), ("HOME", "/h")]), inside("/p/addons"));
        let home: &[(&str, &str)] = &[("HOME", "/h"), ("LOCALAPPDATA", "/l")];
        let usual = if cfg!(windows) {
            "/l/RealHiRes/addons"
        } else if cfg!(target_os = "macos") {
            "/h/Library/Application Support/RealHiRes/addons"
        } else {
            "/h/.local/share/realhires/addons"
        };
        assert_eq!(of(home), inside(usual));
        assert_eq!(of(&[]), None);
    }
}
