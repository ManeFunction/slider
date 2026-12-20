//! All files of the slideshow in their natural order (sources in config
//! order, each sorted by path), and the play orders built from it.
//!
//! mpv's playlist always starts at the file to show: in order, the files
//! after it follow and the ones before it come after the wrap-around (the
//! playlist loops, so this plays the same as the plain order); shuffled, the
//! rest follow in random order.

use std::path::{Path, PathBuf};

use std::collections::HashSet;

use rand::seq::SliceRandom;

use crate::files;
use crate::sources::Source;

#[derive(Debug, Default)]
pub struct Library {
    files: Vec<PathBuf>,
    /// The source folders the files came from.
    roots: Vec<PathBuf>,
}

impl Library {
    #[cfg(test)]
    pub fn new(files: Vec<PathBuf>, roots: Vec<PathBuf>) -> Self {
        Self { files, roots }
    }

    /// Reads the sources, in their order; unreadable folders go to `errors`.
    /// Folders in `skip` (move targets) are left out.
    pub fn scan(sources: &[Source], skip: &HashSet<PathBuf>, errors: &mut Vec<String>) -> Self {
        let mut files = Vec::new();
        let mut roots = Vec::new();
        for s in sources {
            files::scan(&s.path, s.subfolders, skip, &mut files, errors);
            roots.push(s.path.clone());
        }
        // A folder given twice, or nested in another source, must not repeat files.
        let mut seen = HashSet::new();
        files.retain(|f| seen.insert(f.clone()));
        Self { files, roots }
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn position(&self, path: &Path) -> Option<usize> {
        self.files.iter().position(|f| f == path)
    }

    /// Takes a file out (it was moved away); returns where it stood.
    pub fn remove(&mut self, path: &Path) -> Option<usize> {
        let i = self.position(path)?;
        self.files.remove(i);
        Some(i)
    }

    /// Puts a file back at `index` (an undone move).
    pub fn insert(&mut self, index: usize, path: PathBuf) {
        if self.position(&path).is_none() {
            self.files.insert(index.min(self.files.len()), path);
        }
    }

    /// The first file of the source folder that the file at `index` comes from.
    pub fn folder_start(&self, index: usize) -> usize {
        let Some(path) = self.files.get(index) else {
            return 0;
        };
        // Sources can nest; the deepest one that holds the file wins.
        let root = self
            .roots
            .iter()
            .filter(|r| path.starts_with(r))
            .max_by_key(|r| r.components().count());
        root.and_then(|r| self.files.iter().position(|f| f.starts_with(r)))
            .unwrap_or(0)
    }

    /// The file to start from: `path` if it is still here; otherwise, in order,
    /// whatever now stands at its old `index` (the next file), else the first.
    pub fn start(&self, path: Option<&Path>, index: Option<usize>, shuffle: bool) -> usize {
        if let Some(i) = path.and_then(|p| self.position(p)) {
            return i;
        }
        if shuffle || self.files.is_empty() {
            return if shuffle && !self.files.is_empty() {
                rand::random_range(0..self.files.len())
            } else {
                0
            };
        }
        index.filter(|&i| i < self.files.len()).unwrap_or(0)
    }

    /// The play order beginning with the file at `start`.
    pub fn order(&self, start: usize, shuffle: bool) -> Vec<PathBuf> {
        if self.files.is_empty() {
            return Vec::new();
        }
        let start = start.min(self.files.len() - 1);
        let mut out: Vec<PathBuf> = Vec::with_capacity(self.files.len());
        out.extend_from_slice(&self.files[start..]);
        out.extend_from_slice(&self.files[..start]);
        if shuffle {
            out[1..].shuffle(&mut rand::rng());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Library {
        Library::new(
            ["/a", "/b", "/c", "/d"].iter().map(PathBuf::from).collect(),
            vec![],
        )
    }

    #[test]
    fn in_order_rotates_to_the_start_file() {
        let l = lib();
        let o = l.order(2, false);
        assert_eq!(o, ["/c", "/d", "/a", "/b"].map(PathBuf::from));
    }

    #[test]
    fn shuffled_keeps_the_start_file_first() {
        let l = lib();
        let o = l.order(1, true);
        assert_eq!(o[0], PathBuf::from("/b"));
        let mut rest = o[1..].to_vec();
        rest.sort();
        assert_eq!(rest, ["/a", "/c", "/d"].map(PathBuf::from));
    }

    #[test]
    fn start_falls_back_to_the_next_file() {
        let mut l = lib();
        assert_eq!(l.start(Some(Path::new("/c")), Some(2), false), 2);
        // "/c" was moved away while we were off: start at what follows it.
        l.remove(Path::new("/c"));
        assert_eq!(l.start(Some(Path::new("/c")), Some(2), false), 2);
        assert_eq!(l.order(2, false)[0], PathBuf::from("/d"));
        // Past the end: from the top.
        assert_eq!(l.start(None, Some(9), false), 0);
    }

    #[test]
    fn folder_start_finds_the_source_folder() {
        let files = [
            "/in/a.jpg",
            "/in/sub/b.jpg",
            "/in/z.jpg",
            "/cam/c.jpg",
            "/cam/d.jpg",
        ];
        let l = Library::new(
            files.iter().map(PathBuf::from).collect(),
            vec![PathBuf::from("/in"), PathBuf::from("/cam")],
        );
        assert_eq!(l.folder_start(4), 3);
        assert_eq!(l.folder_start(2), 0);
        assert_eq!(l.folder_start(1), 0);
        assert_eq!(Library::default().folder_start(0), 0);
    }

    #[test]
    fn remove_and_insert_back() {
        let mut l = lib();
        assert_eq!(l.remove(Path::new("/b")), Some(1));
        l.insert(1, PathBuf::from("/b"));
        assert_eq!(l.order(0, false), lib().order(0, false));
    }
}
