//! What the app remembers between sessions, kept next to the config as
//! `<config name>.state.toml`, so the hand-written config is never rewritten.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::RawNode;
use crate::sources::Source;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub autoplay: Option<bool>,
    pub shuffle: Option<bool>,
    pub exclude_move_targets: Option<bool>,
    pub photo_duration: Option<f64>,
    pub fullscreen: Option<bool>,
    pub show_info: Option<bool>,
    pub show_counter: Option<bool>,
    pub show_path: Option<bool>,
    pub preview_scrolls_down: Option<bool>,
    /// The file on screen when the app was closed.
    pub last_file: Option<PathBuf>,
    /// Its place in the plain order, used when the file is gone.
    pub last_index: Option<usize>,
    /// The folders to play (edited in the sources panel). `None` before the
    /// first save, when the config's old `[[source]]` list is taken instead.
    pub sources: Option<Vec<Source>>,
    /// The move menu, once it was edited in the app. `None` before that, when
    /// the config's `[[move]]` entries are used.
    #[serde(rename = "move")]
    pub moves: Option<Vec<RawNode>>,
}

/// `config.toml` → `config.state.toml`.
pub fn path_for(config: &Path) -> PathBuf {
    config.with_extension("state.toml")
}

/// A missing or unreadable file gives the empty state. A file that doesn't
/// parse is kept as `.broken`, so the folder list in it isn't lost.
pub fn load(path: &Path) -> State {
    let Ok(text) = std::fs::read_to_string(path) else {
        return State::default();
    };
    toml::from_str(&text).unwrap_or_else(|e| {
        eprintln!("slider: {}: {e}", path.display());
        let _ = std::fs::write(path.with_extension("broken"), &text);
        State::default()
    })
}

/// Writes through a temporary file, so a crash can't leave half a file.
pub fn save(path: &Path, state: &State) -> std::io::Result<()> {
    let text = toml::to_string(state).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_tolerates_garbage() {
        let dir = std::env::temp_dir().join(format!("slider-state-{}", std::process::id()));
        let p = path_for(&dir.join("config.toml"));
        assert_eq!(p, dir.join("config.state.toml"));
        let s = State {
            autoplay: Some(false),
            shuffle: Some(true),
            photo_duration: Some(7.0),
            last_file: Some(PathBuf::from("/x/Фото 1.jpg")),
            last_index: Some(3),
            sources: Some(vec![
                Source {
                    path: PathBuf::from("/a"),
                    subfolders: true,
                },
                Source {
                    path: PathBuf::from("/b b"),
                    subfolders: false,
                },
            ]),
            moves: Some(vec![RawNode {
                name: "[L]ater".into(),
                path: None,
                items: Some(vec![RawNode {
                    name: "A".into(),
                    path: Some("~/A".into()),
                    items: None,
                }]),
            }]),
            ..State::default()
        };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
        std::fs::write(&p, "not = [toml").unwrap();
        assert_eq!(load(&p), State::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
