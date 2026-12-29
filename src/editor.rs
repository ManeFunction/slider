//! The move folder editor (Shift+M): changes the move menu's tree in place.
//! It walks the tree the same way as the menu itself.

use std::path::{Path, PathBuf};

use winit::keyboard::{KeyCode, ModifiersState};

use crate::config;
use crate::hints::{self, Line, button, button_with, plain};
use crate::menu::{self, Label, MenuNode, MoveMenu, NodeKind};
use crate::sources::display_path;

/// Undo steps kept.
const UNDO_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Purpose {
    Rename,
    NewCategory,
}

/// The name being typed.
#[derive(Debug)]
pub struct Field {
    purpose: Purpose,
    text: Vec<char>,
    caret: usize,
}

impl Field {
    fn new(purpose: Purpose, text: &str) -> Self {
        let text: Vec<char> = text.chars().collect();
        Self {
            purpose,
            caret: text.len(),
            text,
        }
    }

    pub fn insert(&mut self, text: &str) {
        for c in text.chars() {
            // macOS reports function keys as private-use characters.
            if c.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&c) {
                continue;
            }
            self.text.insert(self.caret, c);
            self.caret += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.caret > 0 {
            self.caret -= 1;
            self.text.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }

    pub fn left(&mut self) {
        self.caret = self.caret.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.caret = (self.caret + 1).min(self.text.len());
    }

    pub fn home(&mut self) {
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.caret = self.text.len();
    }

    fn prompt(&self) -> &'static str {
        match self.purpose {
            Purpose::Rename => "Name: ",
            Purpose::NewCategory => "New category: ",
        }
    }

    /// The character of the header's last line that the caret stands on.
    pub fn caret_column(&self) -> usize {
        self.prompt().chars().count() + self.caret
    }
}

/// The tree and the place in it before a change.
#[derive(Debug)]
struct Snapshot {
    root: Vec<MenuNode>,
    open: Vec<usize>,
    cursor: usize,
}

#[derive(Debug, Default)]
pub struct Editor {
    pub nav: MoveMenu,
    /// Set while a name is being typed.
    pub field: Option<Field>,
    undo: Vec<Snapshot>,
    /// Changes taken back; a new change drops them.
    redo: Vec<Snapshot>,
}

impl Editor {
    /// Starts at the given place of the menu.
    pub fn start(&mut self, open: Vec<usize>, cursor: usize) {
        self.nav = MoveMenu::default();
        self.nav.open = open;
        self.nav.cursor = cursor;
        self.field = None;
    }

    fn save_undo(&mut self, root: &[MenuNode]) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(self.snapshot(root));
        self.redo.clear();
    }

    fn snapshot(&self, root: &[MenuNode]) -> Snapshot {
        Snapshot {
            root: root.to_vec(),
            open: self.nav.open.clone(),
            cursor: self.nav.cursor,
        }
    }

    fn restore(&mut self, root: &mut Vec<MenuNode>, s: Snapshot) {
        *root = s.root;
        self.start(s.open, s.cursor);
    }

    /// Takes the last change back. Returns false when there is none.
    pub fn undo(&mut self, root: &mut Vec<MenuNode>) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot(root));
        self.restore(root, s);
        true
    }

    /// Makes the last undone change again. Returns false when there is none.
    pub fn redo(&mut self, root: &mut Vec<MenuNode>) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot(root));
        self.restore(root, s);
        true
    }

    fn highlighted<'a>(&self, root: &'a [MenuNode]) -> Option<&'a MenuNode> {
        self.nav.current(root).get(self.nav.cursor)
    }

    pub fn on_folder(&self, root: &[MenuNode]) -> bool {
        self.highlighted(root).is_some_and(|n| !n.is_category())
    }

    /// The folder of the highlighted entry, or all folders in the category.
    pub fn highlighted_folders(&self, root: &[MenuNode]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(n) = self.highlighted(root) {
            config::move_targets(std::slice::from_ref(n), &mut out);
        }
        out
    }

    /// Opens the highlighted category. Returns false on anything else.
    pub fn open_highlighted(&mut self, root: &[MenuNode]) -> bool {
        self.nav.open_highlighted(root)
    }

    /// What a click on an entry does: highlights it, closing the columns deeper
    /// than its own. A click on the highlighted entry opens it if it's a category.
    pub fn select(&mut self, root: &[MenuNode], depth: usize, index: usize) {
        if depth == self.nav.open.len() && index == self.nav.cursor {
            self.open_highlighted(root);
        } else if depth <= self.nav.open.len() {
            self.nav.open.truncate(depth);
            self.nav.cursor = index;
        }
    }

    pub fn start_rename(&mut self, root: &[MenuNode]) {
        if let Some(n) = self.highlighted(root) {
            self.field = Some(Field::new(Purpose::Rename, &n.label.raw()));
        }
    }

    pub fn start_category(&mut self) {
        self.field = Some(Field::new(Purpose::NewCategory, ""));
    }

    /// Applies the typed name and closes the field; on an error it stays open.
    /// Returns whether the tree changed.
    pub fn commit(&mut self, root: &mut Vec<MenuNode>) -> Result<bool, String> {
        let Some(field) = &self.field else {
            return Ok(false);
        };
        let purpose = field.purpose;
        let raw: String = field.text.iter().collect();
        let label = Label::parse(raw.trim());
        if label.text.trim().is_empty() {
            return Err("The name is empty".into());
        }
        let cursor = self.nav.cursor;
        let own = (purpose == Purpose::Rename).then_some(cursor);
        menu::check_hotkey(self.nav.current(root), &label, own)?;
        if purpose == Purpose::Rename && self.highlighted(root).is_some_and(|n| n.label == label) {
            self.field = None;
            return Ok(false);
        }
        self.save_undo(root);
        let level = menu::level_mut(root, &self.nav.open);
        match purpose {
            Purpose::Rename => {
                if let Some(n) = level.get_mut(cursor) {
                    n.label = label;
                }
            }
            Purpose::NewCategory => {
                level.push(MenuNode {
                    label,
                    kind: NodeKind::Category(Vec::new()),
                });
                self.nav.cursor = level.len() - 1;
            }
        }
        self.field = None;
        Ok(true)
    }

    /// Adds folders to the open column, named after themselves. Those already
    /// in the column are left out. Returns how many were added.
    pub fn add(&mut self, root: &mut Vec<MenuNode>, dirs: &[PathBuf]) -> usize {
        let mut fresh: Vec<PathBuf> = Vec::new();
        for d in dirs {
            let d = std::path::absolute(d).unwrap_or_else(|_| d.clone());
            let listed = self
                .nav
                .current(root)
                .iter()
                .any(|n| matches!(&n.kind, NodeKind::Folder(p) if *p == d));
            if !listed && !fresh.contains(&d) {
                fresh.push(d);
            }
        }
        if fresh.is_empty() {
            return 0;
        }
        self.save_undo(root);
        let level = menu::level_mut(root, &self.nav.open);
        let first = level.len();
        for path in &fresh {
            level.push(MenuNode {
                label: label_for(path, level),
                kind: NodeKind::Folder(path.clone()),
            });
        }
        self.nav.cursor = first;
        fresh.len()
    }

    /// Points the highlighted entry at another folder; its name stays.
    pub fn set_path(&mut self, root: &mut Vec<MenuNode>, path: PathBuf) -> bool {
        if !self.on_folder(root) {
            return false;
        }
        self.save_undo(root);
        if let Some(n) = menu::level_mut(root, &self.nav.open).get_mut(self.nav.cursor) {
            n.kind = NodeKind::Folder(path);
        }
        true
    }

    /// Takes the highlighted entry out, a category with all it holds.
    /// Returns its name.
    pub fn remove(&mut self, root: &mut Vec<MenuNode>) -> Option<String> {
        self.highlighted(root)?;
        self.save_undo(root);
        let level = menu::level_mut(root, &self.nav.open);
        let gone = level.remove(self.nav.cursor);
        self.nav.cursor = self.nav.cursor.min(level.len().saturating_sub(1));
        Some(gone.label.text)
    }

    /// Moves the highlighted entry up or down in its column.
    pub fn shift(&mut self, root: &mut Vec<MenuNode>, delta: isize) -> bool {
        let from = self.nav.cursor;
        let len = self.nav.current(root).len();
        let Some(to) = from.checked_add_signed(delta).filter(|t| *t < len) else {
            return false;
        };
        self.save_undo(root);
        menu::level_mut(root, &self.nav.open).swap(from, to);
        self.nav.cursor = to;
        true
    }

    /// Puts an imported tree in place of the current one.
    pub fn replace(&mut self, root: &mut Vec<MenuNode>, new: Vec<MenuNode>) {
        self.save_undo(root);
        *root = new;
        self.start(Vec::new(), 0);
    }

    /// The lines above the columns: the keys, then the name being typed or
    /// what the highlighted entry points to.
    pub fn header(&self, root: &[MenuNode]) -> Vec<Line> {
        if let Some(f) = &self.field {
            return vec![
                vec![plain("Edit move folders")],
                vec![
                    plain("Brackets mark the hotkey letter: [F]orest"),
                    button("Enter save", KeyCode::Enter),
                    button("Esc cancel", KeyCode::Escape),
                ],
                // The space at the end is room for the caret.
                vec![hints::field(format!(
                    "{}{} ",
                    f.prompt(),
                    f.text.iter().collect::<String>()
                ))],
            ];
        }
        let detail: String = match self.highlighted(root).map(|n| &n.kind) {
            Some(NodeKind::Folder(p)) if p.is_dir() => format!("→ {}", display_path(p)),
            Some(NodeKind::Folder(p)) => {
                format!("→ {}   (made on the first move)", display_path(p))
            }
            Some(NodeKind::Category(items)) => match items.len() {
                1 => "Category with 1 entry".into(),
                n => format!("Category with {n} entries"),
            },
            None => "Nothing here yet: press A or C, or drop folders onto the window".into(),
        };
        vec![
            vec![
                plain("Edit move folders   ↑↓ ←→ · Enter open / rename"),
                hints::close_button(),
            ],
            vec![
                button("[A]dd", KeyCode::KeyA),
                button("[C]ategory", KeyCode::KeyC),
                button("[R]ename", KeyCode::KeyR),
                button("[P]ath", KeyCode::KeyP),
                button_with("Shift+↑ up", ModifiersState::SHIFT, KeyCode::ArrowUp),
                button_with("Shift+↓ down", ModifiersState::SHIFT, KeyCode::ArrowDown),
                button("⌫ remove", KeyCode::Backspace),
                button("[I]mport", KeyCode::KeyI),
                button("[E]xport", KeyCode::KeyE),
            ],
            vec![plain(detail)],
        ]
    }
}

/// The folder's own name. Brackets in it could read as a hotkey that is
/// already taken in this column; then they are dropped.
fn label_for(path: &Path, level: &[MenuNode]) -> Label {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let mut label = Label::parse(&name);
    while menu::check_hotkey(level, &label, None).is_err() {
        label = Label::parse(&label.text);
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(nodes: &[MenuNode]) -> Vec<String> {
        nodes.iter().map(|n| n.label.raw()).collect()
    }

    fn type_name(e: &mut Editor, text: &str) {
        let f = e.field.as_mut().unwrap();
        while f.caret > 0 {
            f.backspace();
        }
        f.insert(text);
    }

    #[test]
    fn builds_a_nested_tree_and_undoes_it() {
        let mut root = Vec::new();
        let mut e = Editor::default();
        e.start_category();
        type_name(&mut e, " [L]andscapes ");
        assert_eq!(e.commit(&mut root), Ok(true));
        assert!(e.open_highlighted(&root));
        assert_eq!(e.add(&mut root, &["/p/Alps".into(), "/p/Sea".into()]), 2);
        assert_eq!(e.add(&mut root, &["/p/Sea".into()]), 0);
        let NodeKind::Category(items) = &root[0].kind else {
            panic!()
        };
        assert_eq!(names(items), ["Alps", "Sea"]);
        // Undo goes back one change at a time, to where it was made.
        assert!(e.undo(&mut root));
        assert_eq!(e.nav.open, [0]);
        assert!(e.nav.current(&root).is_empty());
        assert!(e.undo(&mut root));
        assert!(root.is_empty() && e.nav.open.is_empty());
        assert!(!e.undo(&mut root));
        // Redo makes them again, until something new is changed.
        assert!(e.redo(&mut root));
        assert_eq!(names(&root), ["[L]andscapes"]);
        assert!(e.redo(&mut root));
        assert_eq!(names(menu::level_mut(&mut root, &[0])), ["Alps", "Sea"]);
        assert!(!e.redo(&mut root));
        assert!(e.undo(&mut root));
        assert_eq!(e.add(&mut root, &["/p/Lake".into()]), 1);
        assert!(!e.redo(&mut root));
    }

    #[test]
    fn rename_checks_names_and_hotkeys() {
        let mut root = Vec::new();
        let mut e = Editor::default();
        e.add(&mut root, &["/a".into(), "/b".into()]);
        e.start_rename(&root);
        type_name(&mut e, "[F]orest");
        assert_eq!(e.commit(&mut root), Ok(true));
        // Its own hotkey is no clash, and the same name is no change.
        e.start_rename(&root);
        assert_eq!(e.commit(&mut root), Ok(false));
        e.nav.step(&root, 1);
        e.start_rename(&root);
        type_name(&mut e, "[f]ields");
        assert!(e.commit(&mut root).unwrap_err().contains("twice"));
        type_name(&mut e, "  ");
        assert!(e.commit(&mut root).is_err());
        assert!(e.field.is_some());
        assert_eq!(names(&root), ["[F]orest", "b"]);
    }

    #[test]
    fn reorders_and_removes() {
        let mut root = Vec::new();
        let mut e = Editor::default();
        e.add(&mut root, &["/a".into(), "/b".into(), "/c".into()]);
        assert!(!e.shift(&mut root, -1));
        assert!(e.shift(&mut root, 1));
        assert_eq!(names(&root), ["b", "a", "c"]);
        assert!(e.shift(&mut root, 1));
        assert!(!e.shift(&mut root, 1));
        assert_eq!(e.remove(&mut root), Some("a".into()));
        assert_eq!(e.nav.cursor, 1);
        e.remove(&mut root);
        e.remove(&mut root);
        assert_eq!(e.remove(&mut root), None);
    }

    #[test]
    fn a_click_highlights_and_a_second_one_opens() {
        let mut root = Vec::new();
        let mut e = Editor::default();
        e.add(&mut root, &["/a".into()]);
        e.start_category();
        type_name(&mut e, "B");
        assert_eq!(e.commit(&mut root), Ok(true));
        e.start(Vec::new(), 0);
        let b = root.iter().position(MenuNode::is_category).unwrap();
        e.nav.cursor = 1 - b;
        e.select(&root, 0, b);
        assert_eq!((e.nav.open.len(), e.nav.cursor), (0, b));
        e.select(&root, 0, b);
        assert_eq!(e.nav.open, [b]);
        // A click on the open category goes back to it.
        e.select(&root, 0, b);
        assert_eq!((e.nav.open.len(), e.nav.cursor), (0, b));
    }

    #[test]
    fn bracketed_folder_names_cannot_clash() {
        let mut root = Vec::new();
        let mut e = Editor::default();
        e.add(&mut root, &["/x/[A]lps".into(), "/y/[A]lps".into()]);
        assert_eq!(names(&root), ["[A]lps", "Alps"]);
    }

    #[test]
    fn field_edits_at_the_caret() {
        let mut f = Field::new(Purpose::Rename, "Лес");
        f.home();
        f.insert("[");
        f.right();
        f.insert("]\n\u{f700}");
        assert_eq!(f.text.iter().collect::<String>(), "[Л]ес");
        f.delete();
        f.end();
        f.backspace();
        assert_eq!(f.text.iter().collect::<String>(), "[Л]");
    }

    #[test]
    fn the_caret_stands_on_the_next_letter() {
        let mut e = Editor::default();
        e.start_category();
        let f = e.field.as_mut().unwrap();
        f.insert("Лес");
        f.left();
        let at = f.caret_column();
        let line = e.header(&[]).pop().unwrap().remove(0).text;
        assert_eq!(line.chars().nth(at), Some('с'));
        e.field.as_mut().unwrap().end();
        let at = e.field.as_ref().unwrap().caret_column();
        assert_eq!(at + 1, line.chars().count());
    }
}
