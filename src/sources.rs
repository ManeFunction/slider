//! The source folders and the panel that lists them (O): which folders play,
//! and whether their subfolders play too.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use winit::keyboard::KeyCode;

use crate::files;
use crate::hints::{self, Line, Measure, Placed};
use crate::menu::{Rect, text_width};

/// A folder the slideshow plays from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    /// Also take files from the folder's subfolders.
    #[serde(default)]
    pub subfolders: bool,
}

/// A subfolder shown in an unfolded source.
#[derive(Debug, Clone, PartialEq)]
pub struct SubRow {
    pub depth: usize,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    /// The source at this index.
    Source(usize),
    /// Subfolder `sub` of source `source`.
    Sub { source: usize, sub: usize },
    /// The shuffle switch at the bottom.
    Shuffle,
    /// The "exclude move targets" switch below it.
    Exclude,
}

/// The switch rows below the folders: shuffle and exclude move targets.
const SWITCHES: usize = 2;

/// Folders listed per unfolded source, at most; deeper trees are cut.
const TREE_LIMIT: usize = 2000;

/// The line above the panel.
pub fn header() -> Line {
    vec![
        hints::plain("Sources   ↑↓ · Enter subfolders"),
        hints::button("[A]dd", KeyCode::KeyA),
        hints::button("⌫ remove", KeyCode::Backspace),
        hints::close_button(),
    ]
}
pub const EMPTY: &str = "No folders yet: A adds one, or drop folders here";

/// What the panel shows besides the sources themselves: whether each has
/// subfolders and, for unfolded ones, the tree. Read from disk on `refresh`.
#[derive(Debug, Default)]
pub struct Panel {
    /// Index into `rows()`.
    pub cursor: usize,
    /// The first scrolled row on screen.
    pub scroll: usize,
    /// The next layout scrolls to the cursor (set when keys move it).
    follow: bool,
    has_subfolders: HashMap<PathBuf, bool>,
    trees: HashMap<PathBuf, (Vec<SubRow>, bool)>,
}

impl Panel {
    /// Reads the folders again: which sources have subfolders, and the trees
    /// of the unfolded ones.
    pub fn refresh(&mut self, sources: &[Source], skip: &HashSet<PathBuf>) {
        self.has_subfolders.clear();
        self.trees.clear();
        for s in sources {
            self.has_subfolders
                .insert(s.path.clone(), files::has_subfolders(&s.path, skip));
            if s.subfolders {
                self.trees
                    .insert(s.path.clone(), files::subfolders(&s.path, skip, TREE_LIMIT));
            }
        }
    }

    pub fn has_subfolders(&self, source: &Source) -> bool {
        self.has_subfolders
            .get(&source.path)
            .copied()
            .unwrap_or(false)
    }

    /// The subfolders shown under an unfolded source, and whether the list was cut.
    pub fn tree(&self, source: &Source) -> (&[SubRow], bool) {
        match self.trees.get(&source.path) {
            Some((rows, cut)) if source.subfolders => (rows, *cut),
            _ => (&[], false),
        }
    }

    /// Every row, top to bottom; the two switches are always last.
    pub fn rows(&self, sources: &[Source]) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, s) in sources.iter().enumerate() {
            rows.push(Row::Source(i));
            let (tree, _) = self.tree(s);
            rows.extend((0..tree.len()).map(|sub| Row::Sub { source: i, sub }));
        }
        rows.push(Row::Shuffle);
        rows.push(Row::Exclude);
        rows
    }

    pub fn row_at_cursor(&self, sources: &[Source]) -> Row {
        let rows = self.rows(sources);
        rows[self.cursor.min(rows.len() - 1)]
    }

    pub fn step(&mut self, sources: &[Source], delta: isize) {
        let n = self.rows(sources).len() as isize;
        self.cursor = (self.cursor as isize + delta).rem_euclid(n) as usize;
        self.follow = true;
    }

    /// Makes the next layout scroll the cursor into view.
    pub fn reveal(&mut self) {
        self.follow = true;
    }

    /// Puts the cursor on the row of source `index`.
    pub fn select_source(&mut self, sources: &[Source], index: usize) {
        if let Some(i) = self
            .rows(sources)
            .iter()
            .position(|r| *r == Row::Source(index))
        {
            self.cursor = i;
            self.follow = true;
        }
    }

    /// Keeps the cursor on a row after the list has changed.
    pub fn clamp(&mut self, sources: &[Source]) {
        self.cursor = self.cursor.min(self.rows(sources).len() - 1);
    }

    /// Places the panel in the bottom-left corner, its lower edge at `bottom`.
    /// Folder rows scroll, so that the cursor stays in view; the switches
    /// stay at the bottom.
    pub fn layout(
        &mut self,
        sources: &[Source],
        font_size: f64,
        bottom: f64,
        measure: Measure,
    ) -> PanelLayout {
        let pad = font_size * 0.7;
        let row_h = font_size * 1.6;
        let margin = font_size;
        let gap = font_size * 0.3;
        let indent = font_size * 1.2;
        let sign = font_size * 1.1;

        let rows = self.rows(sources);
        let folder_rows = rows.len() - SWITCHES;
        // Room for the folder rows: from the top margin down to `bottom`, less
        // the header, the switch rows and the padding.
        let room = bottom - margin - row_h - gap - row_h * SWITCHES as f64 - pad * 2.0;
        let fit = ((room / row_h).floor() as usize).max(3);
        let visible = folder_rows.min(fit);
        if std::mem::take(&mut self.follow) && self.cursor < folder_rows {
            if self.cursor < self.scroll {
                self.scroll = self.cursor;
            } else if self.cursor >= self.scroll + visible {
                self.scroll = self.cursor + 1 - visible;
            }
        }
        self.scroll = self.scroll.min(folder_rows - visible);

        let mut width = text_width(EMPTY, font_size) + pad * 2.0;
        for row in &rows {
            let text = match *row {
                Row::Source(i) => {
                    sign + gap + text_width(&display_path(&sources[i].path), font_size)
                }
                Row::Sub { source, sub } => {
                    let (tree, _) = self.tree(&sources[source]);
                    sign + gap
                        + indent * (tree[sub].depth + 1) as f64
                        + text_width(&tree[sub].name, font_size)
                }
                Row::Shuffle => text_width("Shuffle   off", font_size),
                Row::Exclude => text_width("Exclude move targets   off", font_size),
            };
            width = width.max(text + pad * 2.0);
        }

        // The header and the list share one width.
        let width = width.max(hints::width(&header(), font_size * 0.8, measure) + pad * 2.0);
        let list_rows = visible.max(1);
        let body_h = row_h * (list_rows + SWITCHES) as f64 + pad * 2.0;
        let top = bottom - body_h;
        let header = Rect {
            x: margin,
            y: top - gap - row_h,
            w: width,
            h: row_h,
        };
        let hints = hints::place(
            &[self::header()],
            header.x + pad,
            header.y,
            row_h,
            font_size * 0.8,
            measure,
        );
        let body = Rect {
            x: margin,
            y: top,
            w: width,
            h: body_h,
        };
        let mut out = Vec::new();
        for (slot, i) in (self.scroll..self.scroll + visible).enumerate() {
            let y = top + pad / 2.0 + row_h * slot as f64;
            out.push(placed(
                rows[i], i, margin, y, width, row_h, pad, sign, indent, self, sources,
            ));
        }
        for (k, row) in [Row::Shuffle, Row::Exclude].into_iter().enumerate() {
            let y = top + pad * 1.5 + row_h * (list_rows + k) as f64;
            out.push(placed(
                row,
                folder_rows + k,
                margin,
                y,
                width,
                row_h,
                pad,
                sign,
                indent,
                self,
                sources,
            ));
        }
        PanelLayout {
            font_size,
            header,
            hints,
            body,
            rows: out,
            more_above: self.scroll > 0,
            more_below: self.scroll + visible < folder_rows,
        }
    }

    /// Scrolls the folder rows by `delta` rows, as the mouse wheel does.
    pub fn scroll_by(&mut self, sources: &[Source], delta: isize) {
        let folder_rows = self.rows(sources).len() - SWITCHES;
        self.scroll = (self.scroll as isize + delta).clamp(0, folder_rows as isize) as usize;
    }
}

#[allow(clippy::too_many_arguments)]
fn placed(
    row: Row,
    index: usize,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    pad: f64,
    sign: f64,
    indent: f64,
    panel: &Panel,
    sources: &[Source],
) -> PlacedRow {
    let toggle = match row {
        Row::Source(i) if panel.has_subfolders(&sources[i]) => Some(Rect {
            x: x + pad - sign * 0.15,
            y: y + (h - sign) / 2.0,
            w: sign,
            h: sign,
        }),
        _ => None,
    };
    let text_x = match row {
        Row::Source(_) => x + pad + sign + sign * 0.3,
        Row::Sub { source, sub } => {
            let (tree, _) = panel.tree(&sources[source]);
            x + pad + sign + sign * 0.3 + indent * (tree[sub].depth + 1) as f64
        }
        Row::Shuffle | Row::Exclude => x + pad,
    };
    PlacedRow {
        row,
        index,
        rect: Rect { x, y, w, h },
        toggle,
        text_x,
    }
}

#[derive(Debug, Clone)]
pub struct PlacedRow {
    pub row: Row,
    /// Its index in `Panel::rows`.
    pub index: usize,
    pub rect: Rect,
    /// The [+]/[−] box of a source with subfolders.
    pub toggle: Option<Rect>,
    pub text_x: f64,
}

#[derive(Debug, Clone)]
pub struct PanelLayout {
    pub font_size: f64,
    pub header: Rect,
    pub hints: Vec<Placed>,
    pub body: Rect,
    pub rows: Vec<PlacedRow>,
    pub more_above: bool,
    pub more_below: bool,
}

/// What a click landed on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    Toggle(usize),
    Row(usize),
}

impl PanelLayout {
    pub fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        for r in &self.rows {
            if let (Some(t), Row::Source(i)) = (r.toggle, r.row) {
                // A little wider than the box, so it is easy to hit.
                let grow = t.w * 0.25;
                let area = Rect {
                    x: t.x - grow,
                    y: r.rect.y,
                    w: t.w + grow * 2.0,
                    h: r.rect.h,
                };
                if area.contains(x, y) {
                    return Some(Hit::Toggle(i));
                }
            }
            if r.rect.contains(x, y) {
                return Some(Hit::Row(r.index));
            }
        }
        None
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        self.body.contains(x, y) || self.header.contains(x, y)
    }
}

/// A path with the home folder written as `~`.
pub fn display_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".into()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

/// Adds folders not already in the list; returns the index of the first one
/// given (whether new or already there).
pub fn add(sources: &mut Vec<Source>, dirs: &[PathBuf]) -> (usize, Option<usize>) {
    let mut added = 0;
    let mut first = None;
    for d in dirs {
        let d = std::path::absolute(d).unwrap_or_else(|_| d.clone());
        let at = match sources.iter().position(|s| s.path == d) {
            Some(i) => i,
            None => {
                sources.push(Source {
                    path: d,
                    subfolders: false,
                });
                added += 1;
                sources.len() - 1
            }
        };
        first.get_or_insert(at);
    }
    (added, first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(p: &str, subfolders: bool) -> Source {
        Source {
            path: PathBuf::from(p),
            subfolders,
        }
    }

    #[test]
    fn rows_list_sources_trees_and_shuffle_last() {
        let sources = vec![src("/a", true), src("/b", false)];
        let mut p = Panel::default();
        p.trees.insert(
            PathBuf::from("/a"),
            (
                vec![
                    SubRow {
                        depth: 0,
                        name: "x".into(),
                        path: PathBuf::new(),
                    },
                    SubRow {
                        depth: 1,
                        name: "y".into(),
                        path: PathBuf::new(),
                    },
                ],
                false,
            ),
        );
        assert_eq!(
            p.rows(&sources),
            vec![
                Row::Source(0),
                Row::Sub { source: 0, sub: 0 },
                Row::Sub { source: 0, sub: 1 },
                Row::Source(1),
                Row::Shuffle,
                Row::Exclude
            ]
        );
        // A folded source hides its tree even if one is cached.
        let folded = vec![src("/a", false), src("/b", false)];
        assert_eq!(p.rows(&folded).len(), 4);
        p.select_source(&sources, 1);
        assert_eq!(p.cursor, 3);
        p.step(&sources, 3);
        assert_eq!(p.cursor, 0);
    }

    #[test]
    fn scrolling_keeps_the_cursor_in_view() {
        let sources: Vec<Source> = (0..50).map(|i| src(&format!("/{i}"), false)).collect();
        let mut p = Panel {
            cursor: 40,
            ..Panel::default()
        };
        p.reveal();
        let l = p.layout(&sources, 10.0, 200.0, &text_width);
        let shown: Vec<usize> = l.rows.iter().map(|r| r.index).collect();
        assert!(shown.contains(&40));
        assert_eq!(shown[shown.len() - 2..], [50, 51]); // the switch rows
        assert!(l.more_above && l.more_below);
    }

    #[test]
    fn add_skips_folders_already_listed() {
        let mut s = vec![src("/a", true)];
        let (added, first) = add(&mut s, &[PathBuf::from("/b"), PathBuf::from("/a")]);
        assert_eq!((added, first), (1, Some(1)));
        assert_eq!(s.len(), 2);
        assert!(s[0].subfolders);
    }
}
