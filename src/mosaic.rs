//! How the preview lays photos out: blocks about as large as the screen, each
//! arranged like the collage, one after another along a strip that scrolls.
//! Photos keep their order: a block holds photos that follow one another, and
//! so does every part of it.
//!
//! Blocks are kept when photos go away or come back, so the others stay as
//! they are.

use std::collections::HashSet;
use std::ops::Range;

use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::collage::{PHOTOS, Tree, whole_pixels};
use crate::menu::Rect;

/// A smaller block joins the one next to it, and a block of more than
/// `PHOTOS + FEWEST` photos is split.
const FEWEST: usize = 4;
/// Random arrangements compared for a block.
const ARRANGEMENTS: usize = 400;
/// How far the shape wanted for a block may change (as a logarithm) before it
/// is arranged anew.
const TOLERANCE: f64 = 0.15;

/// The way the strip scrolls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    Across,
    Down,
}

/// The window, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub w: f64,
    pub h: f64,
    /// Room for the line above the photos and the one below them.
    pub top: f64,
    pub bottom: f64,
    pub direction: Direction,
}

impl Screen {
    pub fn gap(self) -> f64 {
        (self.w.min(self.h) * 0.008).round().max(2.0)
    }

    /// Its size in the direction of scrolling.
    pub fn length(self) -> f64 {
        match self.direction {
            Direction::Across => self.w,
            Direction::Down => self.h,
        }
    }

    /// The room left before and after the strip.
    pub fn margins(self) -> (f64, f64) {
        match self.direction {
            Direction::Across => (self.gap(), self.gap()),
            Direction::Down => (self.top, self.bottom + self.gap()),
        }
    }

    /// Where a rectangle starts and ends in the direction of scrolling.
    pub fn span(self, r: Rect) -> (f64, f64) {
        match self.direction {
            Direction::Across => (r.x, r.x + r.w),
            Direction::Down => (r.y, r.y + r.h),
        }
    }

    /// What the lines above and below and the gaps leave free.
    fn free(self) -> Rect {
        let gap = self.gap();
        Rect {
            x: gap,
            y: self.top,
            w: (self.w - gap * 2.0).max(1.0),
            h: (self.h - self.top - self.bottom).max(1.0),
        }
    }
}

struct Block {
    photos: Vec<usize>,
    /// The arrangement, and the width / height it was made for.
    plan: Option<(Tree, f64)>,
}

impl Block {
    fn new(photos: Vec<usize>) -> Self {
        Self { photos, plan: None }
    }

    /// Arranges the photos for a shape, unless they are already.
    fn plan(&mut self, aspects: &[Option<f64>], wanted: f64) -> &Tree {
        let fits = |p: &(Tree, f64)| (p.1 / wanted).ln().abs() < TOLERANCE;
        if !self.plan.as_ref().is_some_and(fits) {
            self.plan = Some((arrange(&self.photos, aspects, wanted), wanted));
        }
        &self.plan.as_ref().expect("made above").0
    }
}

/// Finds a good arrangement of photos, in their order, for a block about
/// `wanted` (width / height) in shape: no photo is much smaller than the
/// others. The same photos always get the same one.
fn arrange(photos: &[usize], aspects: &[Option<f64>], wanted: f64) -> Tree {
    let aspects: Vec<f64> = photos.iter().map(|&p| aspects[p].unwrap_or(1.0)).collect();
    let order: Vec<usize> = (0..photos.len()).collect();
    let mut rng = StdRng::seed_from_u64(photos.first().map_or(0, |&p| p as u64));
    let mut places = vec![Rect::default(); photos.len()];
    let mut best: Option<(f64, Tree)> = None;
    for _ in 0..ARRANGEMENTS {
        let tree = Tree::random(&order, &aspects, &mut rng);
        let aspect = tree.aspect(&aspects);
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: aspect,
            h: 1.0,
        };
        tree.place(area, 0.0, &aspects, &mut places);
        let mean = aspect / places.len() as f64;
        let uneven: f64 = places
            .iter()
            .map(|r| (r.w * r.h / mean).ln().powi(2))
            .sum::<f64>()
            / places.len() as f64;
        let score = (aspect / wanted).ln().powi(2) * 2.0 + uneven * 0.15;
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((score, tree));
        }
    }
    best.expect("at least one arrangement").1
}

/// A block on the strip.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// Its photos, by their position in `Strip::shown`.
    pub photos: Range<usize>,
    pub start: f64,
    pub end: f64,
}

/// The photos in their places.
#[derive(Debug, Default)]
pub struct Strip {
    pub shown: Vec<usize>,
    pub places: Vec<Rect>,
    pub blocks: Vec<Placed>,
    /// How long it is, with the margins.
    pub length: f64,
}

#[derive(Default)]
pub struct Mosaic {
    blocks: Vec<Block>,
    /// Photos before this one were put into blocks.
    taken: usize,
}

impl Mosaic {
    /// Lays out the photos, given by their width / height, or `None` for
    /// those left out. With `more` to come, the last ones wait until there are
    /// enough of them for a block.
    pub fn lay_out(&mut self, aspects: &[Option<f64>], more: bool, screen: Screen) -> Strip {
        self.update(aspects);
        self.extend(aspects, more);
        self.balance();
        self.place(aspects, screen)
    }

    /// Takes out photos that went away and puts those back that came back.
    fn update(&mut self, aspects: &[Option<f64>]) {
        let mut known = HashSet::new();
        for block in &mut self.blocks {
            let before = block.photos.len();
            block.photos.retain(|&p| aspects[p].is_some());
            if block.photos.len() != before {
                block.plan = None;
            }
            known.extend(block.photos.iter().copied());
        }
        self.blocks.retain(|b| !b.photos.is_empty());
        for (id, aspect) in aspects[..self.taken.min(aspects.len())].iter().enumerate() {
            if aspect.is_none() || known.contains(&id) {
                continue;
            }
            if self.blocks.is_empty() {
                self.blocks.push(Block::new(Vec::new()));
            }
            let at = self
                .blocks
                .partition_point(|b| b.photos.first().is_some_and(|&p| p < id));
            let block = &mut self.blocks[at.saturating_sub(1)];
            let at = block.photos.partition_point(|&p| p < id);
            block.photos.insert(at, id);
            block.plan = None;
        }
    }

    /// Makes blocks of new photos.
    fn extend(&mut self, aspects: &[Option<f64>], more: bool) {
        let new: Vec<usize> = (self.taken..aspects.len())
            .filter(|&p| aspects[p].is_some())
            .collect();
        let mut rest = &new[..];
        while rest.len() >= PHOTOS + FEWEST || (!more && !rest.is_empty()) {
            let n = if rest.len() < PHOTOS + FEWEST {
                rest.len()
            } else {
                PHOTOS
            };
            let (block, later) = rest.split_at(n);
            self.taken = block[n - 1] + 1;
            self.blocks.push(Block::new(block.to_vec()));
            rest = later;
        }
    }

    /// Joins blocks that became too small, and splits those too large.
    fn balance(&mut self) {
        let mut out: Vec<Block> = Vec::new();
        for block in self.blocks.drain(..) {
            match out.last_mut() {
                Some(last) if last.photos.len() < FEWEST || block.photos.len() < FEWEST => {
                    last.photos.extend(block.photos);
                    last.plan = None;
                }
                _ => out.push(block),
            }
        }
        for block in out {
            let n = block.photos.len();
            if n < PHOTOS + FEWEST {
                self.blocks.push(block);
                continue;
            }
            let parts = ((n as f64 / PHOTOS as f64).round() as usize).max(2);
            for i in 0..parts {
                let part = &block.photos[n * i / parts..n * (i + 1) / parts];
                self.blocks.push(Block::new(part.to_vec()));
            }
        }
    }

    fn place(&mut self, aspects: &[Option<f64>], screen: Screen) -> Strip {
        let (gap, free) = (screen.gap(), screen.free());
        let (before, after) = screen.margins();
        let single = self.blocks.len() == 1;
        let mut out = Strip::default();
        let mut at = before;
        for block in &mut self.blocks {
            let share = block.photos.len() as f64 / PHOTOS as f64;
            let wanted = match screen.direction {
                _ if single => free.w / free.h,
                Direction::Across => free.w / free.h * share,
                Direction::Down => screen.w / screen.h / share,
            };
            let of_block: Vec<f64> = block
                .photos
                .iter()
                .map(|&p| aspects[p].unwrap_or(1.0))
                .collect();
            let tree = block.plan(aspects, wanted);
            let aspect = tree.aspect(&of_block);
            let area = if single {
                // All of them fit on the screen.
                let w = free.w.min(free.h * aspect);
                let h = w / aspect;
                Rect {
                    x: free.x + (free.w - w) / 2.0,
                    y: free.y + (free.h - h) / 2.0,
                    w,
                    h,
                }
            } else if screen.direction == Direction::Across {
                Rect {
                    x: at,
                    w: (free.h * aspect).round(),
                    ..free
                }
            } else {
                Rect {
                    y: at,
                    h: (free.w / aspect).round(),
                    ..free
                }
            };
            let first = out.places.len();
            let mut places = vec![area; of_block.len()];
            tree.place(area, gap, &of_block, &mut places);
            out.places.extend(places.into_iter().map(whole_pixels));
            out.shown.extend(&block.photos);
            let (start, end) = screen.span(area);
            out.blocks.push(Placed {
                photos: first..out.places.len(),
                start,
                end,
            });
            at = end + gap;
        }
        // One block is never longer than the screen.
        out.length = match out.blocks.last() {
            Some(last) if !single => last.end + after,
            _ => 0.0,
        };
        out
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const ACROSS: Screen = Screen {
        w: 1600.0,
        h: 1000.0,
        top: 50.0,
        bottom: 40.0,
        direction: Direction::Across,
    };
    pub const DOWN: Screen = Screen {
        direction: Direction::Down,
        ..ACROSS
    };

    fn mixed(n: usize) -> Vec<Option<f64>> {
        let some = [1.5, 0.67, 1.33, 0.75, 1.78, 1.0, 1.5, 0.56, 1.5, 4.0, 1.33];
        (0..n).map(|i| Some(some[i % some.len()])).collect()
    }

    #[test]
    fn photos_keep_their_order_and_shape_and_do_not_overlap() {
        let aspects = mixed(100);
        for screen in [ACROSS, DOWN] {
            let strip = Mosaic::default().lay_out(&aspects, false, screen);
            assert_eq!(strip.shown, (0..100).collect::<Vec<_>>());
            for (i, r) in strip.places.iter().enumerate() {
                let crop = r.w / r.h / aspects[i].unwrap();
                assert!((0.8..1.25).contains(&crop), "{crop}");
                for o in &strip.places[..i] {
                    let apart = r.x >= o.x + o.w || o.x >= r.x + r.w;
                    assert!(apart || r.y >= o.y + o.h || o.y >= r.y + r.h);
                }
            }
            // About as many on a screen as in the collage.
            let screens = strip.length / screen.length();
            assert!((6.0..12.0).contains(&screens), "{screens}");
            for pair in strip.blocks.windows(2) {
                assert_eq!(pair[0].end + screen.gap(), pair[1].start);
            }
        }
    }

    #[test]
    fn a_few_photos_fit_on_the_screen() {
        for n in [1, 3, 15] {
            for screen in [ACROSS, DOWN] {
                let strip = Mosaic::default().lay_out(&mixed(n), false, screen);
                assert_eq!((strip.places.len(), strip.length), (n, 0.0));
                for r in &strip.places {
                    assert!(r.x >= 0.0 && r.x + r.w <= 1600.0, "{r:?}");
                    assert!(r.y >= 50.0 && r.y + r.h <= 960.0, "{r:?}");
                }
            }
        }
    }

    #[test]
    fn blocks_stay_as_they_are_when_more_photos_come() {
        let aspects = mixed(100);
        let mut mosaic = Mosaic::default();
        let part = mosaic.lay_out(&aspects[..30], true, ACROSS);
        assert_eq!(part.shown.len(), 24);
        let all = mosaic.lay_out(&aspects, false, ACROSS);
        assert_eq!(all.places[..24], part.places);
        let at_once = Mosaic::default().lay_out(&aspects, false, ACROSS);
        assert_eq!(all.places, at_once.places);
    }

    #[test]
    fn only_the_block_of_a_gone_photo_changes() {
        let mut aspects = mixed(100);
        let mut mosaic = Mosaic::default();
        let before = mosaic.lay_out(&aspects, false, ACROSS);
        let gone = [aspects[30].take(), aspects[31].take()];
        let less = mosaic.lay_out(&aspects, false, ACROSS);
        assert_eq!(less.shown.len(), 98);
        assert_eq!(less.places[..24], before.places[..24]);
        let sizes = |p: &[Rect]| p.iter().map(|r| (r.w, r.h)).collect::<Vec<_>>();
        assert_eq!(sizes(&less.places[34..]), sizes(&before.places[36..]));
        [aspects[30], aspects[31]] = gone;
        let back = mosaic.lay_out(&aspects, false, ACROSS);
        assert_eq!(back.places, before.places);
    }

    #[test]
    fn whole_blocks_go_and_come_back() {
        let all = mixed(100);
        let mut some = all.clone();
        some[3..99].fill(None);
        let mut mosaic = Mosaic::default();
        mosaic.lay_out(&all, false, DOWN);
        assert_eq!(mosaic.lay_out(&some, false, DOWN).shown, [0, 1, 2, 99]);
        assert!(mosaic.lay_out(&[None; 100], false, DOWN).shown.is_empty());
        let back = mosaic.lay_out(&all, false, DOWN);
        assert_eq!(back.shown, (0..100).collect::<Vec<_>>());
        assert!(
            back.blocks
                .iter()
                .all(|b| (4..16).contains(&b.photos.len()))
        );
    }
}
