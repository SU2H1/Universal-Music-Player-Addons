//! The timer: counts down from the minutes set while the player goes on as ever.  When it
//! ends and the screen is not there to say so, a message box of the player's does.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timer {
    /// not begun: the minutes set
    Ready,
    Running {
        end: Instant,
    },
    Paused {
        left: Duration,
    },
    Up,
}

impl Timer {
    /// What is left of `whole`.
    pub fn left(&self, whole: Duration, now: Instant) -> Duration {
        match *self {
            Timer::Ready => whole,
            Timer::Running { end } => end.saturating_duration_since(now),
            Timer::Paused { left } => left,
            Timer::Up => Duration::ZERO,
        }
    }

    /// Start, pause, go on; once it has ended, back to its beginning.
    pub fn press(&mut self, whole: Duration, now: Instant) {
        *self = match *self {
            Timer::Ready => Timer::Running { end: now + whole },
            Timer::Paused { left } => Timer::Running { end: now + left },
            Timer::Running { end } => Timer::Paused { left: end.saturating_duration_since(now) },
            Timer::Up => Timer::Ready,
        };
    }

    /// The time goes by.
    pub fn tick(&mut self, now: Instant) {
        if matches!(*self, Timer::Running { end } if end <= now) {
            *self = Timer::Up;
        }
    }
}

/// `1:05:09`, `25:00`: a begun second counts whole.
pub fn clock(left: Duration) -> String {
    let s = left.as_millis().div_ceil(1000);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Calls `ring` at the timer's end, unless it is dropped before.
pub struct Alarm {
    _alive: Sender<()>,
}

impl Alarm {
    /// `ring` runs while `gate` is held and still `true`, so that the player is not called
    /// once the add-on is closed.
    pub fn at(end: Instant, gate: Arc<Mutex<bool>>, ring: impl FnOnce() + Send + 'static) -> Option<Alarm> {
        let (alive, gone) = channel();
        let wait = move || {
            if gone.recv_timeout(end.saturating_duration_since(Instant::now())) == Err(RecvTimeoutError::Timeout) {
                let open = gate.lock().unwrap_or_else(|e| e.into_inner());
                if *open {
                    ring();
                }
            }
        };
        std::thread::Builder::new().name("idle-timer".into()).spawn(wait).ok()?;
        Some(Alarm { _alive: alive })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn it_counts_down_pauses_and_ends() {
        let t0 = Instant::now();
        let mut t = Timer::Ready;
        assert_eq!(t.left(MINUTE, t0), MINUTE);
        t.press(MINUTE, t0);
        t.tick(t0 + MINUTE / 4);
        assert_eq!(t.left(MINUTE, t0 + MINUTE / 4), MINUTE * 3 / 4);
        t.press(MINUTE, t0 + MINUTE / 4);
        assert_eq!(t.left(MINUTE, t0 + MINUTE * 9), MINUTE * 3 / 4, "it stands while paused");
        t.press(MINUTE, t0 + MINUTE * 9);
        t.tick(t0 + MINUTE * 9 + MINUTE * 3 / 4);
        assert_eq!(t, Timer::Up);
        t.press(MINUTE, t0);
        assert_eq!(t, Timer::Ready);
    }

    #[test]
    fn the_time_left_is_written_short() {
        assert_eq!(clock(Duration::from_secs(1500)), "25:00");
        assert_eq!(clock(Duration::from_millis(59_001)), "1:00");
        assert_eq!(clock(Duration::from_secs(3909)), "1:05:09");
        assert_eq!(clock(Duration::ZERO), "0:00");
    }

    #[test]
    fn the_alarm_rings_once_and_not_after_it_was_dropped() {
        let ring = |open: bool, drop_it: bool| {
            let (tx, rx) = channel();
            let gate = Arc::new(Mutex::new(open));
            let alarm = Alarm::at(Instant::now() + Duration::from_millis(60), gate, move || tx.send(()).unwrap());
            if drop_it {
                drop(alarm);
                return rx.recv_timeout(Duration::from_secs(5)).is_ok();
            }
            let rang = rx.recv_timeout(Duration::from_secs(5)).is_ok();
            drop(alarm);
            rang
        };
        assert!(ring(true, false));
        assert!(!ring(true, true));
        assert!(!ring(false, false));
    }
}
