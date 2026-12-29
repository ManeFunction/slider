//! The move menu: its tree, navigation state and on-screen layout.

use std::path::PathBuf;

use crate::hints::{self, Line, Measure, Placed};
use crate::keys;

/// A menu name with an optional hotkey letter, written as `[F]orest`.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// The name as shown, without the brackets.
    pub text: String,
    /// Index (in chars) of the hotkey letter in `text`, which is underlined.
    pub underline: Option<usize>,
    /// The hotkey as the US character of its physical key.
    pub key: Option<char>,
}

impl Label {
    pub fn parse(raw: &str) -> Label {
        let chars: Vec<char> = raw.chars().collect();
        for i in 0..chars.len().saturating_sub(2) {
            if chars[i] == '['
                && chars[i + 2] == ']'
                && let Some(key) = keys::normalize(chars[i + 1])
            {
                let mut text: String = chars[..i].iter().collect();
                text.push(chars[i + 1]);
                text.extend(&chars[i + 3..]);
                return Label {
                    text,
                    underline: Some(i),
                    key: Some(key),
                };
            }
        }
        Label {
            text: raw.to_string(),
            underline: None,
            key: None,
        }
    }

    /// The name as written in the config, with the hotkey in brackets.
    pub fn raw(&self) -> String {
        let Some(at) = self.underline else {
            return self.text.clone();
        };
        let mut out = String::with_capacity(self.text.len() + 2);
        for (i, c) in self.text.chars().enumerate() {
            if i == at {
                out.extend(['[', c, ']']);
            } else {
                out.push(c);
            }
        }
        out
    }

    /// The hotkey letter as written in the name.
    pub fn key_char(&self) -> Option<char> {
        self.underline.and_then(|i| self.text.chars().nth(i))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuNode {
    pub label: Label,
    pub kind: NodeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    Folder(PathBuf),
    Category(Vec<MenuNode>),
}

impl MenuNode {
    pub fn is_category(&self) -> bool {
        matches!(self.kind, NodeKind::Category(_))
    }
}

/// Fails when `label` has the hotkey of another entry in `level`. The entry
/// at `own` is the one being renamed and doesn't count.
pub fn check_hotkey(level: &[MenuNode], label: &Label, own: Option<usize>) -> Result<(), String> {
    let Some(key) = label.key else { return Ok(()) };
    match level
        .iter()
        .enumerate()
        .find(|(i, n)| Some(*i) != own && n.label.key == Some(key))
    {
        Some((_, other)) => Err(format!(
            "Hotkey “{}” is used twice in the same menu: “{}” and “{}”",
            label.key_char().unwrap_or(key),
            other.label.text,
            label.text
        )),
        None => Ok(()),
    }
}

/// The entries of the category that the indices in `open` lead to.
pub fn level_mut<'a>(root: &'a mut Vec<MenuNode>, open: &[usize]) -> &'a mut Vec<MenuNode> {
    let Some((&i, rest)) = open.split_first() else {
        return root;
    };
    match &mut root[i].kind {
        NodeKind::Category(sub) => level_mut(sub, rest),
        NodeKind::Folder(_) => unreachable!("only categories open"),
    }
}

/// The number key of the item at `index`: 1–9, then 0 for the tenth.
pub fn number_key(index: usize) -> Option<u8> {
    match index {
        0..=8 => Some(index as u8 + 1),
        9 => Some(0),
        _ => None,
    }
}

fn index_of_number(n: u8) -> usize {
    if n == 0 { 9 } else { n as usize - 1 }
}

/// What a choice in the menu led to.
#[derive(Debug, PartialEq)]
pub enum Choice {
    /// A category opened.
    Opened,
    /// A folder was picked: move the current file there.
    Folder {
        path: PathBuf,
        trail: Vec<String>,
    },
    Nothing,
}

/// Where the user is in the menu. The menu shows one column per level, from
/// the top level to the one being chosen in.
#[derive(Debug, Default)]
pub struct MoveMenu {
    /// Indices of the categories opened, from the top level down.
    pub open: Vec<usize>,
    /// The highlighted item in the deepest column.
    pub cursor: usize,
    /// The last folder chosen, so the next round starts highlighted there.
    last: Vec<usize>,
}

impl MoveMenu {
    /// The items of the column at `depth` (0 = top level).
    pub fn column<'a>(&self, root: &'a [MenuNode], depth: usize) -> &'a [MenuNode] {
        let mut items = root;
        for &i in &self.open[..depth] {
            match items.get(i).map(|n| &n.kind) {
                Some(NodeKind::Category(sub)) => items = sub,
                _ => return &[],
            }
        }
        items
    }

    pub fn current<'a>(&self, root: &'a [MenuNode]) -> &'a [MenuNode] {
        self.column(root, self.open.len())
    }

    /// Back to the top level, highlighting the start of the last choice.
    pub fn reset(&mut self) {
        self.open.clear();
        self.cursor = self.remembered(0);
    }

    fn remembered(&self, depth: usize) -> usize {
        if self.last.len() > depth && self.last[..depth] == self.open[..] {
            self.last[depth]
        } else {
            0
        }
    }

    pub fn step(&mut self, root: &[MenuNode], delta: isize) {
        let n = self.current(root).len() as isize;
        if n > 0 {
            self.cursor = (self.cursor as isize + delta).rem_euclid(n) as usize;
        }
    }

    /// Closes the deepest category. Returns false at the top level.
    pub fn back(&mut self) -> bool {
        match self.open.pop() {
            Some(i) => {
                self.cursor = i;
                true
            }
            None => false,
        }
    }

    /// Chooses the item at `index` in the deepest column.
    pub fn choose(&mut self, root: &[MenuNode], index: usize) -> Choice {
        let Some(node) = self.current(root).get(index) else {
            return Choice::Nothing;
        };
        match &node.kind {
            NodeKind::Category(_) => {
                self.open.push(index);
                self.cursor = self.remembered(self.open.len());
                Choice::Opened
            }
            NodeKind::Folder(path) => {
                let mut chosen = self.open.clone();
                chosen.push(index);
                let trail = self.trail(root, &chosen);
                self.last = chosen;
                self.reset();
                Choice::Folder {
                    path: path.clone(),
                    trail,
                }
            }
        }
    }

    /// Chooses the item in column `depth` (closing deeper columns first), as a click does.
    pub fn choose_at(&mut self, root: &[MenuNode], depth: usize, index: usize) -> Choice {
        if depth > self.open.len() {
            return Choice::Nothing;
        }
        self.open.truncate(depth);
        self.cursor = index;
        self.choose(root, index)
    }

    pub fn choose_highlighted(&mut self, root: &[MenuNode]) -> Choice {
        self.choose(root, self.cursor)
    }

    /// Opens the highlighted category. Returns false on anything else, so it
    /// never moves a file.
    pub fn open_highlighted(&mut self, root: &[MenuNode]) -> bool {
        let on_category = self
            .current(root)
            .get(self.cursor)
            .is_some_and(MenuNode::is_category);
        if on_category {
            self.choose_highlighted(root);
        }
        on_category
    }

    pub fn choose_number(&mut self, root: &[MenuNode], n: u8) -> Choice {
        self.choose(root, index_of_number(n))
    }

    /// Whether an item in the deepest column has `key` as its hotkey.
    pub fn has_key(&self, root: &[MenuNode], key: char) -> bool {
        self.current(root).iter().any(|n| n.label.key == Some(key))
    }

    pub fn choose_key(&mut self, root: &[MenuNode], key: char) -> Choice {
        match self
            .current(root)
            .iter()
            .position(|n| n.label.key == Some(key))
        {
            Some(i) => self.choose(root, i),
            None => Choice::Nothing,
        }
    }

    fn trail(&self, root: &[MenuNode], path: &[usize]) -> Vec<String> {
        let mut items = root;
        let mut out = Vec::new();
        for &i in path {
            let Some(node) = items.get(i) else { break };
            out.push(node.label.text.clone());
            if let NodeKind::Category(sub) = &node.kind {
                items = sub;
            }
        }
        out
    }
}

/// A rectangle in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowState {
    Plain,
    /// An opened category on the way to the deepest column.
    Open,
    /// The highlighted item in the deepest column.
    Cursor,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub depth: usize,
    pub index: usize,
    pub rect: Rect,
    pub state: RowState,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub font_size: f64,
    pub header: Rect,
    pub hints: Vec<Placed>,
    pub columns: Vec<Rect>,
    pub rows: Vec<Row>,
}

impl Layout {
    pub fn hit(&self, x: f64, y: f64) -> Option<&Row> {
        self.rows.iter().find(|r| r.rect.contains(x, y))
    }
}

/// The line above the move menu.
pub fn header() -> Line {
    vec![hints::plain("Move to…   ↑↓ Enter"), hints::close_button()]
}

/// Rough text width: the OSD font isn't measured, so this errs wide.
pub fn text_width(text: &str, font_size: f64) -> f64 {
    text.chars().count() as f64 * font_size * 0.6
}

impl MoveMenu {
    /// Places the header lines and one column per level in the top-left corner.
    /// Each column starts level with the item that opened it.
    pub fn layout(
        &self,
        root: &[MenuNode],
        font_size: f64,
        lines: &[Line],
        measure: Measure,
    ) -> Layout {
        let pad = font_size * 0.7;
        let row_h = font_size * 1.6;
        let margin = font_size;
        let num_w = font_size * 1.4;
        let arrow_w = font_size * 1.2;
        let gap = font_size * 0.3;

        let header_w = lines
            .iter()
            .map(|l| hints::width(l, font_size * 0.8, measure))
            .fold(0.0, f64::max);
        let header = Rect {
            x: margin,
            y: margin,
            w: header_w + pad * 2.0,
            h: row_h * lines.len() as f64,
        };
        let hints = hints::place(lines, margin + pad, margin, row_h, font_size * 0.8, measure);

        let mut columns = Vec::new();
        let mut rows = Vec::new();
        let mut x = margin;
        let mut top = margin + header.h + gap;
        for depth in 0..=self.open.len() {
            let items = self.column(root, depth);
            let text_w = items
                .iter()
                .map(|n| text_width(&n.label.text, font_size))
                .fold(text_width("(empty)", font_size), f64::max);
            let has_categories = items.iter().any(MenuNode::is_category);
            let w = pad + num_w + text_w + if has_categories { arrow_w } else { 0.0 } + pad;
            let count = items.len().max(1);
            columns.push(Rect {
                x,
                y: top,
                w,
                h: row_h * count as f64 + pad,
            });
            for (i, _) in items.iter().enumerate() {
                let state = if depth < self.open.len() {
                    if self.open[depth] == i {
                        RowState::Open
                    } else {
                        RowState::Plain
                    }
                } else if self.cursor == i {
                    RowState::Cursor
                } else {
                    RowState::Plain
                };
                rows.push(Row {
                    depth,
                    index: i,
                    rect: Rect {
                        x,
                        y: top + pad / 2.0 + row_h * i as f64,
                        w,
                        h: row_h,
                    },
                    state,
                });
            }
            if depth < self.open.len() {
                top += row_h * self.open[depth] as f64;
                x += w + gap;
            }
        }
        Layout {
            font_size,
            header,
            hints,
            columns,
            rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> MenuNode {
        MenuNode {
            label: Label::parse(name),
            kind: NodeKind::Folder(PathBuf::from(format!("/{name}"))),
        }
    }

    fn cat(name: &str, items: Vec<MenuNode>) -> MenuNode {
        MenuNode {
            label: Label::parse(name),
            kind: NodeKind::Category(items),
        }
    }

    fn tree() -> Vec<MenuNode> {
        vec![
            cat(
                "[L]andscapes",
                vec![
                    folder("Fi[e]lds"),
                    folder("[F]orest"),
                    cat("[M]ountains", vec![folder("[A]lps")]),
                ],
            ),
            folder("[T]rash"),
        ]
    }

    #[test]
    fn label_hides_brackets_and_marks_letter() {
        let l = Label::parse("Fi[e]lds");
        assert_eq!(l.text, "Fields");
        assert_eq!(l.underline, Some(2));
        assert_eq!(l.key, Some('e'));
        assert_eq!(l.key_char(), Some('e'));
        assert_eq!(l.raw(), "Fi[e]lds");
        let plain = Label::parse("No [key] here");
        assert_eq!(plain.raw(), "No [key] here");
        assert_eq!(plain.text, "No [key] here");
        assert_eq!(plain.key, None);
        let ru = Label::parse("[Л]еса");
        assert_eq!(ru.text, "Леса");
        assert_eq!(ru.key, Some('k'));
    }

    #[test]
    fn number_then_number_picks_folder() {
        let root = tree();
        let mut m = MoveMenu::default();
        assert_eq!(m.choose_number(&root, 1), Choice::Opened);
        match m.choose_number(&root, 2) {
            Choice::Folder { path, trail } => {
                assert_eq!(path, PathBuf::from("/[F]orest"));
                assert_eq!(trail, vec!["Landscapes", "Forest"]);
            }
            other => panic!("{other:?}"),
        }
        // Back at the top, the last category highlighted.
        assert!(m.open.is_empty());
        assert_eq!(m.cursor, 0);
    }

    #[test]
    fn letters_walk_nested_categories() {
        let root = tree();
        let mut m = MoveMenu::default();
        m.choose_key(&root, 'l');
        m.choose_key(&root, 'm');
        assert_eq!(m.open, vec![0, 2]);
        assert!(matches!(m.choose_key(&root, 'a'), Choice::Folder { .. }));
        // Opening the same way again highlights the last choice.
        m.choose_key(&root, 'l');
        assert_eq!(m.cursor, 2);
    }

    #[test]
    fn top_level_folder_and_back() {
        let root = tree();
        let mut m = MoveMenu::default();
        assert!(matches!(m.choose_key(&root, 't'), Choice::Folder { .. }));
        m.choose_number(&root, 1);
        assert!(m.back());
        assert_eq!(m.cursor, 0);
        assert!(!m.back());
    }

    #[test]
    fn forward_opens_categories_and_never_picks_a_folder() {
        let root = vec![cat("[C]at", vec![folder("[A]lpha")])];
        let mut m = MoveMenu::default();
        assert!(m.open_highlighted(&root));
        assert_eq!(m.open, [0]);
        assert!(!m.open_highlighted(&root));
        assert_eq!(m.open, [0]);
    }

    #[test]
    fn arrows_wrap_and_click_jumps_levels() {
        let root = tree();
        let mut m = MoveMenu::default();
        m.step(&root, -1);
        assert_eq!(m.cursor, 1);
        m.choose_number(&root, 1);
        m.choose_number(&root, 3);
        // A click on the top column closes the deeper ones.
        assert!(matches!(m.choose_at(&root, 0, 1), Choice::Folder { .. }));
        assert!(m.open.is_empty());
    }

    #[test]
    fn layout_has_a_column_per_level_and_hits_rows() {
        let root = tree();
        let mut m = MoveMenu::default();
        m.choose_number(&root, 1);
        let l = m.layout(&root, 20.0, &[header()], &text_width);
        assert_eq!(l.columns.len(), 2);
        assert_eq!(l.rows.len(), 5);
        let second = l
            .rows
            .iter()
            .find(|r| r.depth == 1 && r.index == 1)
            .unwrap();
        let c = second.rect;
        let hit = l.hit(c.x + 1.0, c.y + 1.0).unwrap();
        assert_eq!((hit.depth, hit.index), (1, 1));
        assert!(l.columns[1].x > l.columns[0].x + l.columns[0].w);
    }
}
