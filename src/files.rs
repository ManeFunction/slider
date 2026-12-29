//! Finding media in the source folders, and moving files with undo.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

const PHOTOS: &[&str] = &[
    "jpg", "jpeg", "jpe", "png", "gif", "webp", "heic", "heif", "avif", "bmp", "tif", "tiff", "jxl",
];
const VIDEOS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg", "mpeg", "mts", "m2ts", "3gp",
];

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub fn is_photo(path: &Path) -> bool {
    has_extension(path, PHOTOS)
}

pub fn is_media(path: &Path) -> bool {
    is_photo(path) || has_extension(path, VIDEOS)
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

/// The subfolders `scan` would enter: not hidden, not in `skip`, not links.
fn child_dirs(dir: &Path, skip: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !is_hidden(&e.file_name()))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| !skip.contains(p))
        .collect();
    dirs.sort();
    dirs
}

pub fn has_subfolders(dir: &Path, skip: &HashSet<PathBuf>) -> bool {
    !child_dirs(dir, skip).is_empty()
}

/// All subfolders of `dir` that `scan` enters, depth first and sorted, as
/// (depth, name) with depth 0 for direct children. Stops after `limit`
/// folders; the flag says the list was cut.
pub fn subfolders(
    dir: &Path,
    skip: &HashSet<PathBuf>,
    limit: usize,
) -> (Vec<crate::sources::SubRow>, bool) {
    let mut out = Vec::new();
    let mut pending: Vec<(usize, PathBuf)> = child_dirs(dir, skip)
        .into_iter()
        .rev()
        .map(|p| (0, p))
        .collect();
    while let Some((depth, path)) = pending.pop() {
        if out.len() >= limit {
            return (out, true);
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        pending.extend(
            child_dirs(&path, skip)
                .into_iter()
                .rev()
                .map(|p| (depth + 1, p)),
        );
        out.push(crate::sources::SubRow { depth, name, path });
    }
    (out, false)
}

/// What a system dialog asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dialog {
    /// Folders for the slideshow.
    Sources,
    /// Folders for the move menu.
    Targets,
    /// Another folder for one move menu entry.
    TargetPath,
    /// A file to read the move menu from.
    Import,
    /// A file to write the move menu to.
    Export,
}

/// Asks with the system's file dialog (run off the main thread: it blocks
/// until the dialog closes). Cancel gives an empty list.
pub fn ask(dialog: Dialog) -> io::Result<Vec<PathBuf>> {
    #[cfg(target_os = "macos")]
    let out = {
        let pick = match dialog {
            Dialog::Sources => {
                "choose folder with prompt \"Add folders to the slideshow\" with multiple selections allowed"
            }
            Dialog::Targets => {
                "choose folder with prompt \"Add folders to the move menu\" with multiple selections allowed"
            }
            Dialog::TargetPath => "{choose folder with prompt \"Pick the folder for this entry\"}",
            Dialog::Import => "{choose file with prompt \"Import move folders\"}",
            Dialog::Export => {
                "{choose file name with prompt \"Export move folders\" default name \"slider-folders.toml\"}"
            }
        };
        let pick = format!("set picked to {pick}");
        std::process::Command::new("osascript")
            .args([
                "-e",
                "tell me to activate",
                "-e",
                &pick,
                "-e",
                "set out to \"\"",
                "-e",
                "repeat with f in picked",
                "-e",
                "set out to out & POSIX path of (contents of f) & linefeed",
                "-e",
                "end repeat",
                "-e",
                "return out",
            ])
            .output()?
    };
    #[cfg(not(target_os = "macos"))]
    let out = {
        let args: &[&str] = match dialog {
            Dialog::Sources => &[
                "--directory",
                "--multiple",
                "--separator=\n",
                "--title=Add folders to the slideshow",
            ],
            Dialog::Targets => &[
                "--directory",
                "--multiple",
                "--separator=\n",
                "--title=Add folders to the move menu",
            ],
            Dialog::TargetPath => &["--directory", "--title=Pick the folder for this entry"],
            Dialog::Import => &["--title=Import move folders"],
            Dialog::Export => &[
                "--save",
                "--confirm-overwrite",
                "--filename=slider-folders.toml",
                "--title=Export move folders",
            ],
        };
        std::process::Command::new("zenity")
            .arg("--file-selection")
            .args(args)
            .output()?
    };
    // A cancelled dialog exits with an error and prints nothing on stdout.
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| PathBuf::from(l.trim_end_matches('/')))
        .map(|p| {
            if p.as_os_str().is_empty() {
                PathBuf::from("/")
            } else {
                p
            }
        })
        .collect())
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
    /// It went to the Trash, not to a folder.
    pub trashed: bool,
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

/// Makes an undone move again. Returns where the file landed this time.
pub fn move_again(m: &Moved) -> io::Result<PathBuf> {
    if m.trashed {
        return trash(&m.from);
    }
    move_into(&m.from, m.to.parent().unwrap_or(Path::new("/")))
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

        // The tree the sources panel shows: the same folders scan enters.
        std::fs::create_dir_all(d.join("sub/deep/er")).unwrap();
        std::fs::create_dir_all(d.join("alpha")).unwrap();
        assert!(has_subfolders(&d, &skip));
        assert!(!has_subfolders(&d.join("alpha"), &skip));
        let (tree, cut) = subfolders(&d, &skip, 100);
        let flat: Vec<(usize, &str)> = tree.iter().map(|r| (r.depth, r.name.as_str())).collect();
        assert_eq!(flat, vec![(0, "alpha"), (0, "sub"), (1, "deep"), (2, "er")]);
        assert!(!cut);
        assert!(subfolders(&d, &skip, 2).1);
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
            trashed: true,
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

        let m = Moved {
            from: src.clone(),
            to: to.clone(),
            index: 0,
            place: 0,
            trashed: false,
        };
        move_back(&m).unwrap();
        assert_eq!(std::fs::read(&src).unwrap(), b"1");
        assert!(!to.exists());

        assert_eq!(move_again(&m).unwrap(), to);
        assert!(to.exists() && !src.exists());
        move_back(&m).unwrap();

        let new_dir = move_into(&src, &d.join("new/deep")).unwrap();
        assert!(new_dir.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
