//! The screen's texts, in English and Japanese.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum T {
    IdleScreen,
    Background,
    Fireplace,
    Own,
    Change,
    Cover,
    Darkness,
    OnScreen,
    Clock,
    Song,
    Lyrics,
    Timer,
    Off,
    Start,
    Pause,
    GoOn,
    Reset,
    Up,
    ByItself,
    Never,
    Fill,
    FillHelp,
    Play,
    Previous,
    Next,
    Arrange,
    FullScreen,
    Close,
    Less,
    More,
    TimeIsUp,
}

/// The nine places, from the top left to the bottom right.
const PLACES: [(&str, &str); 9] = [
    ("Top left", "左上"),
    ("Top", "上"),
    ("Top right", "右上"),
    ("Left", "左"),
    ("Middle", "中央"),
    ("Right", "右"),
    ("Bottom left", "左下"),
    ("Bottom", "下"),
    ("Bottom right", "右下"),
];

const DAYS: [(&str, &str); 7] = [("Monday", "月"), ("Tuesday", "火"), ("Wednesday", "水"), ("Thursday", "木"), ("Friday", "金"), ("Saturday", "土"), ("Sunday", "日")];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn one(ja: bool, pair: (&'static str, &'static str)) -> &'static str {
    if ja {
        pair.1
    } else {
        pair.0
    }
}

pub fn text(ja: bool, t: T) -> &'static str {
    one(
        ja,
        match t {
            T::IdleScreen => ("Idle screen", "待機画面"),
            T::Background => ("Background", "背景"),
            T::Fireplace => ("Fireplace", "暖炉"),
            T::Own => ("My picture or video", "自分の画像・動画"),
            T::Change => ("Change…", "変更…"),
            T::Cover => ("The song's cover", "曲のジャケット"),
            T::Darkness => ("Darkness", "暗さ"),
            T::OnScreen => ("On the screen", "画面に表示"),
            T::Clock => ("Clock", "時計"),
            T::Song => ("Song", "曲"),
            T::Lyrics => ("Lyrics", "歌詞"),
            T::Timer => ("Timer", "タイマー"),
            T::Off => ("Off", "オフ"),
            T::Start => ("Start", "開始"),
            T::Pause => ("Pause", "一時停止"),
            T::GoOn => ("Go on", "再開"),
            T::Reset => ("Reset", "リセット"),
            T::Up => ("Time is up", "時間です"),
            T::ByItself => ("Comes by itself after", "自動で表示するまで"),
            T::Never => ("Never", "表示しない"),
            T::Fill => ("Fill the whole display", "ディスプレイ全体に表示"),
            T::FillHelp => ("while the player is the window in use", "プレーヤーが使用中のウィンドウのとき"),
            T::Play => ("Play", "再生"),
            T::Previous => ("Previous song", "前の曲"),
            T::Next => ("Next song", "次の曲"),
            T::Arrange => ("Set up this screen", "この画面を設定"),
            T::FullScreen => ("Full screen", "全画面"),
            T::Close => ("Close", "閉じる"),
            T::Less => ("Less", "減らす"),
            T::More => ("More", "増やす"),
            T::TimeIsUp => ("The timer has ended.", "タイマーが終わりました。"),
        },
    )
}

pub fn place(ja: bool, at: usize) -> &'static str {
    PLACES.get(at).map_or("", |p| one(ja, *p))
}

pub fn minutes(ja: bool, n: u32) -> String {
    if ja {
        format!("{n} 分")
    } else {
        format!("{n} min")
    }
}

/// "Friday, 25 December"; `weekday` 0 is Monday, `month` 1 is January.
pub fn date(ja: bool, weekday: usize, day: u32, month: u32) -> String {
    let name = one(ja, DAYS[weekday % 7]);
    if ja {
        format!("{month}月{day}日（{name}）")
    } else {
        format!("{name}, {day} {}", MONTHS[(month.max(1) as usize - 1) % 12])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_written_as_each_language_does() {
        assert_eq!(date(false, 4, 25, 12), "Friday, 25 December");
        assert_eq!(date(true, 4, 25, 12), "12月25日（金）");
        assert_eq!((place(false, 2), place(true, 6)), ("Top right", "左下"));
    }
}
