//! On-screen text drawn by mpv's OSD as ASS events, in window pixels.

use crate::menu::{self, Layout, MenuNode, MoveMenu, RowState};

/// ASS colours are `&HBBGGRR&`.
const WHITE: &str = "&HFFFFFF&";
const DIM: &str = "&HB0A8A0&";
const PANEL: &str = "&H1A1614&";
const OPEN: &str = "&H4A4440&";
const ACCENT: &str = "&HD06A2B&";
const ERROR: &str = "&H3B3BD9&";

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

pub fn menu(state: &MoveMenu, root: &[MenuNode], layout: &Layout) -> String {
    let fs = layout.font_size;
    let pad = fs * 0.7;
    let mut ev = Vec::new();
    let h = layout.header;
    ev.push(rect(h, PANEL, 0x30));
    ev.push(text(
        h.x + pad,
        h.y + h.h / 2.0,
        fs * 0.8,
        DIM,
        &escape(menu::HEADER),
    ));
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
