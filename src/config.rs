//! The settings file: slideshow options and the move menu. The source
//! folders live in the saved state; an old `[[source]]` list here is taken
//! over once, on the first start without one.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::menu::{Label, MenuNode, NodeKind};

pub const EXAMPLE: &str = include_str!("../config.example.toml");

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Seconds each photo stays on screen while autoplay is on.
    pub photo_duration: f64,
    pub shuffle: bool,
    /// Start with autoplay on (Space toggles it).
    pub autoplay: bool,
    pub fullscreen: bool,
    /// Skip move targets that lie inside a source scanned with subfolders,
    /// so already sorted files don't come back into the slideshow.
    pub exclude_move_targets: bool,
    /// Font for the on-screen menu and messages; empty means mpv's default.
    pub font: String,
    /// Old place of the source folders; read only until the state has its own list.
    pub source: Vec<Source>,
    #[serde(rename = "move")]
    pub moves: Vec<RawNode>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            photo_duration: 5.0,
            shuffle: false,
            autoplay: true,
            fullscreen: false,
            exclude_move_targets: true,
            font: String::new(),
            source: Vec::new(),
            moves: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: String,
    /// Also take files from the folder's subfolders.
    #[serde(default)]
    pub subfolders: bool,
}

/// A move menu entry as written in the file: a folder (`path`) or a category (`items`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawNode {
    pub name: String,
    pub path: Option<String>,
    #[serde(default)]
    pub items: Vec<RawNode>,
}

/// `$XDG_CONFIG_HOME/slider/config.toml`, or `~/.config/slider/config.toml`.
pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("slider").join("config.toml")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Expands a leading `~` to the home folder.
pub fn expand(path: &str) -> PathBuf {
    if path == "~" {
        home()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// Reads the config. A missing file at the default location is created from
/// the example, so there is something to edit; the returned flag says so.
pub fn load(path: &Path, create_if_missing: bool) -> Result<(Config, bool), String> {
    if !path.exists() {
        if !create_if_missing {
            return Err(format!("Config not found: {}", path.display()));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
        }
        std::fs::write(path, EXAMPLE)
            .map_err(|e| format!("Can't write {}: {e}", path.display()))?;
        return Ok((parse(EXAMPLE)?, true));
    }
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    parse(&text)
        .map(|c| (c, false))
        .map_err(|e| format!("{}:\n{e}", path.display()))
}

pub fn parse(text: &str) -> Result<Config, String> {
    let config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
    if config.photo_duration.is_nan() || config.photo_duration <= 0.0 {
        return Err("photo_duration must be above 0".into());
    }
    Ok(config)
}

/// Turns the raw entries into the menu tree and checks it: every entry is
/// either a folder or a non-empty category, and hotkeys are unique per level.
pub fn build_menu(raw: &[RawNode]) -> Result<Vec<MenuNode>, String> {
    build_level(raw, &[])
}

fn build_level(raw: &[RawNode], trail: &[&str]) -> Result<Vec<MenuNode>, String> {
    let mut nodes: Vec<MenuNode> = Vec::with_capacity(raw.len());
    for item in raw {
        let label = Label::parse(&item.name);
        let mut here: Vec<&str> = trail.to_vec();
        here.push(&label.text);
        let where_ = here.join(" › ");
        if label.text.trim().is_empty() {
            return Err(format!(
                "A move entry in “{}” has an empty name",
                trail.join(" › ")
            ));
        }
        let kind = match (&item.path, item.items.is_empty()) {
            (Some(_), false) => {
                return Err(format!("“{where_}” has both `path` and `items`: pick one"));
            }
            (None, true) => {
                return Err(format!(
                    "“{where_}” needs a `path` (folder) or `items` (category)"
                ));
            }
            (Some(p), true) => NodeKind::Folder(expand(p)),
            (None, false) => NodeKind::Category(build_level(&item.items, &here)?),
        };
        if let Some(key) = label.key
            && let Some(other) = nodes.iter().find(|n| n.label.key == Some(key))
        {
            return Err(format!(
                "Hotkey “{}” is used twice in the same menu: “{}” and “{}”",
                label.key_char().unwrap_or(key),
                other.label.text,
                label.text
            ));
        }
        nodes.push(MenuNode { label, kind });
    }
    Ok(nodes)
}

/// All folder paths in the tree.
pub fn move_targets(nodes: &[MenuNode], out: &mut Vec<PathBuf>) {
    for n in nodes {
        match &n.kind {
            NodeKind::Folder(p) => out.push(p.clone()),
            NodeKind::Category(items) => move_targets(items, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let c = parse(EXAMPLE).unwrap();
        build_menu(&c.moves).unwrap();
    }

    #[test]
    fn nested_categories_and_top_level_folders() {
        let c = parse(
            r#"
            [[move]]
            name = "[L]andscapes"
              [[move.items]]
              name = "Mountains"
                [[move.items.items]]
                name = "[A]lps"
                path = "/a"
            [[move]]
            name = "[T]rash"
            path = "/t"
            "#,
        )
        .unwrap();
        let m = build_menu(&c.moves).unwrap();
        assert_eq!(m.len(), 2);
        let NodeKind::Category(l) = &m[0].kind else {
            panic!()
        };
        let NodeKind::Category(mt) = &l[0].kind else {
            panic!()
        };
        assert!(matches!(&mt[0].kind, NodeKind::Folder(p) if p == Path::new("/a")));
        assert!(matches!(&m[1].kind, NodeKind::Folder(_)));
    }

    #[test]
    fn rejects_duplicate_hotkeys_in_a_level() {
        let c = parse(
            r#"
            [[move]]
            name = "[F]orest"
            path = "/f"
            [[move]]
            name = "[f]ields"
            path = "/g"
            "#,
        )
        .unwrap();
        assert!(build_menu(&c.moves).unwrap_err().contains("twice"));
    }

    #[test]
    fn rejects_entry_without_path_or_items() {
        let c = parse("[[move]]\nname = \"X\"\n").unwrap();
        assert!(build_menu(&c.moves).is_err());
    }
}
