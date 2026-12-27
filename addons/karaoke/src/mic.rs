//! The microphone: its sound goes through `pitch::Live` into the line that is judged, and to
//! the speakers with a little echo when the singer wants to hear themselves.  Nothing is
//! recorded, saved or sent anywhere.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};

use crate::leak::Leak;
use crate::pitch::{Heard, Live};
use crate::wave::Resampler;

/// The rate the microphone's pitch is looked for at.
pub const RATE: u32 = 22_050;

/// Where the song is.  The player tells it with every picture, but all it knows is how much of the
/// song the speakers took, and they take it in pieces: of 10 ms on a computer, of 100 ms and more
/// on a phone (wireless headphones).  So the song goes on with the time here, along the middle of
/// what is told.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    at: f64,
    when: Instant,
    runs: bool,
    /// what the player told last
    told: f64,
    /// how many times it did since the song moves (0: it does not move yet)
    times: u32,
}

/// What is told further away than this is a jump: no speakers take such pieces.
const JUMP_S: f64 = 0.35;
/// So long what was told counts, in seconds.
const EVEN_S: f64 = 0.7;

impl Clock {
    pub fn new() -> Clock {
        Clock { at: 0.0, when: Instant::now(), runs: false, told: 0.0, times: 0 }
    }

    /// The player tells the song's second, and whether it plays; where the song is, then.
    pub fn tell(&mut self, told: f64, when: Instant, runs: bool) -> f64 {
        let since = when.saturating_duration_since(self.when).as_secs_f64();
        let goes = self.at + since;
        // (a song that plays never goes back by itself)
        if !runs || !self.runs || told < self.told || (self.times > 0 && (told - goes).abs() > JUMP_S) {
            (self.at, self.times) = (told, 0);
        } else if self.times > 0 || told > self.told {
            self.times = self.times.saturating_add(1);
            let share = (1.0 / self.times as f64).max(1.0 - (-since / EVEN_S).exp());
            self.at = goes + (told - goes) * share;
        }
        (self.told, self.when, self.runs) = (told, when, runs);
        self.at
    }

    /// Nothing plays any more.
    pub fn stop(&mut self) {
        (self.runs, self.times) = (false, 0);
    }

    /// The song's second when the player told it last.
    pub fn at(&self) -> f64 {
        self.at
    }

    /// The song's second at an instant (None while it stands still).
    pub fn song(&self, when: Instant) -> Option<f64> {
        // (the player tells about 30 times a second: a clock not told for a second has stopped)
        let since = if when >= self.when { (when - self.when).as_secs_f64() } else { -(self.when - when).as_secs_f64() };
        (self.runs && self.times > 0 && since.abs() < 1.0).then_some(self.at + since)
    }

    /// How long ago the player told it last.
    pub fn age(&self) -> Duration {
        self.when.elapsed()
    }
}

impl Default for Clock {
    fn default() -> Clock {
        Clock::new()
    }
}

/// Whether a microphone may be open at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    Listen,
    /// not now: nobody looks at the song
    Wait,
    /// the phone's user did not allow it, or did not answer yet
    NotYet,
}

/// Why there is no microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    None,
    /// `May::NotYet`
    NotYet,
    /// no microphone is connected
    Missing,
    /// the system does not let the player use it
    Refused,
    Failed,
}

/// What a microphone gives: the time each piece arrived, and its samples.
type Pieces = Sender<(Instant, Vec<f32>)>;

/// The names of the computer's microphones.  (A phone's are told only to the program itself, not
/// to a library it opens such as this one: there the phone's own choice is taken.)
pub fn names() -> Vec<String> {
    if cfg!(target_os = "android") {
        return vec![];
    }
    let Ok(devices) = cpal::default_host().input_devices() else { return vec![] };
    let mut out: Vec<String> = vec![];
    for d in devices {
        if let Ok(n) = d.description() {
            let n = n.name().to_string();
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

fn trouble(e: &cpal::Error) -> Trouble {
    match e.kind() {
        ErrorKind::PermissionDenied => Trouble::Refused,
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => Trouble::Missing,
        _ => Trouble::Failed,
    }
}

fn listen<T: SizedSample>(device: &cpal::Device, config: cpal::SupportedStreamConfig, to: Pieces, broke: Arc<AtomicBool>) -> Result<cpal::Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = config.channels().max(1) as usize;
    let mut rate = Resampler::new(config.sample_rate(), RATE);
    device.build_input_stream(
        config.into(),
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let now = Instant::now();
            let mut out = Vec::with_capacity(data.len() / channels + 1);
            for f in data.chunks_exact(channels) {
                // (a microphone on one channel of two is as loud as on both)
                let v = f.iter().map(|s| <f32 as FromSample<T>>::from_sample_(*s)).sum::<f32>();
                rate.put(v.clamp(-2.0, 2.0), &mut out);
            }
            let _ = to.send((now, out));
        },
        move |e| {
            if !matches!(e.kind(), ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                broke.store(true, Ordering::Relaxed);
            }
        },
        Some(Duration::from_secs(5)),
    )
}

/// The voice on its way to the speakers.
struct Echo {
    waiting: Mutex<VecDeque<f32>>,
    /// the name of the speakers ("": the computer's own choice)
    output: Mutex<String>,
    /// how loud (f32 bits, 0: not at all)
    volume: AtomicU32,
    /// the speakers are open for it
    open: AtomicBool,
    /// they are gone since
    broke: AtomicBool,
    /// they did not open when tried last
    failed: AtomicBool,
}

impl Echo {
    fn wanted(&self) -> bool {
        f32::from_bits(self.volume.load(Ordering::Relaxed)) > 0.0
    }

    /// The voice comes out of these speakers from now on.
    fn through(&self, output: &str) {
        if let Ok(mut o) = self.output.lock() {
            if *o != output {
                *o = output.to_string();
                // (those that are open are closed, the others are tried at once)
                self.broke.store(true, Ordering::Relaxed);
            }
        }
    }

    /// What the microphone heard: kept only while it can be played.
    fn put(&self, x: &[f32]) {
        if self.open.load(Ordering::Relaxed) {
            if let Ok(mut w) = self.waiting.lock() {
                w.extend(x);
            }
        }
    }

    /// Opens the speakers when they are wanted and closes them again, until told to stop.  It
    /// has a thread of its own: speakers that another program has for itself (or the player, in
    /// exclusive mode) may take long to say no, and the microphone must not wait for them.
    fn run<S>(&self, stop: &AtomicBool, mut speak: impl FnMut() -> Option<S>) {
        let mut speakers: Option<S> = None;
        let mut again: Option<Instant> = None;
        while !stop.load(Ordering::Relaxed) {
            if !self.wanted() || self.broke.swap(false, Ordering::Relaxed) {
                self.open.store(false, Ordering::Relaxed);
                self.failed.store(false, Ordering::Relaxed);
                (speakers, again) = (None, None);
            }
            if self.wanted() && speakers.is_none() && again.is_none_or(|t| Instant::now() >= t) {
                if let Ok(mut w) = self.waiting.lock() {
                    w.clear();
                }
                speakers = speak();
                self.open.store(speakers.is_some(), Ordering::Relaxed);
                self.failed.store(speakers.is_none(), Ordering::Relaxed);
                again = Some(Instant::now() + Duration::from_secs(3));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.open.store(false, Ordering::Relaxed);
    }
}

/// The system's default speakers or microphone.  On Windows it is the one in the list: cpal
/// opens its own default device another way, which can fail for as long as the player runs
/// (cpal issue 1402).
fn usual(output: bool) -> Option<cpal::Device> {
    let host = cpal::default_host();
    let device = if output { host.default_output_device() } else { host.default_input_device() }?;
    #[cfg(windows)]
    if let Ok(id) = device.id() {
        let same = |d: &cpal::Device| d.id().is_ok_and(|i| i == id);
        let listed = if output { host.output_devices().ok().and_then(|mut l| l.find(same)) } else { host.input_devices().ok().and_then(|mut l| l.find(same)) };
        if listed.is_some() {
            return listed;
        }
    }
    Some(device)
}

/// Opens the speakers for the singer's own voice (None: not possible, singing goes on without).
fn speak(echo: Arc<Echo>) -> Option<cpal::Stream> {
    let name = echo.output.lock().map(|n| n.clone()).unwrap_or_default();
    // (an output only the player can open, such as an ASIO driver, is not in this list)
    let named = (!name.is_empty())
        .then(|| cpal::default_host().output_devices().ok()?.find(|d| d.description().is_ok_and(|n| n.name() == name)))
        .flatten();
    let device = named.or_else(|| usual(true))?;
    let config = device.default_output_config().ok()?;
    fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: cpal::SupportedStreamConfig, echo: Arc<Echo>) -> Option<cpal::Stream> {
        let channels = config.channels().max(1) as usize;
        let step = RATE as f64 / config.sample_rate() as f64;
        let mut line = vec![0.0f32; RATE as usize * 19 / 100];
        let (mut at, mut part, mut a, mut b) = (0usize, 1.0f64, 0.0f32, 0.0f32);
        let gone = echo.clone();
        let stream = device.build_output_stream(
            config.into(),
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let volume = f32::from_bits(echo.volume.load(Ordering::Relaxed));
                let Ok(mut waiting) = echo.waiting.lock() else { return };
                // never more than about 60 ms behind
                while waiting.len() > RATE as usize * 6 / 100 + data.len() {
                    waiting.pop_front();
                }
                for f in data.chunks_mut(channels) {
                    while part >= 1.0 {
                        part -= 1.0;
                        let dry = waiting.pop_front().unwrap_or(0.0);
                        a = b;
                        b = dry + line[at] * 0.4;
                        line[at] = b;
                        at = (at + 1) % line.len();
                    }
                    let v = (a + (b - a) * part as f32) * volume;
                    part += step;
                    f.fill(T::from_sample_(v.tanh()));
                }
            },
            move |e| {
                if !matches!(e.kind(), ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                    gone.broke.store(true, Ordering::Relaxed);
                }
            },
            Some(Duration::from_secs(5)),
        );
        let stream = stream.ok()?;
        stream.play().ok()?;
        Some(stream)
    }
    match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, echo),
        SampleFormat::I16 => build::<i16>(&device, config, echo),
        SampleFormat::I32 => build::<i32>(&device, config, echo),
        SampleFormat::U16 => build::<u16>(&device, config, echo),
        _ => None,
    }
}

/// An open microphone; dropping it closes it.
pub struct Mic {
    stop: Arc<AtomicBool>,
    trouble: Arc<Mutex<Trouble>>,
    echo: Arc<Echo>,
}

impl Mic {
    /// Opens the microphone called `name` ("": the computer's own choice) while it `may` be open,
    /// which is asked twice a second, and gives `heard` every frame of its line with the song's
    /// second at which it was sung, by the song's `clock`.  The voice comes out of `output`; what
    /// the microphone hears of the song itself is taken away by `leak`.
    pub fn open(name: &str, output: &str, volume: f32, may: impl FnMut() -> May + Send + 'static, clock: impl Fn(Instant) -> Option<f64> + Send + 'static, leak: Option<Leak>, heard: impl FnMut(f64, Heard) + Send + 'static) -> Mic {
        let echo = Echo { waiting: Mutex::default(), output: Mutex::new(output.to_string()), volume: AtomicU32::new(volume.to_bits()), open: AtomicBool::new(false), broke: AtomicBool::new(false), failed: AtomicBool::new(false) };
        let mic = Mic { stop: Arc::default(), trouble: Arc::new(Mutex::new(Trouble::None)), echo: Arc::new(echo) };
        // (Android opens speakers only for the program itself, not for a library)
        if !cfg!(target_os = "android") {
            let (stop, echo) = (mic.stop.clone(), mic.echo.clone());
            let _ = std::thread::Builder::new().name("karaoke-voice".into()).spawn(move || echo.run(&stop, || speak(echo.clone())));
        }
        let (stop, trouble, echo, name) = (mic.stop.clone(), mic.trouble.clone(), mic.echo.clone(), name.to_string());
        let _ = std::thread::Builder::new().name("karaoke-mic".into()).spawn(move || {
            let mut may = may;
            let mut ear = Listener { clock, leak, heard };
            while !stop.load(Ordering::Relaxed) {
                let now = may();
                let why = match now {
                    May::Listen => run(&name, &stop, &trouble, &echo, &mut may, &mut |live, when, x| ear.hear(live, when, x)),
                    May::Wait => Trouble::None,
                    May::NotYet => Trouble::NotYet,
                };
                if let Ok(mut t) = trouble.lock() {
                    *t = why;
                }
                // a microphone plugged in later, or allowed later, is taken then
                for _ in 0..if now == May::Listen { 20 } else { 3 } {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        mic
    }

    pub fn trouble(&self) -> Trouble {
        self.trouble.lock().map(|t| *t).unwrap_or(Trouble::Failed)
    }

    pub fn hear_myself(&self, volume: f32) {
        self.echo.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    pub fn speak_through(&self, output: &str) {
        self.echo.through(output);
    }

    /// The singer wants to hear themselves, but the speakers cannot be opened for it.
    pub fn mute(&self) -> bool {
        self.echo.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn open(name: &str, to: Pieces, broke: &Arc<AtomicBool>) -> Result<cpal::Stream, Trouble> {
    let host = cpal::default_host();
    let named = (!name.is_empty() && !cfg!(target_os = "android"))
        .then(|| host.input_devices().ok()?.find(|d| d.description().is_ok_and(|n| n.name() == name)))
        .flatten();
    let device = named.or_else(|| usual(false)).ok_or(Trouble::Missing)?;
    let config = device.default_input_config().map_err(|e| self::trouble(&e))?;
    let stream = match config.sample_format() {
        SampleFormat::F32 => listen::<f32>(&device, config, to, broke.clone()),
        SampleFormat::I16 => listen::<i16>(&device, config, to, broke.clone()),
        SampleFormat::I24 => listen::<cpal::I24>(&device, config, to, broke.clone()),
        SampleFormat::I32 => listen::<i32>(&device, config, to, broke.clone()),
        SampleFormat::U8 => listen::<u8>(&device, config, to, broke.clone()),
        SampleFormat::U16 => listen::<u16>(&device, config, to, broke.clone()),
        _ => return Err(Trouble::Failed),
    };
    let stream = stream.map_err(|e| self::trouble(&e))?;
    stream.play().map_err(|e| self::trouble(&e))?;
    Ok(stream)
}

/// Hears the line in the microphone's sound.
struct Listener<C, H> {
    clock: C,
    leak: Option<Leak>,
    heard: H,
}

impl<C: Fn(Instant) -> Option<f64>, H: FnMut(f64, Heard)> Listener<C, H> {
    /// A piece of the sound that arrived at `when`.
    fn hear(&mut self, live: &mut Live, when: Instant, x: &[f32]) {
        if let Some(leak) = &mut self.leak {
            return leak.hear(x, (self.clock)(when), live, &mut self.heard);
        }
        for h in live.hear(x) {
            let ago = Duration::from_secs_f64(h.ago as f64 / RATE as f64);
            if let Some(at) = (self.clock)(when.checked_sub(ago).unwrap_or(when)) {
                (self.heard)(at, h);
            }
        }
    }
}

/// Listens until told to stop, the microphone is gone or it may not be open any more; what went
/// wrong.
fn run(name: &str, stop: &AtomicBool, trouble: &Mutex<Trouble>, echo: &Echo, may: &mut dyn FnMut() -> May, hear: &mut (dyn FnMut(&mut Live, Instant, &[f32]) + Send)) -> Trouble {
    let (to, from): (Pieces, Receiver<_>) = std::sync::mpsc::channel();
    let broke = Arc::new(AtomicBool::new(false));
    // (dropped at the end, which closes it)
    let _stream = match open(name, to, &broke) {
        Ok(s) => s,
        Err(t) => return t,
    };
    if let Ok(mut t) = trouble.lock() {
        *t = Trouble::None;
    }
    std::thread::scope(|s| {
        // (hearing takes some milliseconds at a time, and the voice on its way to the speakers
        // must not wait for it)
        let (on, pieces): (Pieces, Receiver<_>) = std::sync::mpsc::channel();
        s.spawn(move || {
            let mut live = Live::new(RATE, crate::heights());
            for (when, x) in pieces {
                hear(&mut live, when, &x);
            }
        });
        let mut asked = Instant::now();
        while !stop.load(Ordering::Relaxed) && !broke.load(Ordering::Relaxed) {
            if asked.elapsed() > Duration::from_millis(500) {
                asked = Instant::now();
                match may() {
                    May::Listen => {}
                    May::Wait => return Trouble::None,
                    May::NotYet => return Trouble::NotYet,
                }
            }
            match from.recv_timeout(Duration::from_millis(100)) {
                Ok((when, x)) => {
                    echo.put(&x);
                    let _ = on.send((when, x));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if stop.load(Ordering::Relaxed) { Trouble::None } else { Trouble::Missing }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::tests::sing;

    #[test]
    fn any_rate_becomes_the_pitch_finders() {
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let x = sing(rate, 1.0, |_| Some(60.0));
            let mut r = Resampler::new(rate, RATE);
            let mut out = vec![];
            x.iter().for_each(|v| r.put(*v, &mut out));
            assert!((out.len() as i64 - RATE as i64).abs() < 12, "{rate}: {}", out.len());
            let heard = Live::new(RATE, crate::heights()).hear(&out);
            let right = heard.iter().filter(|h| h.pitch.is_some_and(|p| (p - 60.0).abs() < 0.15)).count();
            assert!(right as f32 > heard.len() as f32 * 0.9, "{rate}: {right} of {}", heard.len());
        }
    }

    #[test]
    fn speakers_that_do_not_open_leave_the_microphone_alone() {
        let echo = Echo { waiting: Mutex::default(), output: Mutex::default(), volume: AtomicU32::new(0.5f32.to_bits()), open: AtomicBool::new(false), broke: AtomicBool::new(false), failed: AtomicBool::new(false) };
        let (stop, tries, opens) = (AtomicBool::new(false), AtomicU32::new(0), AtomicBool::new(false));
        let soon = |what: &dyn Fn() -> bool| (0..100).any(|_| what() || { std::thread::sleep(Duration::from_millis(20)); false });
        std::thread::scope(|s| {
            s.spawn(|| {
                echo.run(&stop, || {
                    tries.fetch_add(1, Ordering::Relaxed);
                    // (as slow as a system that waits before it refuses)
                    std::thread::sleep(Duration::from_millis(200));
                    opens.load(Ordering::Relaxed).then_some(())
                })
            });
            // while they are tried and after that, what is heard is taken at once and not kept
            let began = Instant::now();
            for _ in 0..50 {
                echo.put(&[0.1; 220]);
            }
            assert!(began.elapsed() < Duration::from_millis(100) && echo.waiting.lock().unwrap().is_empty());
            assert!(soon(&|| echo.failed.load(Ordering::Relaxed)));
            std::thread::sleep(Duration::from_millis(400));
            assert_eq!(tries.load(Ordering::Relaxed), 1);
            // switched off and on again, they are tried again at once
            echo.volume.store(0, Ordering::Relaxed);
            assert!(soon(&|| !echo.failed.load(Ordering::Relaxed)));
            opens.store(true, Ordering::Relaxed);
            echo.volume.store(0.5f32.to_bits(), Ordering::Relaxed);
            assert!(soon(&|| echo.open.load(Ordering::Relaxed)));
            // other speakers are opened in place of these, the same ones are left alone
            let before = tries.load(Ordering::Relaxed);
            echo.through("");
            std::thread::sleep(Duration::from_millis(150));
            assert_eq!(tries.load(Ordering::Relaxed), before);
            echo.through("Headphones");
            assert!(soon(&|| tries.load(Ordering::Relaxed) == before + 1));
            assert!(soon(&|| echo.open.load(Ordering::Relaxed)));
            echo.put(&[0.1; 220]);
            assert_eq!(echo.waiting.lock().unwrap().len(), 220);
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn the_songs_clock_goes_on_between_two_messages() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut c = Clock::new();
        // (it is told that the song plays before the speakers take any of it)
        assert_eq!((c.tell(9.98, now, true), c.song(now)), (9.98, None));
        assert_eq!((c.tell(9.98, now + ms(20), true), c.song(now + ms(20))), (9.98, None));
        let now = now + ms(40);
        assert_eq!(c.tell(10.0, now, true), 10.0);
        assert!((c.song(now + ms(40)).unwrap() - 10.04).abs() < 1e-6 && (c.song(now - ms(40)).unwrap() - 9.96).abs() < 1e-6);
        assert_eq!(c.song(now + ms(3000)), None);
        // a jump is one at once, and so is every way back
        assert_eq!(c.tell(12.0, now + ms(20), true), 12.0);
        c.tell(12.02, now + ms(40), true);
        assert_eq!(c.tell(11.9, now + ms(60), true), 11.9);
        c.tell(11.92, now + ms(80), true);
        assert!(c.song(now + ms(80)).is_some());
        assert_eq!((c.tell(11.94, now + ms(100), false), c.song(now + ms(100))), (11.94, None));
    }

    /// The largest pieces of the song that speakers take, and how often the player tells of them.
    #[test]
    fn the_songs_clock_is_even_when_the_speakers_take_large_pieces() {
        for (piece, picture) in [(0.01, 0.0167), (0.02, 0.033), (0.1, 0.0167), (0.2, 0.033), (0.3, 0.033), (0.2, 0.07)] {
            let began = Instant::now();
            let mut c = Clock::new();
            let mut last = 0.0;
            let mut off: Vec<f64> = vec![];
            for i in 0..(20.0 / picture) as usize {
                let t = i as f64 * picture;
                // (four pieces are taken at once in the beginning)
                let told = if t < 0.1 { 0.0 } else { (((t - 0.1) / piece).floor() + 4.0) * piece };
                let at = c.tell(told, began + Duration::from_secs_f64(t), true);
                assert!(at >= last, "{piece}: {last} {at}");
                last = at;
                if t > 1.5 {
                    off.push(at - t);
                }
            }
            let middle = off.iter().sum::<f64>() / off.len() as f64;
            let most = off.iter().map(|o| (o - middle).abs()).fold(0.0, f64::max);
            assert!((middle - (3.5 * piece - 0.1)).abs() < 0.02 + picture / 2.0 && most < 0.02, "{piece} {picture}: {middle} {most}");
        }
    }
}
