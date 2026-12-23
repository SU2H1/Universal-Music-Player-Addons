//! What the add-on says, in English and Japanese.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum T {
    Sing,
    Vocals,
    VocalsHelp,
    Microphone,
    MicrophoneHelp,
    SystemMic,
    Myself,
    MyselfHelp,
    Key,
    KeyDown,
    KeyUp,
    Background,
    BackgroundHelp,
    Cover,
    ChooseFile,
    Again,
    Next,
    Finish,
    Preparing,
    Choose,
    Another,
    Current,
    Back,
    NoLyrics,
    NoNotes,
    TooLong,
    NoMic,
    MicRefused,
    MicFailed,
    NotHeard,
    Sections,
    Scoop,
    Kobushi,
    Fall,
    Vibrato,
    Score,
    Points,
    Pitch,
    Timing,
    Steady,
    Expression,
    Technique,
    Failed,
    NoData,
    About,
}

pub fn text(ja: bool, t: T) -> &'static str {
    let (en, jp) = match t {
        T::Sing => ("Sing (karaoke)", "歌う（カラオケ）"),
        T::Vocals => ("Vocals", "ボーカル"),
        T::VocalsHelp => ("How loud the song's own singer stays, in percent (0: taken out).", "曲の歌声を残す量（%、0で消す）。"),
        T::Microphone => ("Microphone", "マイク"),
        T::MicrophoneHelp => ("The microphone's name; empty: the one the computer uses.", "マイクの名前。空欄ならコンピューターの既定のマイク。"),
        T::SystemMic => ("The computer's own", "既定のマイク"),
        T::Myself => ("My voice", "自分の声"),
        T::MyselfHelp => {
            ("How loud your own voice comes out of the speakers, in percent (0: not at all). Use headphones, or it may howl.", "自分の声をスピーカーから出す音量（%、0で出さない）。ハウリングを防ぐためヘッドホンで使ってください。")
        }
        T::Key => ("Key", "キー"),
        T::KeyDown => ("Key −", "キー −"),
        T::KeyUp => ("Key +", "キー ＋"),
        T::Background => ("Background", "背景"),
        T::BackgroundHelp => ("A picture or video behind the lyrics; empty: the song's cover.", "歌詞の後ろに出す画像や動画。空欄なら曲のジャケット。"),
        T::Cover => ("Song's cover", "ジャケット"),
        T::ChooseFile => ("Picture or video…", "画像・動画…"),
        T::Again => ("Sing again", "もう一度歌う"),
        T::Next => ("Next song", "次の曲"),
        T::Finish => ("Finish and score", "終了して採点"),
        T::Preparing => ("Taking out the vocals and reading the melody…", "歌声を取り除き、メロディーを読み取っています…"),
        T::Choose => ("Choose a song to sing", "歌う曲を選んでください"),
        T::Another => ("Choose a song", "曲を選ぶ"),
        T::Current => ("Sing the current song", "今の曲を歌う"),
        T::Back => ("Back", "戻る"),
        T::NoLyrics => ("This song has no synced lyrics. Download them in its menu, then sing again.", "この曲には同期歌詞がありません。曲のメニューでダウンロードしてから、もう一度歌ってください。"),
        T::NoNotes => ("No singing was found in this song, so it cannot be scored.", "この曲には歌声が見つからなかったため、採点できません。"),
        T::TooLong => ("Songs longer than 20 minutes cannot be sung.", "20分より長い曲は歌えません。"),
        T::NoMic => ("No microphone was found. Connect one to be scored.", "マイクが見つかりません。採点するには接続してください。"),
        T::MicRefused => {
            ("The computer does not let the player use the microphone. Allow it in the system's privacy settings.", "マイクの使用が許可されていません。システムのプライバシー設定で許可してください。")
        }
        T::MicFailed => ("The microphone could not be opened. Another program may be using it.", "マイクを開けませんでした。ほかのアプリが使っているかもしれません。"),
        T::NotHeard => ("No singing was heard from the microphone.", "マイクから歌声が聞こえませんでした。"),
        T::Sections => ("Sections", "採点区間"),
        T::Scoop => ("Scoop", "しゃくり"),
        T::Kobushi => ("Kobushi", "こぶし"),
        T::Fall => ("Fall", "フォール"),
        T::Vibrato => ("Vibrato", "ビブラート"),
        T::Score => ("Your score", "採点結果"),
        T::Points => ("points", "点"),
        T::Pitch => ("Pitch", "音程"),
        T::Timing => ("Timing", "リズム"),
        T::Steady => ("Steadiness", "安定性"),
        T::Expression => ("Expression", "表現力"),
        T::Technique => ("Technique", "テクニック"),
        T::Failed => ("The song could not be prepared.", "曲を準備できませんでした。"),
        T::NoData => ("This copy of the add-on was built without its voice model.", "このアドオンには歌声を分けるモデルが入っていません。"),
        T::About => (
            "Turns any song into karaoke: takes out the vocals, shows the synced lyrics with readings, and scores your singing by pitch, timing and technique. The microphone's sound stays on this computer.",
            "どの曲もカラオケにします。歌声を取り除き、ふりがな付きの同期歌詞を表示し、音程・リズム・テクニックで採点します。マイクの音はこのコンピューターの外に出ません。",
        ),
    };
    if ja {
        jp
    } else {
        en
    }
}
