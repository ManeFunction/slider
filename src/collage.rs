//! The collage of random photos behind the move folder editor: which photos,
//! how they are laid out, and the picture itself. It comes in parts, so the
//! layout shows before the photos are decoded.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rand::RngExt;
use rand::seq::SliceRandom;

use crate::files;
use crate::imageio::{self, Image};
use crate::menu::Rect;
use crate::sources::Source;

/// Photos in a collage, at most.
pub const PHOTOS: usize = 12;
/// Files opened to find them: some may be broken or unsupported.
const TRIES: usize = PHOTOS * 3;
/// Random arrangements compared to find a good one.
const ARRANGEMENTS: usize = 3000;
/// How far a photo's place may be off its own proportions (the rest is cropped).
const MAX_CROP: f64 = 1.2;
pub const BACKGROUND: [u8; 3] = [0x14, 0x16, 0x1A];

/// What a collage is made of; a new one is made only when this changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub folders: Vec<Source>,
    /// Folders left out when subfolders are taken in.
    pub skip: HashSet<PathBuf>,
    /// The window's width and height.
    pub size: (usize, usize),
}

/// What `make` hands over, in this order: `Empty` alone, or the layout and
/// then every photo once, as they get ready.
#[derive(Debug)]
pub enum Part {
    /// The folders have no photos.
    Empty,
    Layout(Layout),
    /// The photo for the place with this number; `None` when it can't be read.
    Photo(usize, Option<Tile>),
}

/// Where the photos go, in whole pixels.
#[derive(Debug)]
pub struct Layout {
    pub places: Vec<Rect>,
    /// How round the corners are.
    pub radius: f64,
}

/// Makes the collage and gives its parts to `emit`. Stops early when `wanted`
/// says that nobody waits for it any more.
pub fn make(request: &Request, wanted: impl Fn() -> bool + Sync, emit: impl Fn(Part) + Sync) {
    let mut photos: Vec<(PathBuf, f64)> = Vec::new();
    for path in pick(&request.folders, &request.skip)
        .into_iter()
        .take(TRIES)
    {
        if photos.len() == PHOTOS || !wanted() {
            break;
        }
        if let Ok((w, h)) = imageio::size(&path) {
            photos.push((path, w as f64 / h as f64));
        }
    }
    if !wanted() {
        return;
    }
    if photos.is_empty() {
        return emit(Part::Empty);
    }

    let (w, h) = request.size;
    let gap = (w.min(h) as f64 * 0.008).round().max(2.0);
    let aspects: Vec<f64> = photos.iter().map(|p| p.1).collect();
    let places: Vec<Rect> = arrange(&aspects, w as f64, h as f64, gap)
        .into_iter()
        .map(whole_pixels)
        .collect();
    emit(Part::Layout(Layout {
        places: places.clone(),
        radius: gap,
    }));

    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads.min(photos.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= photos.len() || !wanted() {
                        return;
                    }
                    emit(Part::Photo(i, Tile::load(&photos[i].0, places[i], gap)));
                }
            });
        }
    });
}

/// A collage without its photos yet, as a binary PPM.
pub fn blank((w, h): (usize, usize)) -> Vec<u8> {
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend(BACKGROUND.iter().copied().cycle().take(w * h * 3));
    out
}

/// Moves the edges to whole pixels, so neighbours keep their distance.
pub fn whole_pixels(r: Rect) -> Rect {
    let (x, y) = (r.x.round(), r.y.round());
    Rect {
        x,
        y,
        w: (r.x + r.w).round() - x,
        h: (r.y + r.h).round() - y,
    }
}

/// The photos of the folders in random order, taking turns between folders,
/// so a big one doesn't push the others out.
fn pick(folders: &[Source], skip: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let mut rng = rand::rng();
    let mut lists: Vec<Vec<PathBuf>> = folders
        .iter()
        .map(|s| {
            let mut found = Vec::new();
            // A missing folder is just empty.
            files::scan(&s.path, s.subfolders, skip, &mut found, &mut Vec::new());
            found.retain(|f| files::is_photo(f));
            found.shuffle(&mut rng);
            found
        })
        .collect();
    lists.shuffle(&mut rng);
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut out: Vec<PathBuf> = Vec::new();
    for i in 0..longest {
        for file in lists.iter().filter_map(|l| l.get(i)) {
            // The same folder may be in the menu twice.
            if !out.contains(file) {
                out.push(file.clone());
            }
        }
        if out.len() >= TRIES {
            break;
        }
    }
    out
}

/// Photos side by side or one above another, down to single ones.
pub enum Tree {
    Photo(usize),
    Split {
        side_by_side: bool,
        parts: Box<(Tree, Tree)>,
        /// Width / height at which no photo is cropped.
        aspect: f64,
    },
}

impl Tree {
    pub fn random(photos: &[usize], aspects: &[f64], rng: &mut impl RngExt) -> Tree {
        if let [one] = photos {
            return Tree::Photo(*one);
        }
        let n = photos.len();
        let at = rng.random_range((n / 3).max(1)..=(n - (n / 3).max(1)));
        let a = Tree::random(&photos[..at], aspects, rng);
        let b = Tree::random(&photos[at..], aspects, rng);
        let (aa, ba) = (a.aspect(aspects), b.aspect(aspects));
        let side_by_side = rng.random::<bool>();
        Tree::Split {
            side_by_side,
            parts: Box::new((a, b)),
            aspect: if side_by_side {
                aa + ba
            } else {
                1.0 / (1.0 / aa + 1.0 / ba)
            },
        }
    }

    /// Width / height at which no photo is cropped.
    pub fn aspect(&self, aspects: &[f64]) -> f64 {
        match self {
            Tree::Photo(i) => aspects[*i],
            Tree::Split { aspect, .. } => *aspect,
        }
    }

    pub fn place(&self, r: Rect, gap: f64, aspects: &[f64], out: &mut [Rect]) {
        match self {
            Tree::Photo(i) => out[*i] = r,
            Tree::Split {
                side_by_side,
                parts,
                ..
            } => {
                let (a, b) = &**parts;
                let (aa, ba) = (a.aspect(aspects), b.aspect(aspects));
                let (ra, rb) = if *side_by_side {
                    let w = (r.w - gap) * aa / (aa + ba);
                    let x = r.x + w + gap;
                    (
                        Rect { w, ..r },
                        Rect {
                            x,
                            w: r.w - gap - w,
                            ..r
                        },
                    )
                } else {
                    let h = (r.h - gap) * ba / (aa + ba);
                    let y = r.y + h + gap;
                    (
                        Rect { h, ..r },
                        Rect {
                            y,
                            h: r.h - gap - h,
                            ..r
                        },
                    )
                };
                a.place(ra, gap, aspects, out);
                b.place(rb, gap, aspects, out);
            }
        }
    }
}

/// Finds a place for each photo (given by its width / height) on a `w` × `h`
/// screen: tries random arrangements and takes the one that fills the screen
/// best, with little cropping and no photo much smaller than the others.
fn arrange(aspects: &[f64], w: f64, h: f64, gap: f64) -> Vec<Rect> {
    let mut order: Vec<usize> = (0..aspects.len()).collect();
    let mut rng = rand::rng();
    let (full_w, full_h) = (w - gap * 2.0, h - gap * 2.0);
    let mut best = (f64::INFINITY, Vec::new());
    for _ in 0..ARRANGEMENTS {
        order.shuffle(&mut rng);
        let tree = Tree::random(&order, aspects, &mut rng);
        // Too wide or too tall for the screen: leave room around it.
        let aspect = tree.aspect(aspects);
        let area_w = full_w.min(full_h * aspect * MAX_CROP);
        let area_h = full_h.min(full_w / aspect * MAX_CROP);
        let area = Rect {
            x: (w - area_w) / 2.0,
            y: (h - area_h) / 2.0,
            w: area_w,
            h: area_h,
        };
        let mut places = vec![area; aspects.len()];
        tree.place(area, gap, aspects, &mut places);
        if places.iter().any(|r| r.w < gap || r.h < gap) && best.0.is_finite() {
            continue;
        }

        let mean = area_w * area_h / aspects.len() as f64;
        let mut score = 1.0 - area_w * area_h / (full_w * full_h);
        for (r, aspect) in places.iter().zip(aspects) {
            let crop = (r.w.max(1.0) / r.h.max(1.0) / aspect).ln();
            let share = (r.w.max(1.0) * r.h.max(1.0) / mean).ln();
            score += (crop * crop * 8.0 + share * share * 0.15) / aspects.len() as f64;
        }
        if score < best.0 {
            best = (score, places);
        }
    }
    best.1
}

/// A photo cropped to its place, with rounded corners.
pub struct Tile {
    x: usize,
    y: usize,
    pub w: usize,
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for Tile {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Tile({}, {}; {} wide)", self.x, self.y, self.w)
    }
}

impl Tile {
    pub fn h(&self) -> usize {
        self.rgb.len() / 3 / self.w
    }

    /// Draws the photo into a picture made by `blank`, `width` pixels wide.
    pub fn paste(&self, picture: &mut [u8], (width, height): (usize, usize)) {
        let start = picture.len() - width * height * 3;
        for (i, row) in self.rgb.chunks_exact(self.w * 3).enumerate() {
            let at = start + ((self.y + i) * width + self.x) * 3;
            picture[at..at + row.len()].copy_from_slice(row);
        }
    }

    /// `place` is in whole pixels.
    pub fn load(path: &Path, place: Rect, radius: f64) -> Option<Tile> {
        let (x, y) = (place.x as usize, place.y as usize);
        let (w, h) = (place.w as usize, place.h as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let (pw, ph) = imageio::size(path).ok()?;
        // Just large enough to cover the place.
        let scale = (w as f64 / pw as f64).max(h as f64 / ph as f64).min(1.0);
        let longest = (pw.max(ph) as f64 * scale).ceil() as usize;
        let image = imageio::decode(&path.to_string_lossy(), Some(longest)).ok()?;
        Some(Tile {
            x,
            y,
            w,
            rgb: cover(&image, w, h, radius),
        })
    }
}

/// Scales the middle of `image` to cover `w` × `h`.
fn cover(image: &Image, w: usize, h: usize, radius: f64) -> Vec<u8> {
    let step = (image.w as f64 / w as f64).min(image.h as f64 / h as f64);
    // The two neighbours of each target pixel, and how far it is to the second.
    let samples = |target: usize, source: usize| -> Vec<(usize, usize, f32)> {
        let start = (source as f64 - target as f64 * step) / 2.0;
        (0..target)
            .map(|i| {
                let at = (start + (i as f64 + 0.5) * step - 0.5).clamp(0.0, source as f64 - 1.0);
                let first = at as usize;
                (first, (first + 1).min(source - 1), at.fract() as f32)
            })
            .collect()
    };
    let (columns, rows) = (samples(w, image.w), samples(h, image.h));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut out = Vec::with_capacity(w * h * 3);
    for (y, &(y0, y1, ty)) in rows.iter().enumerate() {
        for (x, &(x0, x1, tx)) in columns.iter().enumerate() {
            let shown = coverage(x, y, w, h, radius);
            for (c, &back) in BACKGROUND.iter().enumerate() {
                let px = |x: usize, y: usize| f32::from(image.rgbx[(y * image.w + x) * 4 + c]);
                let top = mix(px(x0, y0), px(x1, y0), tx);
                let bottom = mix(px(x0, y1), px(x1, y1), tx);
                let color = mix(top, bottom, ty);
                out.push(mix(f32::from(back), color, shown).round() as u8);
            }
        }
    }
    out
}

/// How much of a pixel lies inside a `w` × `h` box with rounded corners.
fn coverage(x: usize, y: usize, w: usize, h: usize, radius: f64) -> f32 {
    // How deep the pixel is in a corner's square, on each axis.
    let depth = |at: usize, len: usize| radius - (at.min(len - 1 - at) as f64 + 0.5);
    let (dx, dy) = (depth(x, w), depth(y, h));
    if dx <= 0.0 || dy <= 0.0 {
        return 1.0;
    }
    (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arranges_without_overlaps_or_heavy_crops() {
        let mixed = [
            1.5, 0.67, 1.33, 0.75, 1.78, 1.0, 1.5, 0.56, 1.5, 0.75, 1.33, 0.67,
        ];
        for n in [1, 2, 3, 7, 12] {
            let places = arrange(&mixed[..n], 1600.0, 1000.0, 8.0);
            assert_eq!(places.len(), n);
            for (i, r) in places.iter().enumerate() {
                assert!(r.x >= 7.9 && r.x + r.w <= 1592.1, "{n}: {r:?}");
                assert!(r.y >= 7.9 && r.y + r.h <= 992.1, "{n}: {r:?}");
                let crop = r.w / r.h / mixed[i];
                assert!((0.7..1.43).contains(&crop), "{n}: {crop}");
                for o in &places[..i] {
                    let apart = r.x >= o.x + o.w + 7.9
                        || o.x >= r.x + r.w + 7.9
                        || r.y >= o.y + o.h + 7.9
                        || o.y >= r.y + r.h + 7.9;
                    assert!(apart, "{n}: {r:?} {o:?}");
                }
            }
        }
    }

    #[test]
    fn a_full_collage_fills_the_screen() {
        let places = arrange(&[1.5; 12], 1600.0, 1000.0, 8.0);
        let area: f64 = places.iter().map(|r| r.w * r.h).sum();
        assert!(area > 1600.0 * 1000.0 * 0.9, "{area}");
    }

    #[test]
    fn covers_with_the_middle_and_rounds_the_corners() {
        // Red, green, green, red: the square in the middle is green.
        let (r, g) = ([255, 0, 0, 0], [0, 255, 0, 0]);
        let image = Image {
            w: 4,
            h: 2,
            rgbx: [r, g, g, r, r, g, g, r].concat(),
        };
        assert_eq!(cover(&image, 2, 2, 0.0), [0, 255, 0].repeat(4));
        assert_eq!(coverage(0, 0, 100, 100, 10.0), 0.0);
        assert_eq!(coverage(99, 50, 100, 100, 10.0), 1.0);
    }

    #[test]
    fn pastes_a_photo_into_its_place() {
        let mut picture = blank((3, 2));
        let tile = Tile {
            x: 1,
            y: 1,
            w: 2,
            rgb: vec![9; 6],
        };
        tile.paste(&mut picture, (3, 2));
        let mut expected = b"P6\n3 2\n255\n".to_vec();
        expected.extend(BACKGROUND.repeat(4));
        expected.extend([9; 6]);
        assert_eq!(picture, expected);
    }

    #[test]
    fn a_folder_without_photos_is_empty() {
        let request = Request {
            folders: Vec::new(),
            skip: HashSet::new(),
            size: (100, 100),
        };
        let parts = std::sync::Mutex::new(Vec::new());
        make(&request, || true, |p| parts.lock().unwrap().push(p));
        assert!(matches!(parts.into_inner().unwrap()[..], [Part::Empty]));
    }

    #[test]
    fn picks_photos_from_every_folder() {
        let d = std::env::temp_dir().join(format!("slider-collage-{}", std::process::id()));
        for (dir, n) in [("big", 100), ("small", 2)] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            for i in 0..n {
                std::fs::write(d.join(dir).join(format!("{i}.jpg")), b"x").unwrap();
            }
        }
        std::fs::write(d.join("small/clip.mp4"), b"x").unwrap();
        let picked = pick(
            &["big", "small", "missing"].map(|n| Source {
                path: d.join(n),
                subfolders: false,
            }),
            &HashSet::new(),
        );
        let small = picked[..4]
            .iter()
            .filter(|p| p.starts_with(d.join("small")));
        assert_eq!(small.count(), 2);
        assert!(picked.iter().all(|p| files::is_photo(p)));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
