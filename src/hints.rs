//! The key hints above the panels. A hint that stands for a key is a button:
//! a click on it does what the key does.

use winit::keyboard::{KeyCode, ModifiersState};

use crate::menu::{Label, Rect, text_width};

/// Cmd on macOS, Ctrl elsewhere.
pub const PRIMARY: ModifiersState = if cfg!(target_os = "macos") {
    ModifiersState::SUPER
} else {
    ModifiersState::CONTROL
};

/// A key with the modifiers held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    pub mods: ModifiersState,
    pub code: KeyCode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub text: String,
    /// Index (in chars) of the key's letter in `text`, which is underlined.
    pub underline: Option<usize>,
    /// A line of a text field, which has a wider font.
    pub field: bool,
    /// The key a click presses; `None` for plain text.
    pub press: Option<Press>,
}

pub type Line = Vec<Hint>;

pub fn plain(text: impl Into<String>) -> Hint {
    Hint {
        text: text.into(),
        underline: None,
        field: false,
        press: None,
    }
}

pub fn field(text: impl Into<String>) -> Hint {
    Hint {
        field: true,
        ..plain(text)
    }
}

/// A button; a key that is a letter of its name goes in brackets: `[A]dd`.
pub fn button(text: &str, code: KeyCode) -> Hint {
    button_with(text, ModifiersState::empty(), code)
}

pub fn button_with(text: &str, mods: ModifiersState, code: KeyCode) -> Hint {
    let label = Label::parse(text);
    Hint {
        text: label.text,
        underline: label.underline,
        field: false,
        press: Some(Press { mods, code }),
    }
}

/// The text of a close button, drawn as a shape instead of a letter.
pub const CROSS: &str = "✕";

/// The button that does what Esc does: closes the panel or goes a level up.
pub fn close_button() -> Hint {
    button(CROSS, KeyCode::Escape)
}

/// Symbols drawn as shapes: in a font they come from another one than the
/// letters next to them, and don't line up with those.
const ICONS: [char; 3] = ['⌫', '↑', '↓'];

/// Gives the width of a text at a font size.
pub type Measure<'a> = &'a dyn Fn(&str, f64) -> f64;

/// A piece of a hint, drawn on its own.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Text(String),
    Icon(char),
}

#[derive(Debug, Clone)]
pub struct PlacedPiece {
    pub piece: Piece,
    pub x: f64,
    pub w: f64,
}

/// A hint on screen.
#[derive(Debug, Clone)]
pub struct Placed {
    pub hint: Hint,
    pub rect: Rect,
    pub pieces: Vec<PlacedPiece>,
    /// The header line it is in, from the top.
    pub line: usize,
}

/// The part of a line's height that a button takes.
const BUTTON_HEIGHT: f64 = 0.84;

/// The height of capital letters, and of the icons next to them.
pub fn cap_height(size: f64) -> f64 {
    size * 0.62
}

/// The space on both sides of a button's text.
fn button_pad(size: f64) -> f64 {
    size * 0.5
}

fn icon_width(icon: char, size: f64) -> f64 {
    cap_height(size) * if icon == '⌫' { 1.35 } else { 0.6 }
}

/// Splits a button's text into words and icons.
fn split(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    for part in text.split_inclusive(ICONS) {
        let icon = part.chars().next_back().filter(|c| ICONS.contains(c));
        let words = part.trim_end_matches(ICONS).trim();
        if !words.is_empty() {
            out.push(Piece::Text(words.to_string()));
        }
        out.extend(icon.map(Piece::Icon));
    }
    out
}

/// The pieces of a hint, placed from `x`, and the width of the whole hint.
fn lay_out(hint: &Hint, x: f64, size: f64, measure: Measure) -> (Vec<PlacedPiece>, f64) {
    if hint.text == CROSS {
        // Square: the panels' lines are two font sizes high.
        return (Vec::new(), size * 2.0 * BUTTON_HEIGHT);
    }
    if hint.press.is_none() {
        let w = if hint.field {
            text_width(&hint.text, size)
        } else {
            measure(&hint.text, size)
        };
        let piece = Piece::Text(hint.text.clone());
        return (vec![PlacedPiece { piece, x, w }], w);
    }
    let mut pieces: Vec<PlacedPiece> = Vec::new();
    let mut at = x + button_pad(size);
    for piece in split(&hint.text) {
        if let Some(before) = pieces.last() {
            // "Shift+" stands closer to its arrow than a word does.
            let joined = matches!(&before.piece, Piece::Text(t) if t.ends_with('+'));
            at += size * if joined { 0.12 } else { 0.3 };
        }
        let w = match &piece {
            Piece::Text(t) => measure(t, size),
            Piece::Icon(c) => icon_width(*c, size),
        };
        pieces.push(PlacedPiece { piece, x: at, w });
        at += w;
    }
    (pieces, at + button_pad(size) - x)
}

/// The space after a hint: more after plain text than between buttons.
fn gap(hint: &Hint, size: f64) -> f64 {
    size * if hint.press.is_some() { 0.4 } else { 1.0 }
}

pub fn width(line: &[Hint], size: f64, measure: Measure) -> f64 {
    let end = line.last().map_or(0.0, |h| gap(h, size));
    line.iter()
        .map(|h| lay_out(h, 0.0, size, measure).1 + gap(h, size))
        .sum::<f64>()
        - end
}

/// The space around a button in a line `line_h` high, so also between the
/// close button and the sides of its box.
fn inset(line_h: f64) -> f64 {
    line_h * (1.0 - BUTTON_HEIGHT) / 2.0
}

/// The width of a box that fits the lines, with `pad` on the left. A button
/// at the end of a line comes as close to the right side as the close button,
/// so the two line up; text keeps `pad` there too.
pub fn box_width(lines: &[Line], pad: f64, line_h: f64, size: f64, measure: Measure) -> f64 {
    lines
        .iter()
        .map(|line| {
            let is_button = line.last().is_some_and(|h| h.press.is_some());
            let right = if is_button { inset(line_h) } else { pad };
            pad + width(line, size, measure) + right
        })
        .fold(0.0, f64::max)
}

/// Places the lines one below the other in `area`, `pad` from its left side.
/// The close button goes to the right end of its line, as far from the side as
/// from the top.
pub fn place(lines: &[Line], area: Rect, pad: f64, size: f64, measure: Measure) -> Vec<Placed> {
    let line_h = area.h / lines.len().max(1) as f64;
    let inset = inset(line_h);
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut x = area.x + pad;
        for hint in line {
            let (pieces, w) = lay_out(hint, x, size, measure);
            if hint.text == CROSS {
                x = area.x + area.w - inset - w;
            }
            out.push(Placed {
                hint: hint.clone(),
                rect: Rect {
                    x,
                    y: area.y + line_h * i as f64 + inset,
                    w,
                    h: line_h * BUTTON_HEIGHT,
                },
                pieces,
                line: i,
            });
            x += w + gap(hint, size);
        }
    }
    out
}

/// The key of the button at a point.
pub fn hit(placed: &[Placed], x: f64, y: f64) -> Option<Press> {
    placed
        .iter()
        .find(|p| p.rect.contains(x, y))
        .and_then(|p| p.hint.press)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_text_splits_into_words_and_icons() {
        let text = |t: &str| Piece::Text(t.into());
        assert_eq!(split("Add"), [text("Add")]);
        assert_eq!(split("⌫ remove"), [Piece::Icon('⌫'), text("remove")]);
        assert_eq!(
            split("Shift+↑ up"),
            [text("Shift+"), Piece::Icon('↑'), text("up")]
        );
    }

    #[test]
    fn buttons_are_hit_and_plain_text_is_not() {
        let lines = [
            vec![plain("Title"), button("Esc back", KeyCode::Escape)],
            vec![button_with("Undo", PRIMARY, KeyCode::KeyZ)],
        ];
        let area = Rect {
            x: 10.0,
            y: 10.0,
            w: 300.0,
            h: 40.0,
        };
        let placed = place(&lines, area, 0.0, 10.0, &text_width);
        let at = |i: usize| {
            let r = placed[i].rect;
            hit(&placed, r.x + r.w / 2.0, r.y + r.h / 2.0)
        };
        assert_eq!(at(0), None);
        let add = button("[A]dd", KeyCode::KeyA);
        assert_eq!((add.text.as_str(), add.underline), ("Add", Some(0)));
        assert_eq!(at(1).unwrap().code, KeyCode::Escape);
        assert_eq!(
            at(2),
            Some(Press {
                mods: PRIMARY,
                code: KeyCode::KeyZ
            })
        );
        let end = placed[1].rect;
        assert!((end.x + end.w - 10.0 - width(&lines[0], 10.0, &text_width)).abs() < 1e-6);
    }

    #[test]
    fn the_close_button_is_in_the_top_right_corner() {
        let lines = [
            vec![plain("Title"), close_button()],
            vec![plain("A longer line below")],
        ];
        let area = Rect {
            x: 10.0,
            y: 10.0,
            w: 300.0,
            h: 40.0,
        };
        let r = place(&lines, area, 7.0, 10.0, &text_width)[1].rect;
        let right = area.x + area.w - (r.x + r.w);
        assert!((right - (r.y - area.y)).abs() < 1e-6);
        assert!(right > 0.0 && right < 7.0);
    }

    #[test]
    fn the_close_button_lines_up_with_the_widest_row_of_buttons() {
        let lines = [
            vec![plain("Title"), close_button()],
            vec![button("A long button", KeyCode::KeyA)],
        ];
        let area = Rect {
            x: 10.0,
            y: 10.0,
            w: box_width(&lines, 7.0, 20.0, 10.0, &text_width),
            h: 40.0,
        };
        let placed = place(&lines, area, 7.0, 10.0, &text_width);
        let end = |i: usize| placed[i].rect.x + placed[i].rect.w;
        assert!((end(1) - end(2)).abs() < 1e-6);
    }
}
