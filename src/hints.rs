//! The key hints above the panels. A hint that stands for a key is a button:
//! a click on it does what the key does.

use winit::keyboard::{KeyCode, ModifiersState};

use crate::menu::{Rect, text_width};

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
    /// The key a click presses; `None` for plain text.
    pub press: Option<Press>,
}

pub type Line = Vec<Hint>;

pub fn plain(text: impl Into<String>) -> Hint {
    Hint {
        text: text.into(),
        press: None,
    }
}

pub fn button(text: &str, code: KeyCode) -> Hint {
    button_with(text, ModifiersState::empty(), code)
}

pub fn button_with(text: &str, mods: ModifiersState, code: KeyCode) -> Hint {
    Hint {
        text: text.into(),
        press: Some(Press { mods, code }),
    }
}

/// A hint on screen.
#[derive(Debug, Clone)]
pub struct Placed {
    pub hint: Hint,
    pub rect: Rect,
    /// The header line it is in, from the top.
    pub line: usize,
}

fn hint_width(hint: &Hint, size: f64) -> f64 {
    // A button's text is centred in its box, so a tighter guess looks better.
    match hint.press {
        Some(_) => text_width(&hint.text, size) * 0.8 + size * 0.8,
        None => text_width(&hint.text, size),
    }
}

fn gap(size: f64) -> f64 {
    size * 0.4
}

pub fn width(line: &[Hint], size: f64) -> f64 {
    let gaps = gap(size) * line.len().saturating_sub(1) as f64;
    line.iter().map(|h| hint_width(h, size)).sum::<f64>() + gaps
}

/// Places the lines one below the other from `x`, `y`, each `line_h` high.
pub fn place(lines: &[Line], x: f64, y: f64, line_h: f64, size: f64) -> Vec<Placed> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut x = x;
        for hint in line {
            let w = hint_width(hint, size);
            out.push(Placed {
                hint: hint.clone(),
                rect: Rect {
                    x,
                    y: y + line_h * (i as f64 + 0.08),
                    w,
                    h: line_h * 0.84,
                },
                line: i,
            });
            x += w + gap(size);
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
    fn buttons_are_hit_and_plain_text_is_not() {
        let lines = [
            vec![plain("Title"), button("Esc back", KeyCode::Escape)],
            vec![button_with("Undo", PRIMARY, KeyCode::KeyZ)],
        ];
        let placed = place(&lines, 10.0, 10.0, 20.0, 10.0);
        let at = |i: usize| {
            let r = placed[i].rect;
            hit(&placed, r.x + r.w / 2.0, r.y + r.h / 2.0)
        };
        assert_eq!(at(0), None);
        assert_eq!(at(1).unwrap().code, KeyCode::Escape);
        assert_eq!(
            at(2),
            Some(Press {
                mods: PRIMARY,
                code: KeyCode::KeyZ
            })
        );
        let end = placed[1].rect;
        assert!((end.x + end.w - 10.0 - width(&lines[0], 10.0)).abs() < 1e-6);
    }
}
