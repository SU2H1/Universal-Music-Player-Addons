//! The fireplace: the video the add-on carries (`media/README.md` says where it is from), put
//! into the user's cache folder for the player to read while the add-on is on.

use std::io;
use std::path::PathBuf;

const VIDEO: &[u8] = include_bytes!("../media/fireplace.mp4");
const NAME: &str = "fireplace.mp4";

/// The user's own cache folder.
fn cache() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Caches"))
    } else {
        var("XDG_CACHE_HOME").filter(|p| p.is_absolute()).or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    Some(base?.join("ump-idle-screen"))
}

/// The video as a file (written when it is not there yet).
pub fn file() -> io::Result<PathBuf> {
    file_in(cache().ok_or_else(|| io::Error::other("the computer names no folder for it"))?)
}

fn file_in(dir: PathBuf) -> io::Result<PathBuf> {
    let path = dir.join(NAME);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() == VIDEO.len() as u64) {
        return Ok(path);
    }
    std::fs::create_dir_all(&dir)?;
    // (under another name first, so that the player never reads half of it)
    let part = dir.join(format!("{NAME}.{}.part", std::process::id()));
    let done = std::fs::write(&part, VIDEO).and_then(|_| std::fs::rename(&part, &path));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done.map(|_| path)
}

/// Takes it away again: the add-on was switched off, or the player quits.
pub fn remove() {
    if let Some(dir) = cache() {
        remove_from(dir);
    }
}

fn remove_from(dir: PathBuf) {
    let _ = std::fs::remove_file(dir.join(NAME));
    // (only when nothing else is in it)
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_video_is_written_once_and_taken_away() {
        let dir = std::env::temp_dir().join(format!("ump-idle-test-{}", std::process::id()));
        let path = file_in(dir.clone()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), VIDEO);
        assert_eq!(&VIDEO[4..8], b"ftyp", "an MP4 file");
        // half of it is written anew, all of it is left alone
        std::fs::write(&path, b"half").unwrap();
        file_in(dir.clone()).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), VIDEO.len() as u64);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        remove_from(dir.clone());
        assert!(!dir.exists());
    }
}
