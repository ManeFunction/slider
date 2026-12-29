//! On-screen text drawn by mpv's OSD as ASS events, in window pixels.

use crate::hints::{Line, Placed, Press};
use crate::menu::{self, Layout, MenuNode, MoveMenu, RowState};
use crate::sources::{self, Panel, PanelLayout, Row, Source};

/// ASS colours are `&HBBGGRR&`.
const WHITE: &str = "&HFFFFFF&";
const DIM: &str = "&HB0A8A0&";
const PANEL: &str = "&H1A1614&";
const OPEN: &str = "&H4A4440&";
const ACCENT: &str = "&HD06A2B&";
const ERROR: &str = "&H3B3BD9&";

/// The font of text fields.
const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "monospace"
};

/// Escapes text so libass shows it as is.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\u{2060}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\N"),
            c => out.push(c),
        }
    }
    out
}

/// A filled rectangle; `alpha` 0 is opaque, 255 transparent.
fn rect(r: menu::Rect, color: &str, alpha: u8) -> String {
    format!(
        "{{\\an7\\pos({:.0},{:.0})\\bord0\\shad0\\1c{color}\\1a&H{alpha:02X}&\\p1}}m 0 0 l {w:.0} 0 {w:.0} {h:.0} 0 {h:.0}{{\\p0}}",
        r.x,
        r.y,
        w = r.w,
        h = r.h
    )
}

/// Text with its left edge at `x`, centred on `y`.
fn text(x: f64, y: f64, size: f64, color: &str, body: &str) -> String {
    format!("{{\\an4\\pos({x:.0},{y:.0})\\fs{size:.0}\\bord0\\shad0\\1c{color}\\1a&H00&}}{body}")
}

/// A key hint: a box with its text for a button, else plain text.
fn hint(p: &Placed, size: f64, color: &str, hover: Option<Press>) -> String {
    let r = p.rect;
    let mid = r.y + r.h / 2.0;
    let body = escape(&p.hint.text);
    if p.hint.press.is_none() {
        return text(r.x, mid, size, color, &body);
    }
    let bg = if p.hint.press == hover { ACCENT } else { OPEN };
    format!(
        "{}\n{{\\an5\\pos({:.0},{mid:.0})\\fs{size:.0}\\bord0\\shad0\\1c{WHITE}\\1a&H00&}}{body}",
        rect(r, bg, 0x00),
        r.x + r.w / 2.0,
    )
}

fn underlined(label: &menu::Label) -> String {
    let Some(at) = label.underline else {
        return escape(&label.text);
    };
    let before: String = label.text.chars().take(at).collect();
    let letter: String = label.text.chars().skip(at).take(1).collect();
    let after: String = label.text.chars().skip(at + 1).collect();
    format!(
        "{}{{\\u1}}{}{{\\u0}}{}",
        escape(&before),
        escape(&letter),
        escape(&after)
    )
}

/// The caret of a text field: a block over the character at `at`, as in a
/// terminal. It blinks, so `on` says whether it shows now.
#[derive(Debug, Clone, Copy)]
pub struct Caret {
    pub at: usize,
    pub on: bool,
}

/// A line of a text field on an `ACCENT` background, with its caret.
/// The font isn't measured, so libass itself finds the place of the block: a
/// wide block follows the invisible text before the caret, and the background
/// covers what goes past the character. The last character of `line` is a
/// space, the room for the caret at the end of the text.
fn field(x: f64, r: menu::Rect, size: f64, line: &str, caret: Caret) -> String {
    let y = r.y + r.h / 2.0;
    let chars: Vec<char> = line.chars().collect();
    let at = caret.at.min(chars.len().saturating_sub(1));
    let part = |chars: &[char]| escape(&chars.iter().collect::<String>());
    // \q2 keeps the wide blocks from wrapping the line.
    let whole = |body: &str| text(x, y, size, WHITE, &format!("{{\\q2\\fn{MONO}}}{body}"));
    if !caret.on {
        return whole(&escape(line));
    }
    let w = size * 2.0;
    let block = |before: &[char], color: &str| {
        let body = format!(
            "{{\\q2\\fn{MONO}\\clip({:.0},{:.0},{:.0},{:.0})\\1a&HFF&}}{}{{\\1c{color}\\1a&H00&\\p1}}m 0 0 l {w:.0} 0 {w:.0} {h:.0} 0 {h:.0}{{\\p0}}",
            r.x,
            y - size * 0.6,
            r.x + r.w,
            y + size * 0.6,
            part(before),
            h = size * 2.0,
        );
        text(x, y, size, WHITE, &body)
    };
    let after = (at + 1).min(chars.len());
    [
        block(&chars[..at], WHITE),
        block(&chars[..after], ACCENT),
        whole(&format!(
            "{}{{\\1c{PANEL}}}{}{{\\1c{WHITE}}}{}",
            part(&chars[..at]),
            part(&chars[at..after]),
            part(&chars[after..])
        )),
    ]
    .join("\n")
}

/// The move menu, also while it is edited. `header` is the lines above the
/// columns; with a `caret` the last one is a text field. `hover` is the button
/// under the pointer.
pub fn menu(
    state: &MoveMenu,
    root: &[MenuNode],
    layout: &Layout,
    header: &[Line],
    caret: Option<Caret>,
    hover: Option<Press>,
) -> String {
    let fs = layout.font_size;
    let pad = fs * 0.7;
    let mut ev = Vec::new();
    let h = layout.header;
    ev.push(rect(h, PANEL, 0x30));
    let line_h = h.h / header.len().max(1) as f64;
    for p in &layout.hints {
        let y = h.y + line_h * p.line as f64;
        let last = p.line > 0 && p.line + 1 == header.len();
        if last && let Some(caret) = caret {
            let r = menu::Rect { y, h: line_h, ..h };
            ev.push(rect(r, ACCENT, 0x00));
            ev.push(field(h.x + pad, r, fs * 0.8, &p.hint.text, caret));
            continue;
        }
        let color = if last { WHITE } else { DIM };
        ev.push(hint(p, fs * 0.8, color, hover));
    }
    for c in &layout.columns {
        ev.push(rect(*c, PANEL, 0x30));
    }
    for (depth, c) in layout.columns.iter().enumerate() {
        if state.column(root, depth).is_empty() {
            ev.push(text(c.x + pad, c.y + c.h / 2.0, fs, DIM, "(empty)"));
        }
    }
    for row in &layout.rows {
        let node = &state.column(root, row.depth)[row.index];
        let r = row.rect;
        match row.state {
            RowState::Cursor => ev.push(rect(r, ACCENT, 0x00)),
            RowState::Open => ev.push(rect(r, OPEN, 0x00)),
            RowState::Plain => {}
        }
        let mid = r.y + r.h / 2.0;
        if let Some(n) = menu::number_key(row.index) {
            ev.push(text(r.x + pad, mid, fs * 0.85, DIM, &n.to_string()));
        }
        ev.push(text(
            r.x + pad + fs * 1.4,
            mid,
            fs,
            WHITE,
            &underlined(&node.label),
        ));
        if node.is_category() {
            ev.push(text(r.x + r.w - pad - fs * 0.6, mid, fs, DIM, "›"));
        }
    }
    ev.join("\n")
}

/// The sources panel: folders with their [+]/[−] boxes and unfolded trees,
/// and the shuffle switch at the bottom.
pub fn sources_panel(
    panel: &Panel,
    list: &[Source],
    layout: &PanelLayout,
    shuffle: bool,
    exclude: bool,
    hover: Option<Press>,
) -> String {
    let fs = layout.font_size;
    let pad = fs * 0.7;
    let mut ev = Vec::new();
    let h = layout.header;
    ev.push(rect(h, PANEL, 0x30));
    ev.extend(layout.hints.iter().map(|p| hint(p, fs * 0.8, DIM, hover)));
    let b = layout.body;
    ev.push(rect(b, PANEL, 0x30));
    if list.is_empty() {
        ev.push(text(
            b.x + pad,
            b.y + pad / 2.0 + fs * 0.8,
            fs,
            DIM,
            &escape(sources::EMPTY),
        ));
    }
    for r in &layout.rows {
        let mid = r.rect.y + r.rect.h / 2.0;
        if r.index == panel.cursor {
            ev.push(rect(r.rect, ACCENT, 0x00));
        }
        if r.row == Row::Shuffle {
            // A thin line between the folders and the switch.
            ev.push(rect(
                menu::Rect {
                    x: r.rect.x + pad,
                    y: r.rect.y - pad / 2.0,
                    w: r.rect.w - pad * 2.0,
                    h: 1.0,
                },
                DIM,
                0x60,
            ));
        }
        match r.row {
            Row::Source(i) => {
                let s = &list[i];
                if let Some(t) = r.toggle {
                    ev.push(rect(t, OPEN, 0x00));
                    let sign = if s.subfolders { "−" } else { "+" };
                    ev.push(format!(
                        "{{\\an5\\pos({:.0},{:.0})\\fs{:.0}\\bord0\\shad0\\1c{WHITE}\\1a&H00&}}{sign}",
                        t.x + t.w / 2.0,
                        t.y + t.h / 2.0,
                        fs
                    ));
                }
                let mut body = escape(&sources::display_path(&s.path));
                if !s.path.is_dir() {
                    body.push_str(&format!("{{\\1c{ERROR}}}   (not found)"));
                }
                ev.push(text(r.text_x, mid, fs, WHITE, &body));
            }
            Row::Sub { source, sub } => {
                let (tree, cut) = panel.tree(&list[source]);
                let mut body = escape(&tree[sub].name);
                if cut && sub + 1 == tree.len() {
                    body.push_str("   …");
                }
                ev.push(text(r.text_x, mid, fs * 0.9, DIM, &body));
            }
            Row::Exclude => {
                let state = if exclude { "on" } else { "off" };
                ev.push(text(
                    r.text_x,
                    mid,
                    fs,
                    WHITE,
                    &format!("{{\\u1}}E{{\\u0}}xclude move targets   {{\\1c{DIM}}}{state}"),
                ));
            }
            Row::Shuffle => {
                let state = if shuffle { "on" } else { "off" };
                ev.push(text(
                    r.text_x,
                    mid,
                    fs,
                    WHITE,
                    &format!("{{\\u1}}S{{\\u0}}huffle   {{\\1c{DIM}}}{state}"),
                ));
            }
        }
    }
    let arrow_x = b.x + b.w - pad - fs * 0.6;
    if layout.more_above {
        ev.push(text(arrow_x, b.y + pad, fs * 0.8, DIM, "▲"));
    }
    if layout.more_below
        && let Some(last) = layout.rows.iter().rev().nth(2)
    {
        ev.push(text(
            arrow_x,
            last.rect.y + last.rect.h - fs * 0.3,
            fs * 0.8,
            DIM,
            "▼",
        ));
    }
    ev.join("\n")
}

/// A short message in the top-right corner.
pub fn toast(message: &str, is_error: bool, width: f64, font_size: f64) -> String {
    let pad = font_size * 0.7;
    let w = menu::text_width(message, font_size) + pad * 2.0;
    let r = menu::Rect {
        x: width - w - font_size,
        y: font_size,
        w,
        h: font_size * 1.6,
    };
    let bg = if is_error { ERROR } else { PANEL };
    [
        rect(r, bg, 0x30),
        text(
            r.x + pad,
            r.y + r.h / 2.0,
            font_size,
            WHITE,
            &escape(message),
        ),
    ]
    .join("\n")
}

/// The info line in the bottom-left corner.
pub fn info(line: &str, height: f64, font_size: f64) -> String {
    let fs = font_size * 0.85;
    let pad = fs * 0.7;
    let w = menu::text_width(line, fs) + pad * 2.0;
    let r = menu::Rect {
        x: font_size,
        y: height - font_size - fs * 1.6,
        w,
        h: fs * 1.6,
    };
    [
        rect(r, PANEL, 0x50),
        text(r.x + pad, r.y + r.h / 2.0, fs, WHITE, &escape(line)),
    ]
    .join("\n")
}

/// The "N / M" counter in the bottom-right corner.
pub fn counter(line: &str, width: f64, height: f64, font_size: f64) -> String {
    let fs = font_size * 0.85;
    let pad = fs * 0.7;
    let w = menu::text_width(line, fs) + pad * 2.0;
    let r = menu::Rect {
        x: width - font_size - w,
        y: height - font_size - fs * 1.6,
        w,
        h: fs * 1.6,
    };
    [
        rect(r, PANEL, 0x50),
        text(r.x + pad, r.y + r.h / 2.0, fs, WHITE, &escape(line)),
    ]
    .join("\n")
}

/// A centred block of text, for help and errors.
pub fn message(body: &str, width: f64, height: f64, font_size: f64) -> String {
    format!(
        "{{\\an5\\pos({:.0},{:.0})\\fs{:.0}\\bord2\\shad0\\1c{WHITE}\\3c&H000000&}}{}",
        width / 2.0,
        height / 2.0,
        font_size,
        escape(body)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_ass_specials() {
        assert_eq!(escape("a{b}c\\n"), "a\\{b\\}c\\\u{2060}n");
    }

    #[test]
    fn underlines_the_hotkey_letter() {
        let l = menu::Label::parse("Fi[e]lds");
        assert_eq!(underlined(&l), "Fi{\\u1}e{\\u0}lds");
    }
}
