//! The reservations: the songs that are sung next, one after the other, as on a karaoke machine.
//! They are kept as long as the player runs.

use crate::look::Entry;

/// So many songs can be reserved at a time.
const MOST: usize = 999;

#[derive(Clone, Debug, PartialEq)]
pub struct Reserved {
    /// its own number, which its buttons carry
    pub id: u32,
    pub song: Entry,
    /// the phone or the other computer it was reserved with ("": this one)
    pub by: String,
}

impl Reserved {
    /// The line below the song's title: who sings it, and who reserved it.
    pub fn under(&self) -> String {
        [self.song.artist.as_str(), &self.by].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Default)]
pub struct Queue {
    list: Vec<Reserved>,
    last: u32,
}

impl Queue {
    pub fn all(&self) -> &[Reserved] {
        &self.list
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn first(&self) -> Option<&Reserved> {
        self.list.first()
    }

    /// Reserves a song behind the others, or before them (false: there are too many).
    pub fn add(&mut self, song: Entry, by: &str, first: bool) -> bool {
        if self.list.len() >= MOST {
            return false;
        }
        self.last += 1;
        let at = if first { 0 } else { self.list.len() };
        self.list.insert(at, Reserved { id: self.last, song, by: by.to_string() });
        true
    }

    /// The next song, which is no longer among them.
    pub fn take(&mut self) -> Option<Reserved> {
        (!self.list.is_empty()).then(|| self.list.remove(0))
    }

    pub fn remove(&mut self, id: u32) {
        self.list.retain(|r| r.id != id);
    }

    /// Lets a song change places with the one before it.
    pub fn raise(&mut self, id: u32) {
        if let Some(i) = self.list.iter().position(|r| r.id == id).filter(|i| *i > 0) {
            self.list.swap(i, i - 1);
        }
    }

    /// The song's place among them, from 1 on.
    pub fn place(&self, path: &str) -> Option<usize> {
        self.list.iter().position(|r| r.song.path == path).map(|i| i + 1)
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// Takes the reservation of a song back.
    pub fn cancel(&mut self, path: &str) {
        if let Some(i) = self.place(path) {
            self.list.remove(i - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_are_sung_in_the_order_they_were_reserved_unless_it_is_changed() {
        let song = |t: &str| Entry { path: format!("/m/{t}.flac"), title: t.into(), ..Entry::default() };
        let mut q = Queue::default();
        let told = |q: &Queue| q.all().iter().map(|r| r.song.title.clone()).collect::<Vec<_>>().join(" ");
        for (t, first) in [("a", false), ("b", false), ("c", true), ("a", false)] {
            assert!(q.add(song(t), "", first));
        }
        assert_eq!((told(&q), q.place("/m/b.flac"), q.place("/m/a.flac"), q.place("/m/x.flac")), ("c a b a".into(), Some(3), Some(2), None));
        let id = |q: &Queue, i: usize| q.all()[i].id;
        q.raise(id(&q, 2));
        q.raise(id(&q, 0));
        assert_eq!(told(&q), "c b a a");
        // (each of two reservations of one song by itself)
        q.remove(id(&q, 3));
        q.remove(77);
        assert_eq!(told(&q), "c b a");
        q.cancel("/m/b.flac");
        assert_eq!((q.take().unwrap().song.title, told(&q), q.first().map(|r| r.song.title.as_str())), ("c".into(), "a".into(), Some("a")));
        assert!((0..MOST - 1).all(|_| q.add(song("d"), "", false)) && !q.add(song("e"), "", true));
        assert_eq!(q.all().len(), MOST);
    }
}
