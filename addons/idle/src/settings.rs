//! What the user chose: the player keeps it (`save_settings`), and also shows it under
//! Settings → Add-ons.

use ump_addon::json::{obj, Value};

/// What lies behind everything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    Fire,
    Own,
    Cover,
}

/// Their names in the player's settings, which stay as they are in every language.
const BEHIND: [(Behind, &str); 3] = [(Behind::Fire, "Fireplace"), (Behind::Own, "My picture or video"), (Behind::Cover, "The song's cover")];

/// What can stand on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Widget {
    Clock,
    Timer,
    Song,
    Lyrics,
}

/// In the order in which those with the same place stand.
pub const WIDGETS: [Widget; 4] = [Widget::Clock, Widget::Timer, Widget::Song, Widget::Lyrics];

impl Widget {
    pub fn key(self) -> &'static str {
        match self {
            Widget::Clock => "clock",
            Widget::Timer => "timer",
            Widget::Song => "song",
            Widget::Lyrics => "lyrics",
        }
    }
}

/// The minutes the timer can be set to, and those until the screen comes by itself (0: never).
pub const TIMES: [u32; 15] = [1, 2, 3, 5, 10, 15, 20, 25, 30, 40, 45, 60, 90, 120, 180];
pub const AFTER: [u32; 10] = [0, 1, 2, 3, 5, 10, 15, 20, 30, 60];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// the screen comes when nobody has touched the player for so many minutes (0: never)
    pub after: u32,
    pub behind: Behind,
    /// the user's own picture or video
    pub file: String,
    /// how much darker the background is made, in percent
    pub dark: f64,
    /// the place of each of `WIDGETS`: 0 (top left) to 8 (bottom right), None: not shown
    pub places: [Option<usize>; 4],
    /// the timer's minutes
    pub timer: u32,
    /// the whole display, not only the player's window
    pub fill: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { after: 3, behind: Behind::Fire, file: String::new(), dark: 0.0, places: [Some(2), None, Some(6), None], timer: 25, fill: false }
    }
}

const OFF: &str = "Off";

fn place_name(at: Option<usize>) -> &'static str {
    at.map_or(OFF, |i| crate::text::place(false, i))
}

impl Settings {
    pub fn read(v: Option<&Value>) -> Settings {
        let d = Settings::default();
        let Some(v) = v else { return d };
        let number = |k: &str, or: f64, most: f64| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite()).unwrap_or(or).clamp(0.0, most);
        let place = |i: usize| match v.get(WIDGETS[i].key()).and_then(Value::as_str) {
            Some(name) => (0..9).find(|p| place_name(Some(*p)) == name),
            None => d.places[i],
        };
        Settings {
            after: number("after", d.after as f64, 600.0).round() as u32,
            behind: BEHIND.iter().find(|b| b.1 == v.str_of("background")).map_or(d.behind, |b| b.0),
            file: v.str_of("file").trim().trim_matches('"').to_string(),
            dark: number("darkness", d.dark, 90.0),
            places: std::array::from_fn(place),
            timer: number("minutes", d.timer as f64, 600.0).round().max(1.0) as u32,
            fill: v.get("fill").and_then(Value::as_bool).unwrap_or(d.fill),
        }
    }

    pub fn json(&self) -> Value {
        let mut v = vec![
            ("after", (self.after as f64).into()),
            ("background", behind_name(self.behind).into()),
            ("file", self.file.clone().into()),
            ("darkness", self.dark.into()),
            ("minutes", (self.timer as f64).into()),
            ("fill", self.fill.into()),
        ];
        v.extend(WIDGETS.iter().zip(self.places).map(|(w, p)| (w.key(), place_name(p).into())));
        obj(v)
    }

    pub fn place_mut(&mut self, w: Widget) -> &mut Option<usize> {
        let i = WIDGETS.iter().position(|o| *o == w).unwrap_or(0);
        &mut self.places[i]
    }

    pub fn place(&self, w: Widget) -> Option<usize> {
        self.clone().place_mut(w).to_owned()
    }

    /// The settings as the player draws them (`info`).
    pub fn described() -> Value {
        let d = Settings::default();
        let one = |key: &str, label: &str, kind: &str, help: &str, more: Vec<(&str, Value)>| {
            let mut v = vec![("key", key.into()), ("label", label.into()), ("kind", kind.into()), ("help", help.into())];
            v.extend(more);
            obj(v)
        };
        let names = |list: Vec<&str>| Value::Arr(list.into_iter().map(Value::from).collect());
        let number = |default: f64, min: f64, max: f64| vec![("default", default.into()), ("min", min.into()), ("max", max.into())];
        let widget = |w: Widget, label: &str, help: &str| {
            let places = std::iter::once(OFF).chain((0..9).map(|p| place_name(Some(p)))).collect();
            one(w.key(), label, "choice", help, vec![("choices", names(places)), ("default", place_name(d.place(w)).into())])
        };
        Value::Arr(vec![
            one("after", "Minutes until it comes", "number", "A song plays and nobody has touched the player for so many minutes. 0: it never comes by itself.", number(d.after as f64, 0.0, 600.0)),
            one("background", "Background", "choice", "What fills the screen.", vec![("choices", names(BEHIND.iter().map(|b| b.1).collect())), ("default", behind_name(d.behind).into())]),
            one("file", "My picture or video", "text", "The file for that background. Its own screen has a button that chooses it.", vec![]),
            one("darkness", "Darkness", "number", "How much darker the background is made, in percent.", number(d.dark, 0.0, 90.0)),
            widget(Widget::Clock, "Clock", "Where the time and the date stand."),
            widget(Widget::Song, "Song", "Where the song's cover, title and artist stand."),
            widget(Widget::Lyrics, "Lyrics", "Where the line sung now and the next one stand, for a song with synced lyrics."),
            widget(Widget::Timer, "Timer", "Where the timer stands. Start it on the add-on's own screen."),
            one("minutes", "Timer minutes", "number", "How long the timer runs.", number(d.timer as f64, 1.0, 600.0)),
            one("fill", "Fill the whole display", "toggle", "Not only the player's window. Only while the player is the window in use.", vec![("default", d.fill.into())]),
        ])
    }
}

fn behind_name(b: Behind) -> &'static str {
    BEHIND.iter().find(|n| n.0 == b).map_or("", |n| n.1)
}

/// The next of `steps` below or above `now`.
pub fn step(steps: &[u32], now: u32, up: bool) -> u32 {
    let next = if up { steps.iter().find(|s| **s > now) } else { steps.iter().rev().find(|s| **s < now) };
    next.copied().unwrap_or(now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ump_addon::json::parse;

    #[test]
    fn what_is_saved_is_read_again() {
        let mut s = Settings { after: 0, behind: Behind::Own, file: "/v/火.mp4".into(), dark: 35.0, timer: 45, fill: true, ..Settings::default() };
        s.places = [None, Some(0), Some(8), Some(4)];
        assert_eq!(Settings::read(Some(&parse(&s.json().to_string()).unwrap())), s);
        assert_eq!(Settings::read(Some(&Settings::default().json())), Settings::default());
        assert_eq!(Settings::read(None), Settings::default());
    }

    #[test]
    fn every_setting_has_its_default_in_the_players_list() {
        let list = Settings::described();
        let defaults = obj(list.as_array().iter().filter_map(|s| Some((s.str_of("key"), s.get("default")?.clone()))).collect());
        assert_eq!(Settings::read(Some(&defaults)), Settings::default());
        let saved = Settings::default().json();
        for s in list.as_array() {
            let (key, value) = (s.str_of("key"), saved.get(s.str_of("key")));
            assert!(value.is_some(), "{key} is not saved");
            if s.str_of("kind") == "choice" {
                assert!(s.get("choices").unwrap().as_array().contains(value.unwrap()), "{key}");
            }
        }
        assert_eq!(list.as_array().len(), 10);
    }

    #[test]
    fn the_steps_of_the_minutes() {
        assert_eq!((step(&AFTER, 3, true), step(&AFTER, 3, false), step(&AFTER, 0, false), step(&AFTER, 60, true)), (5, 2, 0, 60));
        assert_eq!((step(&TIMES, 22, true), step(&TIMES, 22, false)), (25, 20));
    }
}
