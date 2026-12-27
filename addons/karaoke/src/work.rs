//! The preparing of a song: it can be told to stop, and to leave the processor to the song that is
//! sung meanwhile.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// A step of it is never done on more threads than these.
const MOST: usize = 6;

/// How the preparing of one song goes on.
#[derive(Default)]
pub struct Work {
    stop: AtomicBool,
    aside: AtomicBool,
}

impl Work {
    /// For a song that is sung later: another one is sung meanwhile, and needs the processor more.
    pub fn aside() -> Work {
        Work { aside: AtomicBool::new(true), ..Work::default() }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// The song is waited for from now on.
    pub fn hurry(&self) {
        self.aside.store(false, Ordering::Relaxed);
    }

    /// How many threads it may have now, on a computer with so many `cores`.  (What is heard, and
    /// the window, need the processor too.)
    fn threads(&self, cores: usize) -> usize {
        if self.aside.load(Ordering::Relaxed) { (cores / 4).clamp(1, 2) } else { cores.saturating_sub(1).clamp(1, MOST) }
    }

    /// Does the parts 0 to `parts` of a step, each on one of the threads, until it is stopped.
    pub fn share(&self, parts: usize, part: impl Fn(usize) + Sync) {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for me in 0..Work::default().threads(cores).min(parts) {
                let (next, part) = (&next, &part);
                s.spawn(move || {
                    while !self.stopped() && next.load(Ordering::Relaxed) < parts {
                        // (one too many as long as another song is sung)
                        if me >= self.threads(cores) {
                            std::thread::sleep(Duration::from_millis(20));
                            continue;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i < parts {
                            part(i);
                        }
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[test]
    fn a_song_for_later_takes_little_of_the_computer() {
        let threads = |w: &Work| [1, 2, 4, 8, 32].map(|cores| w.threads(cores));
        let later = Work::aside();
        assert_eq!(threads(&later), [1, 1, 1, 2, 2]);
        later.hurry();
        assert_eq!((threads(&later), threads(&Work::default())), ([1, 1, 3, 6, 6], [1, 1, 3, 6, 6]));
    }

    #[test]
    fn every_part_is_done_once_and_more_of_them_at_a_time_when_it_hurries() {
        let done = Mutex::new((vec![], HashSet::new()));
        let work = Work::aside();
        work.share(40, |i| {
            std::thread::sleep(Duration::from_millis(5));
            let mut d = done.lock().unwrap();
            d.0.push(i);
            if i < 10 {
                d.1.insert(std::thread::current().id());
            }
            if i == 10 {
                // (up to now on as few as it may have)
                assert!(d.1.len() <= 2, "{}", d.1.len());
                work.hurry();
            }
        });
        let mut parts = done.into_inner().unwrap().0;
        parts.sort_unstable();
        assert_eq!(parts, (0..40).collect::<Vec<_>>());
        // stopped, it does no more
        let done = AtomicUsize::new(0);
        work.share(1000, |_| {
            if done.fetch_add(1, Ordering::Relaxed) == 20 {
                work.stop();
            }
        });
        assert!(done.into_inner() < 40);
        work.share(5, |_| panic!("it was stopped"));
    }
}
