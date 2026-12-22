//! **DJ transition**, an add-on for Universal Music Player (2.41): choose the song to go over to,
//! the second at which the song playing is left and the second at which the other one comes in,
//! as on a DJ's two decks.  Both songs are heard while they blend.
//!
//! Its window (Settings → Add-ons → Open…, or **DJ transition to this song…** in a song's menu)
//! is drawn by the player from the description in `Dj::window()`, the blend is played by the
//! player too (its request `transition`); `docs/components.md` describes both.

use ump_addon::json::{self, obj, Value};
use ump_addon::{export_addon, Addon, Host};

/// The first player with windows and transitions for add-ons.
const NEEDS: (u32, u32) = (2, 41);
/// How long the songs blend unless the user says otherwise, and at most (seconds).
const FADE: f64 = 8.0;
const LONGEST: f64 = 30.0;

/// A song as the player describes it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Song {
    path: String,
    title: String,
    duration: f64,
}

impl Song {
    fn read(v: Option<&Value>) -> Option<Song> {
        let v = v?;
        let path = v.str_of("path").to_string();
        let duration = v.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        (!path.is_empty()).then(|| Song { path, title: v.str_of("title").to_string(), duration })
    }
}

struct Dj {
    host: Host,
    ja: bool,
    /// the player's version, when it is too old
    too_old: Option<String>,
    /// the song playing and the one to go over to
    playing: Option<Song>,
    next: Option<Song>,
    /// the seconds at which the one is left and the other comes in, and how long they blend
    leave: f64,
    enter: f64,
    fade: f64,
    /// the transition is set in the player
    set: bool,
    /// what happened last, and whether it is a problem
    status: Option<(String, bool)>,
}

impl Dj {
    fn new(host: Host) -> Dj {
        let mut dj = Dj {
            host,
            ja: false,
            too_old: None,
            playing: None,
            next: None,
            leave: 0.0,
            enter: 0.0,
            fade: FADE,
            set: false,
            status: None,
        };
        dj.read_language();
        dj
    }

    fn ask(&self, call: &str) -> Option<Value> {
        self.host.call(&obj(vec![("call", call.into())]).to_string()).and_then(|a| json::parse(&a))
    }

    fn read_language(&mut self) {
        if let Some(v) = self.ask("version") {
            self.ja = v.str_of("language") == "ja";
        }
    }

    fn t(&self, en: &str, ja: &str) -> String {
        if self.ja { ja } else { en }.to_string()
    }

    /// The song playing is `song` now: its end is where it is left unless the user says otherwise.
    fn now_playing(&mut self, song: Option<Song>) {
        if song.as_ref().map(|s| &s.path) == self.playing.as_ref().map(|s| &s.path) {
            return;
        }
        self.leave = song.as_ref().map_or(0.0, |s| (s.duration - self.fade).max(0.0));
        self.playing = song;
        self.set = false;
        self.status = None;
    }

    /// The window opens: what plays now, and the player's language, may have changed since.
    fn open(&mut self, next: Option<Song>) -> Value {
        self.read_language();
        if let Some(now) = self.ask("now_playing") {
            self.now_playing(Song::read(now.get("song")));
        }
        if !self.set {
            self.status = None;
        }
        if let Some(next) = next {
            self.choose(next);
        }
        self.window()
    }

    /// The other song is `song`, from its beginning.
    fn choose(&mut self, song: Song) {
        if self.next.as_ref() != Some(&song) {
            self.next = Some(song);
            self.enter = 0.0;
            self.changed();
        }
    }

    /// The request for the transition as the window shows it.
    fn request(&self) -> Option<Value> {
        let (playing, next) = (self.playing.as_ref()?, self.next.as_ref()?);
        Some(obj(vec![
            ("call", "transition".into()),
            ("path", next.path.as_str().into()),
            ("at", Value::Num(self.leave)),
            ("from", Value::Num(self.enter)),
            ("fade", Value::Num(self.fade)),
            ("leaving", playing.path.as_str().into()),
        ]))
    }

    fn send(&self) {
        if let Some(r) = self.request() {
            self.host.call(&r.to_string());
        }
    }

    /// Something was changed: a transition that is set follows it.
    fn changed(&mut self) {
        self.status = None;
        if self.set {
            self.send();
        }
    }

    fn input(&mut self, key: &str, value: Option<&Value>) -> Value {
        let number = value.and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0);
        match (key, number) {
            ("next", _) => {
                if let Some(song) = Song::read(value) {
                    self.choose(song);
                }
            }
            ("leave", Some(n)) => {
                self.leave = n;
                self.changed();
            }
            ("enter", Some(n)) => {
                self.enter = n;
                self.changed();
            }
            ("fade", Some(n)) => {
                self.fade = n.min(LONGEST);
                self.changed();
            }
            ("set", _) => self.send(),
            ("cancel", _) => {
                self.ask("cancel_transition");
            }
            _ => {}
        }
        self.window()
    }

    /// The player says how the transition goes.
    fn transition(&mut self, state: &str, song: Option<Song>, error: &str) {
        let title = song.as_ref().map(|s| s.title.clone()).unwrap_or_default();
        if state == "started" {
            self.now_playing(song);
        }
        self.set = state == "set";
        self.status = match state {
            "started" => {
                self.next = None;
                self.enter = 0.0;
                Some((if self.ja { format!("「{title}」に切り替わりました。") } else { format!("“{title}” is playing now.") }, false))
            }
            "cancelled" => Some((self.t("The transition was cancelled.", "切り替えを取り消しました。"), false)),
            "refused" | "failed" => Some((error.to_string(), true)),
            _ => None,
        };
    }

    fn status_line(&self) -> (String, bool) {
        if let Some(s) = &self.status {
            return s.clone();
        }
        let text = match (&self.playing, &self.next) {
            (None, _) => self.t("Play a song first: the transition starts from it.", "まず曲を再生してください。その曲から切り替えます。"),
            (_, None) => self.t("Choose the song to go over to.", "切り替え先の曲を選んでください。"),
            (_, Some(next)) if self.set => {
                let (leave, enter, title) = (clock(self.leave), clock(self.enter), &next.title);
                if self.ja {
                    format!("設定しました。{leave}で「{title}」の{enter}に切り替わります。")
                } else {
                    format!("Set: at {leave} the player goes over to “{title}” from {enter}.")
                }
            }
            _ => self.t(
                "Move the markers or type the seconds, then press Set transition.",
                "マーカーを動かすか秒数を入力してから「切り替えを設定」を押してください。",
            ),
        };
        (text, false)
    }

    fn window(&self) -> Value {
        let text = |text: String, style: &str| obj(vec![("kind", "text".into()), ("text", text.into()), ("style", style.into())]);
        let song = |key: &str, song: &Option<Song>, empty: String, choose: String| {
            let path = song.as_ref().map_or(Value::Null, |s| s.path.as_str().into());
            obj(vec![("kind", "song".into()), ("key", key.into()), ("song", path), ("empty", empty.into()), ("choose", choose.into())])
        };
        let wave = |key: &str, song: &Song, label: String, value: f64, fade: &str| {
            obj(vec![
                ("kind", "waveform".into()),
                ("key", key.into()),
                ("song", song.path.as_str().into()),
                ("label", label.into()),
                ("value", Value::Num(value)),
                ("length", Value::Num(self.fade)),
                ("fade", fade.into()),
            ])
        };
        let mut c = vec![text(self.t("Playing now", "再生中の曲"), "heading")];
        c.push(song("playing", &self.playing, self.t("Nothing is playing", "再生中の曲はありません"), String::new()));
        if let Some(s) = &self.playing {
            c.push(wave("leave", s, self.t("Leave it at", "切り替えを始める位置"), self.leave, "out"));
        }
        c.push(text(self.t("Next song", "次の曲"), "heading"));
        c.push(song("next", &self.next, self.t("No song chosen yet", "まだ選ばれていません"), self.t("Choose a song…", "曲を選ぶ…")));
        if let Some(s) = &self.next {
            c.push(wave("enter", s, self.t("Come in at", "再生を始める位置"), self.enter, "in"));
        }
        c.push(obj(vec![
            ("kind", "number".into()),
            ("key", "fade".into()),
            ("label", self.t("Blend over", "重ねる長さ").into()),
            ("value", Value::Num(self.fade)),
            ("min", Value::Num(0.0)),
            ("max", Value::Num(LONGEST)),
            ("unit", self.t("seconds", "秒").into()),
        ]));
        let (line, problem) = self.status_line();
        c.push(text(line, if problem { "error" } else { "weak" }));
        let button = |key: &str, title: String, on: bool| obj(vec![("key", key.into()), ("title", title.into()), ("on", Value::Bool(on))]);
        let ready = self.playing.is_some() && self.next.is_some() && !self.set;
        c.push(obj(vec![
            ("kind", "buttons".into()),
            (
                "buttons",
                Value::Arr(vec![
                    button("set", self.t("Set transition", "切り替えを設定"), ready),
                    button("cancel", self.t("Cancel transition", "切り替えを取り消す"), self.set),
                ]),
            ),
        ]));
        obj(vec![("window", obj(vec![("title", self.t("DJ transition", "DJトランジション").into()), ("controls", Value::Arr(c))]))])
    }
}

/// 83.4 as 1:23.4.
fn clock(second: f64) -> String {
    let tenths = (second * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// Whether the player's version `v` has what this add-on needs.
fn new_enough(v: &str) -> bool {
    let mut parts = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= NEEDS
}

impl Addon for Dj {
    fn info(&self) -> String {
        obj(vec![
            ("id", "ump.dj-transition".into()),
            ("name", self.t("DJ transition", "DJトランジション").into()),
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("author", "Universal Music Player".into()),
            (
                "description",
                self.t(
                    "Go over to another song like on a DJ's decks: choose the song, the second at which the song playing is left, the second at which the next one comes in, and how long they blend.",
                    "DJのように別の曲へ切り替えます。次の曲、再生中の曲を離れる秒数、次の曲が始まる秒数、2曲を重ねる長さを選べます。",
                )
                .into(),
            ),
            ("homepage", "https://github.com/SU2H1/Universal-Music-Player-Addons".into()),
            ("window", Value::Bool(true)),
            (
                "commands",
                Value::Arr(vec![obj(vec![("id", "transition".into()), ("title", self.t("DJ transition to this song…", "この曲へDJトランジション…").into())])]),
            ),
        ])
        .to_string()
    }

    fn handle(&mut self, message: &str) -> Option<String> {
        let m = json::parse(message)?;
        let answer = match m.str_of("type") {
            "start" => {
                self.ja = m.str_of("language") == "ja";
                let player = m.str_of("player");
                self.too_old = (!new_enough(player)).then(|| player.to_string());
                return None;
            }
            "command" if self.too_old.is_some() => {
                let v = self.too_old.as_deref().unwrap_or("");
                let text = if self.ja {
                    format!("DJトランジションにはバージョン2.41以降のプレーヤーが必要です（現在は{v}）。")
                } else {
                    format!("DJ transition needs version 2.41 of the player or a newer one (this is {v}).")
                };
                obj(vec![("error", text.into())])
            }
            "command" => {
                let playing = self.ask("now_playing").and_then(|n| Song::read(n.get("song")));
                // (going over from a song to itself is left to the list in the window)
                let next = Song::read(m.get("songs").and_then(|s| s.as_array().first()));
                self.open(next.filter(|n| playing.is_none_or(|p| p.path != n.path)))
            }
            "window" if m.str_of("event") == "open" => self.open(None),
            "playback" => {
                self.now_playing(Song::read(m.get("song")));
                self.window()
            }
            "input" => self.input(m.str_of("key"), m.get("value")),
            "transition" => {
                self.transition(m.str_of("state"), Song::read(m.get("song")), m.str_of("error"));
                self.window()
            }
            _ => return None,
        };
        Some(answer.to_string())
    }
}

export_addon!(Dj::new);

#[cfg(test)]
mod tests {
    use super::*;

    fn dj() -> Dj {
        let mut dj = Dj::new(unsafe { Host::from_raw(std::ptr::null()) });
        assert_eq!(dj.handle(r#"{"type": "start", "player": "2.41.0", "language": "en"}"#), None);
        dj
    }

    fn say(dj: &mut Dj, message: &str) -> Value {
        json::parse(&dj.handle(message).unwrap()).unwrap()
    }

    /// The control of the window with `key` (a button: in its row).
    fn control(answer: &Value, key: &str) -> Option<Value> {
        let all = answer.get("window")?.get("controls")?.as_array().to_vec();
        let buttons: Vec<Value> = all.iter().filter_map(|c| c.get("buttons")).flat_map(|b| b.as_array().to_vec()).collect();
        all.into_iter().chain(buttons).find(|c| c.str_of("key") == key)
    }

    fn line(answer: &Value) -> String {
        let all = answer.get("window").unwrap().get("controls").unwrap().as_array();
        all.iter().rfind(|c| c.str_of("kind") == "text").unwrap().str_of("text").to_string()
    }

    const A: &str = r#"{"type": "playback", "state": "playing", "song": {"path": "/a.flac", "title": "A", "duration": 200}, "position": 0}"#;
    const B: &str = r#"{"type": "input", "key": "next", "value": {"path": "/b.flac", "title": "B", "duration": 100}}"#;

    #[test]
    fn a_transition_is_put_together_set_and_heard() {
        let mut dj = dj();
        let w = say(&mut dj, r#"{"type": "window", "event": "open"}"#);
        assert!(control(&w, "leave").is_none() && line(&w).starts_with("Play a song first"));
        let w = say(&mut dj, A);
        assert_eq!(control(&w, "leave").unwrap().get("value"), Some(&Value::Num(192.0)), "the end of the song, less the blend");
        assert_eq!(control(&w, "set").unwrap().get("on"), Some(&Value::Bool(false)), "no song to go to yet");
        let w = say(&mut dj, B);
        assert_eq!(control(&w, "set").unwrap().get("on"), Some(&Value::Bool(true)));
        say(&mut dj, r#"{"type": "input", "key": "leave", "value": 61.5}"#);
        say(&mut dj, r#"{"type": "input", "key": "enter", "value": 30}"#);
        say(&mut dj, r#"{"type": "input", "key": "fade", "value": 4}"#);
        assert_eq!(
            dj.request().unwrap().to_string().replace(' ', ""),
            r#"{"call":"transition","path":"/b.flac","at":61.5,"from":30,"fade":4,"leaving":"/a.flac"}"#
        );
        let w = say(&mut dj, r#"{"type": "transition", "state": "set", "song": {"path": "/b.flac", "title": "B"}}"#);
        assert_eq!(line(&w), "Set: at 1:01.5 the player goes over to “B” from 0:30.0.");
        assert_eq!(control(&w, "cancel").unwrap().get("on"), Some(&Value::Bool(true)));
        let w = say(&mut dj, r#"{"type": "transition", "state": "started", "song": {"path": "/b.flac", "title": "B"}}"#);
        assert_eq!(line(&w), "“B” is playing now.");
        assert_eq!(control(&w, "next").unwrap().get("song"), Some(&Value::Null), "ready for the one after it");
    }

    #[test]
    fn what_goes_wrong_is_said() {
        let mut dj = dj();
        say(&mut dj, A);
        say(&mut dj, B);
        let w = say(&mut dj, r#"{"type": "transition", "state": "refused", "song": {"path": "/b.flac"}, "error": "Too late."}"#);
        assert_eq!(line(&w), "Too late.");
        // the next change takes the sentence away
        let w = say(&mut dj, r#"{"type": "input", "key": "leave", "value": 100}"#);
        assert!(line(&w).starts_with("Move the markers"));
        // an older player has neither windows nor transitions
        dj.handle(r#"{"type": "start", "player": "2.40.0", "language": "en"}"#);
        let a = say(&mut dj, r#"{"type": "command", "id": "transition", "songs": [{"path": "/b.flac", "title": "B"}]}"#);
        assert!(a.str_of("error").contains("2.41") && a.get("window").is_none());
    }

    #[test]
    fn it_speaks_japanese() {
        let mut dj = dj();
        dj.handle(r#"{"type": "start", "player": "3.0.0", "language": "ja"}"#);
        assert!(json::parse(&dj.info()).unwrap().str_of("name").starts_with("DJト"));
        assert_eq!(line(&say(&mut dj, A)), "切り替え先の曲を選んでください。");
    }

    #[test]
    fn versions_and_seconds() {
        assert!(new_enough("2.41.0") && new_enough("3.0.1") && !new_enough("2.40.9") && !new_enough(""));
        assert_eq!((clock(83.4), clock(0.0), clock(599.96)), ("1:23.4".into(), "0:00.0".into(), "10:00.0".into()));
    }
}
