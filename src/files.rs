//! Finding media in the source folders, and moving files with undo.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

const EXTENSIONS: &[&str] = &[
    // photos
    "jpg", "jpeg", "jpe", "png", "gif", "webp", "heic", "heif", "avif", "bmp", "tif", "tiff", "jxl",
    // videos
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg", "mpeg", "mts", "m2ts", "3gp",
];

pub fn is_media(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn is_hidden(name: &OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

/// Media files in `dir`, and in its subfolders when asked, sorted by path.
/// Hidden files and folders are skipped, and so are the folders in `skip`.
/// Unreadable folders are reported in `errors` and skipped.
pub fn scan(
    dir: &Path,
    subfolders: bool,
    skip: &HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
    errors: &mut Vec<String>,
) {
    let start = out.len();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                errors.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        for entry in entries.flatten() {
            if is_hidden(&entry.file_name()) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            // Links are followed for files only, so a link loop can't trap the scan.
            if kind.is_dir() {
                if subfolders && !skip.contains(&path) {
                    pending.push(path);
                }
            } else if (kind.is_file() || (kind.is_symlink() && path.is_file())) && is_media(&path) {
                out.push(path);
            }
        }
    }
    out[start..].sort();
}

/// One done move, kept so it can be undone.
#[derive(Debug, Clone)]
pub struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
    /// Where the file stood in mpv's playlist.
    pub index: i64,
    /// Where it stood in the library's plain order.
    pub place: usize,
}

/// Moves `file` into `dir` (created if missing). A name already taken there
/// gets a number: `photo (1).jpg`. Returns the new path.
pub fn move_into(file: &Path, dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = file
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file"))?;
    let target = free_name(&dir.join(name));
    relocate(file, &target)?;
    Ok(target)
}

/// Puts a moved file back where it came from.
pub fn move_back(m: &Moved) -> io::Result<()> {
    if m.from.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists again", m.from.display()),
        ));
    }
    if let Some(dir) = m.from.parent() {
        std::fs::create_dir_all(dir)?;
    }
    relocate(&m.to, &m.from)
}

/// Moves a file to the system Trash (with Finder's "Put Back"). Returns
/// where it landed, so the move can be undone.
#[cfg(target_os = "macos")]
pub fn trash(file: &Path) -> io::Result<PathBuf> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
    let mut landed = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut landed))
        .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
    landed
        .and_then(|u| u.path())
        .map(|p| PathBuf::from(p.to_string()))
        .ok_or_else(|| io::Error::other("the Trash didn't say where the file went"))
}

#[cfg(not(target_os = "macos"))]
pub fn trash(_file: &Path) -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Trash isn't supported on this system yet",
    ))
}

/// Renames, or copies and deletes when the target is on another disk.
fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            std::fs::copy(from, to)?;
            if let Err(e) = std::fs::remove_file(from) {
                let _ = std::fs::remove_file(to);
                return Err(e);
            }
            Ok(())
        }
        other => other,
    }
}

fn free_name(wanted: &Path) -> PathBuf {
    if !wanted.exists() {
        return wanted.to_path_buf();
    }
    let stem = wanted
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = wanted
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1..)
        .map(|n| wanted.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("some free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("slider-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn scan_respects_subfolders_hidden_and_skip() {
        let d = temp_dir("scan");
        for f in [
            "b.JPG",
            "a.mp4",
            "note.txt",
            ".hidden.jpg",
            "sub/c.png",
            "sorted/d.png",
            ".git/e.png",
        ] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        let mut out = Vec::new();
        let mut errors = Vec::new();
        scan(&d, false, &HashSet::new(), &mut out, &mut errors);
        assert_eq!(out, vec![d.join("a.mp4"), d.join("b.JPG")]);

        out.clear();
        let skip = HashSet::from([d.join("sorted")]);
        scan(&d, true, &skip, &mut out, &mut errors);
        assert_eq!(
            out,
            vec![d.join("a.mp4"), d.join("b.JPG"), d.join("sub/c.png")]
        );
        assert!(errors.is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn trash_and_put_back() {
        let d = temp_dir("trash");
        let f = d.join("slider-trash-test.jpg");
        std::fs::write(&f, b"x").unwrap();
        let landed = trash(&f).unwrap();
        assert!(!f.exists());
        assert!(landed.exists());
        move_back(&Moved {
            from: f.clone(),
            to: landed.clone(),
            index: 0,
            place: 0,
        })
        .unwrap();
        assert!(f.exists() && !landed.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn move_numbers_clashes_and_undoes() {
        let d = temp_dir("move");
        let src = d.join("in/p.jpg");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, b"1").unwrap();
        std::fs::create_dir_all(d.join("out")).unwrap();
        std::fs::write(d.join("out/p.jpg"), b"0").unwrap();

        let to = move_into(&src, &d.join("out")).unwrap();
        assert_eq!(to, d.join("out/p (1).jpg"));
        assert!(!src.exists());

        move_back(&Moved {
            from: src.clone(),
            to: to.clone(),
            index: 0,
            place: 0,
        })
        .unwrap();
        assert_eq!(std::fs::read(&src).unwrap(), b"1");
        assert!(!to.exists());

        let new_dir = move_into(&src, &d.join("new/deep")).unwrap();
        assert!(new_dir.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
