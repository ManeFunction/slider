//! On-screen text drawn by mpv's OSD as ASS events, in window pixels.

use crate::hints::{self, Line, Piece, Placed, Press};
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

type Points = Vec<(f64, f64)>;

/// Filled outlines, their top-left corner at `x`, `y`. An outline that runs
/// the other way round inside another one cuts a hole in it.
fn shape(x: f64, y: f64, outlines: &[Points]) -> String {
    // \p4 counts in 1/8 pixels.
    let point = |(x, y): &(f64, f64)| format!("{:.0} {:.0}", x * 8.0, y * 8.0);
    let path: Vec<String> = outlines
        .iter()
        .map(|o| {
            let rest: Vec<String> = o[1..].iter().map(point).collect();
            format!("m {} l {}", point(&o[0]), rest.join(" "))
        })
        .collect();
    format!(
        "{{\\an7\\pos({x:.3},{y:.3})\\bord0\\shad0\\1c{WHITE}\\1a&H00&\\p4}}{}{{\\p0}}",
        path.join(" ")
    )
}

/// The outline of a cross `s` wide, its top-left corner at `x`, `y`; `d` is
/// how far its ends are cut along the sides.
fn cross(x: f64, y: f64, s: f64, d: f64) -> Points {
    let c = s / 2.0;
    [
        (d, 0.0),
        (c, c - d),
        (s - d, 0.0),
        (s, d),
        (c + d, c),
        (s, s - d),
        (s - d, s),
        (c, c + d),
        (d, s),
        (0.0, s - d),
        (c - d, c),
        (0.0, d),
    ]
    .map(|(px, py)| (x + px, y + py))
    .into()
}

/// The middle of a box as `rect` draws it, at whole pixels.
fn middle(r: menu::Rect) -> (f64, f64) {
    (
        r.x.round() + r.w.round() / 2.0,
        r.y.round() + r.h.round() / 2.0,
    )
}

/// The + or − in the middle of a box.
fn sign(r: menu::Rect, plus: bool, size: f64) -> String {
    // Whole pixels on both sides keep the lines sharp.
    let fit = |v: f64| {
        let v = v.round().max(1.0);
        if (r.w.round() - v) % 2.0 == 0.0 {
            v
        } else {
            v + 1.0
        }
    };
    let (s, t) = (fit(size * 0.45), fit(size * 0.07));
    let (a, b) = ((s - t) / 2.0, (s + t) / 2.0);
    let (x, y) = middle(r);
    if plus {
        let outline = vec![
            (a, 0.0),
            (b, 0.0),
            (b, a),
            (s, a),
            (s, b),
            (b, b),
            (b, s),
            (a, s),
            (a, b),
            (0.0, b),
            (0.0, a),
            (a, a),
        ];
        shape(x - s / 2.0, y - s / 2.0, &[outline])
    } else {
        let outline = vec![(0.0, 0.0), (s, 0.0), (s, t), (0.0, t)];
        shape(x - s / 2.0, y - t / 2.0, &[outline])
    }
}

/// An icon of a button, `w` × `h`.
fn icon(icon: char, x: f64, y: f64, w: f64, h: f64) -> String {
    let c = w / 2.0;
    let t = h * 0.11;
    let outlines = match icon {
        '⌫' => {
            let tip = h * 0.42;
            let s = h * 0.5;
            // The cross sits in the middle of the part right of the tip.
            let cx = (tip + w - t) / 2.0;
            vec![
                vec![(0.0, h / 2.0), (tip, 0.0), (w, 0.0), (w, h), (tip, h)],
                vec![
                    (t * 1.4, h / 2.0),
                    (tip + t * 0.45, h - t),
                    (w - t, h - t),
                    (w - t, t),
                    (tip + t * 0.45, t),
                ],
                cross(cx - s / 2.0, (h - s) / 2.0, s, t * 0.65),
            ]
        }
        _ => {
            let head = h * 0.42;
            let up: Points = vec![
                (c, 0.0),
                (w, head),
                (c + t / 2.0, head),
                (c + t / 2.0, h),
                (c - t / 2.0, h),
                (c - t / 2.0, head),
                (0.0, head),
            ];
            if icon == '↑' {
                vec![up]
            } else {
                vec![up.into_iter().map(|(x, y)| (x, h - y)).collect()]
            }
        }
    };
    shape(x, y, &outlines)
}

/// A key hint: a box with its text for a button, else plain text.
fn hint(p: &Placed, size: f64, color: &str, hover: Option<Press>) -> String {
    let r = p.rect;
    let mid = (r.y + r.h / 2.0).round();
    if p.hint.press.is_none() {
        return text(r.x, mid, size, color, &escape(&p.hint.text));
    }
    let bg = if p.hint.press == hover { ACCENT } else { OPEN };
    let mut ev = vec![rect(r, bg, 0x00)];
    if p.hint.text == hints::CROSS {
        let s = size * 0.62;
        let (x, y) = middle(r);
        ev.push(shape(
            x - s / 2.0,
            y - s / 2.0,
            &[cross(0.0, 0.0, s, s * 0.09)],
        ));
    }
    let mut underline = p.hint.underline;
    for piece in &p.pieces {
        ev.push(match &piece.piece {
            Piece::Text(t) => right_text(
                piece.x + piece.w,
                mid,
                size,
                &underlined(t, underline.take()),
            ),
            Piece::Icon(c) => {
                let h = hints::cap_height(size);
                // Capital letters stand a little below the middle of the line.
                icon(*c, piece.x, mid + size * 0.03 - h / 2.0, piece.w, h)
            }
        });
    }
    ev.join("\n")
}

/// White text with its right edge at `x`, centred on `y`; \q2 keeps a long
/// one on one line.
fn right_text(x: f64, y: f64, size: f64, body: &str) -> String {
    format!(
        "{{\\an6\\q2\\pos({x:.0},{y:.0})\\fs{size:.0}\\bord0\\shad0\\1c{WHITE}\\1a&H00&}}{body}"
    )
}

/// Text with the character at `at` underlined.
fn underlined(text: &str, at: Option<usize>) -> String {
    let Some(at) = at else {
        return escape(text);
    };
    let before: String = text.chars().take(at).collect();
    let letter: String = text.chars().skip(at).take(1).collect();
    let after: String = text.chars().skip(at + 1).collect();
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
            &underlined(&node.label.text, node.label.underline),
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
                    ev.push(sign(t, !s.subfolders, fs));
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

/// The line above the preview.
pub fn preview_header(
    header: menu::Rect,
    hints: &[Placed],
    size: f64,
    hover: Option<Press>,
) -> String {
    let mut ev = vec![rect(header, PANEL, 0x18)];
    ev.extend(hints.iter().map(|p| hint(p, size, DIM, hover)));
    ev.join("\n")
}

/// Cuts the start of `line` off when it doesn't fit: the end of a path says
/// more than its start.
fn cut_start(line: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(line) {
        return line.to_string();
    }
    let starts: Vec<usize> = line.char_indices().map(|(i, _)| i).skip(1).collect();
    let cut = |i: usize| format!("…{}", &line[i..]);
    let first = starts.partition_point(|&i| !fits(&cut(i)));
    cut(starts.get(first).copied().unwrap_or(line.len()))
}

/// Draws one-line labels: a box that fits its text, with the same margins on
/// both sides.
pub struct Labels<F> {
    /// The window's width and height.
    pub size: (f64, f64),
    pub font_size: f64,
    /// Finds where the drawing of an ASS event starts, on the screen.
    pub left_edge: F,
}

impl<F: Fn(&str) -> Option<f64>> Labels<F> {
    pub fn text_width(&self, line: &str, fs: f64) -> f64 {
        let (w, h) = self.size;
        match (self.left_edge)(&right_text(w, h / 2.0, fs, &escape(line))) {
            Some(x) => w.round() - x,
            None => menu::text_width(line, fs),
        }
    }

    /// The width of the box around `line`.
    fn width(&self, line: &str, fs: f64) -> f64 {
        self.text_width(line, fs) + pad(fs) * 2.0
    }

    fn label(&self, line: &str, r: menu::Rect, fs: f64, color: &str, alpha: u8) -> String {
        let text = right_text(r.x + r.w - pad(fs), r.y + r.h / 2.0, fs, &escape(line));
        format!("{}\n{text}", rect(r, color, alpha))
    }

    /// A short message in the top-right corner.
    pub fn toast(&self, message: &str, is_error: bool) -> String {
        let fs = self.font_size;
        let w = self.width(message, fs);
        let r = menu::Rect {
            x: self.size.0 - w - fs,
            y: fs,
            w,
            h: fs * 1.6,
        };
        let bg = if is_error { ERROR } else { PANEL };
        self.label(message, r, fs, bg, 0x30)
    }

    pub fn info_width(&self, line: &str) -> f64 {
        self.width(line, self.font_size * 0.85)
    }

    /// The info line in the bottom-left corner.
    pub fn info(&self, line: &str) -> String {
        let fs = self.font_size * 0.85;
        let r = menu::Rect {
            x: self.font_size,
            y: self.size.1 - self.font_size - fs * 1.6,
            w: self.width(line, fs),
            h: fs * 1.6,
        };
        self.label(line, r, fs, PANEL, 0x50)
    }

    /// A line in the bottom-right corner: the "N / M" counter or the file's
    /// path. `row` counts from the bottom, and the box is at most `max_width`
    /// wide.
    pub fn corner(&self, line: &str, row: usize, max_width: f64) -> String {
        let fs = self.font_size * 0.85;
        let line = cut_start(line, |s| self.width(s, fs) <= max_width);
        let (w, h) = (self.width(&line, fs), fs * 1.6);
        let r = menu::Rect {
            x: self.size.0 - self.font_size - w,
            y: self.size.1 - self.font_size - h - (h + self.font_size * 0.3) * row as f64,
            w,
            h,
        };
        self.label(&line, r, fs, PANEL, 0x50)
    }
}

/// The space between a label's text and the sides of its box.
fn pad(fs: f64) -> f64 {
    fs * 0.7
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

/// A box with rounded corners; `alpha` as in `rect`.
fn rounded(r: menu::Rect, radius: f64, color: &str, alpha: u8) -> String {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
    // How far the handles of a Bézier quarter circle are from the corner.
    let k = radius * 0.4477;
    let (w, h) = (r.w, r.h);
    // \p4 counts in 1/8 pixels.
    let points = |points: &[(f64, f64)]| -> String {
        let all: Vec<String> = points
            .iter()
            .map(|(x, y)| format!("{:.0} {:.0}", x * 8.0, y * 8.0))
            .collect();
        all.join(" ")
    };
    let side = |to, a, b, end| format!("l {} b {}", points(&[to]), points(&[a, b, end]));
    format!(
        "{{\\an7\\pos({:.0},{:.0})\\bord0\\shad0\\1c{color}\\1a&H{alpha:02X}&\\p4}}m {} {} {} {} {}{{\\p0}}",
        r.x,
        r.y,
        points(&[(radius, 0.0)]),
        side((w - radius, 0.0), (w - k, 0.0), (w, k), (w, radius)),
        side((w, h - radius), (w, h - k), (w - k, h), (w - radius, h)),
        side((radius, h), (k, h), (0.0, h - k), (0.0, h - radius)),
        side((0.0, radius), (0.0, k), (k, 0.0), (radius, 0.0)),
    )
}

/// A place in a collage whose photo isn't fully there yet.
#[derive(Debug, Clone, Copy)]
pub struct Placeholder {
    pub rect: menu::Rect,
    /// How bright it is now, 0 to 1.
    pub glow: f64,
    /// 1 hides what is behind it, 0 is invisible.
    pub opacity: f64,
}

/// The places of a collage that wait for their photos.
pub fn skeleton(places: &[Placeholder], radius: f64) -> String {
    let events: Vec<String> = places
        .iter()
        .map(|p| {
            let mix = |a: f64, b: f64| (a + (b - a) * p.glow.clamp(0.0, 1.0)).round() as u8;
            let color = format!(
                "&H{:02X}{:02X}{:02X}&",
                mix(42.0, 70.0),
                mix(36.0, 61.0),
                mix(32.0, 54.0)
            );
            let alpha = ((1.0 - p.opacity.clamp(0.0, 1.0)) * 255.0).round() as u8;
            rounded(p.rect, radius, &color, alpha)
        })
        .collect();
    events.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_ass_specials() {
        assert_eq!(escape("a{b}c\\n"), "a\\{b\\}c\\\u{2060}n");
    }

    #[test]
    fn long_paths_lose_their_start() {
        let cut = |line, max| cut_start(line, |s| s.chars().count() <= max);
        assert_eq!(cut("/a/b.jpg", 8), "/a/b.jpg");
        assert_eq!(cut("/a/b.jpg", 6), "…b.jpg");
        assert_eq!(cut("/фото/я.jpg", 6), "…я.jpg");
        assert_eq!(cut("/a/b.jpg", 0), "…");
    }

    #[test]
    fn underlines_the_hotkey_letter() {
        let l = menu::Label::parse("Fi[e]lds");
        assert_eq!(underlined(&l.text, l.underline), "Fi{\\u1}e{\\u0}lds");
    }
}
