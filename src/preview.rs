//! The preview of a folder (P in the folders panel): all its photos in their
//! order, in a long collage that scrolls. Photos are picked there to go to the
//! Trash.
//!
//! Threads read the photos' sizes and then the photos near the screen; each
//! part of the collage shows as soon as the sizes of its photos are known.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::collage::Tile;
use crate::files;
use crate::imageio;
use crate::menu::Rect;
use crate::mosaic::{Direction, Mosaic, Screen, Strip};
use crate::painter::{Color, Painter, Texture};
use crate::sources::{self, Source};

/// Photos wider or taller than this (width / height) are cropped.
const ASPECTS: (f64, f64) = (0.4, 5.0);
/// Photos whose sizes are read in one go.
const BATCH: usize = 32;
/// Screens above and below for which photos are loaded, and for which loaded
/// ones are kept.
const LOAD: f64 = 1.0;
const KEEP: f64 = 2.5;
/// How long a photo takes to appear.
const FADE: Duration = Duration::from_millis(200);
/// How fast the scrolling catches up, per second.
const GLIDE: f64 = 16.0;

const WAITING: Color = [0.14, 0.157, 0.18, 1.0];
const ACCENT: Color = [0.169, 0.416, 0.816, 1.0];
const WHITE: Color = [1.0; 4];

/// A width and height in whole pixels.
type Size = (usize, usize);

/// What the threads hand over.
#[derive(Debug)]
pub enum Part {
    /// All the photos, in order.
    Files(Vec<PathBuf>),
    /// Sizes of the photos from this one on; `None` for broken ones.
    Sizes(usize, Vec<Option<Size>>),
    /// A photo scaled to this size; `None` when it can't be read.
    Photo(usize, Size, Option<Tile>),
}

enum Job {
    Scan(Vec<Source>, HashSet<PathBuf>),
    Sizes(usize, Vec<PathBuf>),
    Photo(usize, Size, PathBuf),
}

impl Job {
    fn run(self) -> Part {
        match self {
            Job::Scan(folders, skip) => {
                let mut found = Vec::new();
                for s in &folders {
                    // A missing folder is just empty.
                    files::scan(&s.path, s.subfolders, &skip, &mut found, &mut Vec::new());
                }
                // Folders may be nested in one another.
                let mut seen = HashSet::new();
                found.retain(|f| files::is_photo(f) && seen.insert(f.clone()));
                Part::Files(found)
            }
            Job::Sizes(first, paths) => {
                let sizes = paths.iter().map(|p| imageio::size(p).ok()).collect();
                Part::Sizes(first, sizes)
            }
            Job::Photo(id, (w, h), path) => {
                let place = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: w as f64,
                    h: h as f64,
                };
                Part::Photo(id, (w, h), Tile::load(&path, place, 0.0))
            }
        }
    }
}

#[derive(Default)]
struct Jobs {
    /// These come first, and are replaced when the screen scrolls.
    photos: VecDeque<Job>,
    others: VecDeque<Job>,
    /// Photos being loaded, until their answer is taken.
    running: HashSet<(usize, Size)>,
    closed: bool,
}

/// The threads that read files. They end when it's dropped.
struct Loader(Arc<(Mutex<Jobs>, Condvar)>);

impl Loader {
    fn new(threads: usize, emit: impl Fn(Part) + Send + Sync + 'static) -> Self {
        let shared: Arc<(Mutex<Jobs>, Condvar)> = Arc::default();
        let emit = Arc::new(emit);
        for _ in 0..threads {
            let (shared, emit) = (shared.clone(), emit.clone());
            std::thread::spawn(move || {
                while let Some(job) = next_job(&shared) {
                    emit(job.run());
                }
            });
        }
        Self(shared)
    }

    fn change(&self, change: impl FnOnce(&mut Jobs)) {
        change(&mut self.0.0.lock().unwrap());
        self.0.1.notify_all();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.change(|jobs| jobs.closed = true);
    }
}

fn next_job((jobs, changed): &(Mutex<Jobs>, Condvar)) -> Option<Job> {
    let mut jobs = jobs.lock().unwrap();
    loop {
        if jobs.closed {
            return None;
        }
        if let Some(job) = jobs.photos.pop_front() {
            if let Job::Photo(id, size, _) = job {
                jobs.running.insert((id, size));
            }
            return Some(job);
        }
        if let Some(job) = jobs.others.pop_front() {
            return Some(job);
        }
        jobs = changed.wait(jobs).unwrap();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Its size isn't read yet.
    Unread,
    Broken,
    Fine(Size),
}

struct Photo {
    path: PathBuf,
    state: State,
    selected: bool,
    /// It was moved away.
    gone: bool,
    /// The photo in this size, on screen since then.
    loaded: Option<(Texture, Size, Instant)>,
    /// It can't be decoded.
    failed: bool,
}

pub struct Preview {
    folders: Vec<Source>,
    /// Their number in this list is how photos are told apart; it only grows.
    photos: Vec<Photo>,
    scanned: bool,
    mosaic: Mosaic,
    strip: Strip,
    screen: Screen,
    /// The photo that Space picks.
    cursor: Option<usize>,
    /// Where the pointer is, while the cursor follows it.
    pointer: Option<(f64, f64)>,
    scroll: f64,
    /// Where the scrolling ends.
    target: f64,
    stepped: Instant,
    /// The photos have to be laid out anew.
    stale: bool,
    /// The screen has to be drawn.
    dirty: bool,
    unused: Vec<Texture>,
    loader: Loader,
}

impl Preview {
    /// `emit` gets what the threads have read, for `take`.
    pub fn new(
        folders: Vec<Source>,
        skip: HashSet<PathBuf>,
        screen: Screen,
        threads: usize,
        emit: impl Fn(Part) + Send + Sync + 'static,
    ) -> Self {
        let loader = Loader::new(threads, emit);
        loader.change(|jobs| jobs.others.push_back(Job::Scan(folders.clone(), skip)));
        Self {
            folders,
            photos: Vec::new(),
            scanned: false,
            mosaic: Mosaic::default(),
            strip: Strip::default(),
            screen,
            cursor: None,
            pointer: None,
            scroll: 0.0,
            target: 0.0,
            stepped: Instant::now(),
            stale: true,
            dirty: true,
            unused: Vec::new(),
            loader,
        }
    }

    pub fn folders(&self) -> &[Source] {
        &self.folders
    }

    /// Takes what a thread has read; `upload` makes a texture of a photo.
    pub fn take(&mut self, part: Part, upload: impl FnOnce(&Tile) -> Option<Texture>) {
        match part {
            Part::Files(paths) => {
                self.scanned = true;
                self.loader.change(|jobs| {
                    for (i, batch) in paths.chunks(BATCH).enumerate() {
                        let job = Job::Sizes(i * BATCH, batch.to_vec());
                        jobs.others.push_back(job);
                    }
                });
                self.photos = paths
                    .into_iter()
                    .map(|path| Photo {
                        path,
                        state: State::Unread,
                        selected: false,
                        gone: false,
                        loaded: None,
                        failed: false,
                    })
                    .collect();
                self.stale = true;
            }
            Part::Sizes(first, sizes) => {
                for (photo, size) in self.photos[first..].iter_mut().zip(sizes) {
                    photo.state = size.map_or(State::Broken, State::Fine);
                }
                self.stale = true;
            }
            Part::Photo(id, size, tile) => {
                self.loader.change(|jobs| {
                    jobs.running.remove(&(id, size));
                });
                let photo = &mut self.photos[id];
                match tile.and_then(|t| upload(&t)) {
                    Some(texture) => {
                        // One in another size doesn't fade in again.
                        let old = photo.loaded.take();
                        let since = old.map_or_else(Instant::now, |o| o.2);
                        photo.loaded = Some((texture, size, since));
                        self.unused.extend(old.map(|o| o.0));
                    }
                    None => photo.failed = true,
                }
            }
        }
        self.dirty = true;
    }

    /// Brings the layout, the scrolling and the loading up to date. Returns
    /// whether the screen has to be drawn.
    pub fn step(&mut self, screen: Screen, now: Instant) -> bool {
        if self.screen != screen {
            self.screen = screen;
            self.stale = true;
        }
        let arranged = std::mem::take(&mut self.stale);
        if arranged {
            self.arrange();
        }
        let passed = (now - self.stepped).as_secs_f64().min(0.05);
        self.stepped = now;
        let scrolled = self.scroll != self.target;
        if scrolled {
            let left = (self.target - self.scroll) * (-GLIDE * passed).exp();
            self.scroll = if left.abs() < 0.5 {
                self.target
            } else {
                self.target - left
            };
        }
        if let Some(id) = self.pointer.and_then(|(x, y)| self.photo_at(x, y))
            && self.cursor != Some(id)
        {
            self.cursor = Some(id);
            self.dirty = true;
        }
        if arranged || scrolled || self.dirty {
            self.load();
        }
        std::mem::take(&mut self.dirty) || arranged || scrolled || self.is_moving(now)
    }

    /// Whether the next frame will differ from this one.
    pub fn is_moving(&self, now: Instant) -> bool {
        self.scroll != self.target
            || self.near(0.0).into_iter().any(|i| {
                let loaded = &self.photos[self.strip.shown[i]].loaded;
                loaded.is_some_and(|(_, _, since)| now < since + FADE)
            })
    }

    fn arrange(&mut self) {
        // What is on screen stays there: the first block, as far as it's
        // scrolled, known by one of its photos that is still here.
        let anchor = self.strip.blocks.iter().find(|b| b.end > self.scroll);
        let anchor = anchor.and_then(|b| {
            let mut ids = self.strip.shown[b.photos.clone()].iter();
            let id = *ids.find(|&&id| !self.photos[id].gone)?;
            Some((id, (self.scroll - b.start) / (b.end - b.start)))
        });
        let read = self.photos.iter().take_while(|p| p.state != State::Unread);
        let aspects: Vec<Option<f64>> = read
            .map(|photo| match photo.state {
                State::Fine((w, h)) if !photo.gone => {
                    Some((w as f64 / h as f64).clamp(ASPECTS.0, ASPECTS.1))
                }
                _ => None,
            })
            .collect();
        let more = aspects.len() < self.photos.len();
        self.strip = self.mosaic.lay_out(&aspects, more, self.screen);

        if let Some((id, part)) = anchor
            && self.scroll > 0.0
        {
            let at = self.position(id);
            let block = self.strip.blocks.iter().find(|b| b.photos.contains(&at));
            if let Some(b) = block {
                let left = self.target - self.scroll;
                self.scroll = b.start + part * (b.end - b.start);
                self.target = self.scroll + left;
            }
        }
        self.scroll = self.scroll.clamp(0.0, self.scroll_end());
        self.target = self.target.clamp(0.0, self.scroll_end());
        // A photo that went away leaves the cursor to the one after it.
        let at = self.cursor.map_or(0, |id| self.position(id));
        let shown = &self.strip.shown;
        self.cursor = shown.get(at).or(shown.last()).copied();
    }

    fn scroll_end(&self) -> f64 {
        (self.strip.length - self.screen.length()).max(0.0)
    }

    /// Where a photo is in the strip, or would be.
    fn position(&self, id: usize) -> usize {
        self.strip.shown.partition_point(|&s| s < id)
    }

    /// The photos (by position) on screen and up to `screens` away from it.
    fn near(&self, screens: f64) -> Vec<usize> {
        let length = self.screen.length();
        let more = length * screens;
        let (from, to) = (self.scroll - more, self.scroll + length + more);
        let blocks = &self.strip.blocks;
        blocks[blocks.partition_point(|b| b.end < from)..]
            .iter()
            .take_while(|b| b.start < to)
            .flat_map(|b| b.photos.clone())
            .filter(|&i| {
                let (start, end) = self.screen.span(self.strip.places[i]);
                end >= from && start < to
            })
            .collect()
    }

    /// Asks for the photos that are missing near the screen, those on it
    /// first, and lets go of the ones far away.
    fn load(&mut self) {
        let mut wanted = self.near(0.0);
        let on_screen: HashSet<usize> = wanted.iter().copied().collect();
        wanted.extend(self.near(LOAD).iter().filter(|i| !on_screen.contains(i)));
        let wanted: Vec<(usize, Size)> = wanted
            .into_iter()
            .map(|i| {
                let r = self.strip.places[i];
                (self.strip.shown[i], (r.w as usize, r.h as usize))
            })
            .filter(|&(id, size)| {
                let photo = &self.photos[id];
                !photo.failed && photo.loaded.is_none_or(|l| l.1 != size)
            })
            .collect();
        let photos = &self.photos;
        self.loader.change(|jobs| {
            jobs.photos = wanted
                .into_iter()
                .filter(|job| !jobs.running.contains(job))
                .map(|(id, size)| Job::Photo(id, size, photos[id].path.clone()))
                .collect();
        });

        let keep: HashSet<usize> = self
            .near(KEEP)
            .iter()
            .map(|&i| self.strip.shown[i])
            .collect();
        for (id, photo) in self.photos.iter_mut().enumerate() {
            if photo.loaded.is_some() && !keep.contains(&id) {
                self.unused.extend(photo.loaded.take().map(|l| l.0));
            }
        }
    }

    fn photo_at(&self, x: f64, y: f64) -> Option<usize> {
        let near = self.near(0.0);
        let i = near
            .into_iter()
            .find(|&i| self.on_screen(i).contains(x, y))?;
        Some(self.strip.shown[i])
    }

    /// Where the photo at a position is on the screen.
    fn on_screen(&self, at: usize) -> Rect {
        let (r, scroll) = (self.strip.places[at], self.scroll.round());
        match self.screen.direction {
            Direction::Across => Rect {
                x: r.x - scroll,
                ..r
            },
            Direction::Down => Rect {
                y: r.y - scroll,
                ..r
            },
        }
    }

    // ── what the user does ───────────────────────────────────────────────

    /// The cursor follows the pointer; `None` while it's over something else.
    pub fn point(&mut self, pointer: Option<(f64, f64)>) {
        self.pointer = pointer;
    }

    /// Scrolls by some pixels: at once as a trackpad does, or gliding.
    pub fn scroll_by(&mut self, delta: f64, glide: bool) {
        self.target = (self.target + delta).clamp(0.0, self.scroll_end());
        if !glide {
            self.scroll = self.target;
        }
        self.dirty = true;
    }

    fn move_to(&mut self, at: usize) {
        let Some(&id) = self.strip.shown.get(at) else {
            return;
        };
        self.cursor = Some(id);
        self.pointer = None;
        self.dirty = true;
        let (start, end) = self.screen.span(self.strip.places[at]);
        let (before, after) = self.screen.margins();
        // The start of a photo matters more when it doesn't fit.
        let least = end + after - self.screen.length();
        self.target = self.target.max(least).min(start - before);
        self.target = self.target.clamp(0.0, self.scroll_end());
    }

    /// Scrolls to the cursor, as after turning the strip.
    pub fn reveal_cursor(&mut self) {
        if let Some(id) = self.cursor {
            self.arrange();
            self.move_to(self.position(id));
            self.stale = true;
        }
    }

    /// Moves the cursor to the closest photo on one side of it: `x` and `y`
    /// are -1, 0 or 1.
    pub fn step_to(&mut self, x: f64, y: f64) {
        let Some(at) = self.cursor.map(|id| self.position(id)) else {
            return;
        };
        let blocks = &self.strip.blocks;
        let Some(block) = blocks.iter().position(|b| b.photos.contains(&at)) else {
            return;
        };
        // A neighbour is in the same block or in one next to it.
        let first = blocks[block.saturating_sub(1)].photos.start;
        let last = blocks[(block + 1).min(blocks.len() - 1)].photos.end;
        let from = self.strip.places[at];
        let distance = |i: usize| {
            let to = self.strip.places[i];
            // The space between the two on each axis, below 0 if they overlap.
            let dx = (to.x - from.x - from.w).max(from.x - to.x - to.w);
            let dy = (to.y - from.y - from.h).max(from.y - to.y - to.h);
            let (cx, cy) = (
                to.x + to.w / 2.0 - from.x - from.w / 2.0,
                to.y + to.h / 2.0 - from.y - from.h / 2.0,
            );
            let (ahead, aside, off) = if x != 0.0 { (dx, dy, cy) } else { (dy, dx, cx) };
            let on_side = ahead >= 0.0 && cx * x + cy * y > 0.0;
            on_side.then(|| ahead + aside.max(0.0) * 3.0 + off.abs() * 0.1)
        };
        let closest = (first..last)
            .filter_map(|i| Some((i, distance(i)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = closest {
            self.move_to(i);
        }
    }

    /// Scrolls by a screen and takes the cursor along.
    pub fn step_page(&mut self, delta: f64) {
        let Some(at) = self.cursor.map(|id| self.position(id)) else {
            return;
        };
        let Some(&from) = self.strip.places.get(at) else {
            return;
        };
        let (before, after) = self.screen.margins();
        let page = delta * (self.screen.length() - before - after) * 0.9;
        let to = match self.screen.direction {
            Direction::Across => (from.x + from.w / 2.0 + page, from.y + from.h / 2.0),
            Direction::Down => (from.x + from.w / 2.0, from.y + from.h / 2.0 + page),
        };
        let distance = |r: &Rect| {
            let dx = (r.x - to.0).max(to.0 - r.x - r.w).max(0.0);
            let dy = (r.y - to.1).max(to.1 - r.y - r.h).max(0.0);
            dx.hypot(dy)
        };
        let places = self.strip.places.iter().enumerate();
        let closest = places.min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
        if let Some((i, _)) = closest {
            self.target += page;
            self.move_to(i);
        }
    }

    pub fn go_to_first(&mut self) {
        self.move_to(0);
    }

    pub fn go_to_last(&mut self) {
        self.move_to(self.strip.shown.len().saturating_sub(1));
    }

    /// Selects the photo under the cursor, or takes it out of the selection.
    pub fn toggle(&mut self) {
        if let Some(id) = self.cursor {
            self.photos[id].selected ^= true;
            self.dirty = true;
        }
    }

    /// Does the same with the photo at a point.
    pub fn click(&mut self, x: f64, y: f64) {
        if let Some(id) = self.photo_at(x, y) {
            self.cursor = Some(id);
            self.toggle();
        }
    }

    pub fn selected(&self) -> usize {
        self.photos.iter().filter(|p| p.selected).count()
    }

    /// Returns false when nothing was selected.
    pub fn clear_selection(&mut self) -> bool {
        let any = self.selected() > 0;
        for photo in &mut self.photos {
            photo.selected = false;
        }
        self.dirty |= any;
        any
    }

    /// The selected photos, or else the one under the cursor.
    pub fn picked(&self) -> Vec<PathBuf> {
        let path = |p: &Photo| p.path.clone();
        if self.selected() > 0 {
            return self
                .photos
                .iter()
                .filter(|p| p.selected)
                .map(path)
                .collect();
        }
        self.cursor
            .map(|id| path(&self.photos[id]))
            .into_iter()
            .collect()
    }

    /// Takes out photos that were moved away.
    pub fn remove(&mut self, paths: &HashSet<&Path>) {
        for photo in &mut self.photos {
            if paths.contains(photo.path.as_path()) {
                photo.gone = true;
                photo.selected = false;
            }
        }
        self.stale = true;
    }

    /// Shows photos again that were moved back. Returns false when one of them
    /// belongs here but isn't known: then the folders have to be read again.
    pub fn restore(&mut self, paths: &HashSet<&Path>) -> bool {
        let mut known = 0;
        let mut first = None;
        for (id, photo) in self.photos.iter_mut().enumerate() {
            if paths.contains(photo.path.as_path()) {
                photo.gone = false;
                known += 1;
                first = first.or(Some(id));
            }
        }
        if let Some(id) = first {
            self.arrange();
            self.stale = true;
            self.move_to(self.position(id));
        }
        let here = |path: &Path| {
            files::is_photo(path)
                && self.folders.iter().any(|s| {
                    path.parent() == Some(&s.path) || (s.subfolders && path.starts_with(&s.path))
                })
        };
        known >= paths.iter().filter(|p| here(p)).count()
    }

    // ── what shows ───────────────────────────────────────────────────────

    /// What the line above the photos says.
    pub fn title(&self) -> String {
        let name = match &self.folders[..] {
            [one] => one.path.file_name().map_or_else(
                || sources::display_path(&one.path),
                |n| n.to_string_lossy().into_owned(),
            ),
            _ => "All folders".into(),
        };
        if !self.scanned {
            return format!("{name} · reading…");
        }
        let there = |p: &&Photo| !p.gone && p.state != State::Broken;
        let mut out = match self.photos.iter().filter(there).count() {
            1 => format!("{name} · 1 photo"),
            n => format!("{name} · {n} photos"),
        };
        if self.selected() > 0 {
            out.push_str(&format!(" · {} selected", self.selected()));
        }
        out
    }

    /// The path and the size of the photo under the cursor.
    pub fn details(&self) -> Option<String> {
        let photo = &self.photos[self.cursor?];
        let path = sources::display_path(&photo.path);
        Some(match photo.state {
            State::Fine((w, h)) => format!("{path} · {w} × {h}"),
            _ => path,
        })
    }

    /// There is nothing to show, and nothing will come.
    pub fn is_empty(&self) -> bool {
        let over = |p: &Photo| p.gone || p.state == State::Broken;
        self.scanned && self.photos.iter().all(over)
    }

    /// Draws the photos; `unit` is the size of the text.
    pub fn draw(&mut self, painter: &Painter, unit: f64, now: Instant) {
        for texture in self.unused.drain(..) {
            painter.delete(texture);
        }
        let radius = self.screen.gap();
        let grown = |r: Rect, by: f64| Rect {
            x: r.x - by,
            y: r.y - by,
            w: r.w + by * 2.0,
            h: r.h + by * 2.0,
        };
        for i in self.near(0.0) {
            let (id, r) = (self.strip.shown[i], self.on_screen(i));
            let photo = &self.photos[id];
            let opacity = photo.loaded.map_or(0.0, |(_, _, since)| {
                let time = now.saturating_duration_since(since);
                (time.as_secs_f32() / FADE.as_secs_f32()).min(1.0)
            });
            if opacity < 1.0 {
                painter.fill(r, radius, WAITING);
            }
            if let Some((texture, ..)) = photo.loaded {
                painter.photo(texture, r, radius, opacity);
            }
            if photo.selected {
                painter.ring(r, radius, (unit * 0.3).round(), ACCENT);
                let size = (unit * 1.5).round();
                let badge = Rect {
                    x: r.x + r.w - size - (unit * 0.5).round(),
                    y: r.y + (unit * 0.5).round(),
                    w: size,
                    h: size,
                };
                painter.fill(badge, size, ACCENT);
                painter.check(badge, unit * 0.16, WHITE);
            }
            if self.cursor == Some(id) {
                let line = (unit * 0.1).round().max(1.0);
                painter.ring(grown(r, line), radius + line, line, WHITE);
            }
        }
    }

    /// Frees its textures.
    pub fn close(mut self, painter: &Painter) {
        let loaded = self.photos.iter_mut().filter_map(|p| p.loaded.take());
        for texture in loaded.map(|l| l.0).chain(self.unused.drain(..)) {
            painter.delete(texture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mosaic::tests::{ACROSS, DOWN};

    /// A preview of `n` photos without threads.
    fn preview(n: usize, screen: Screen) -> Preview {
        let folders = vec![Source {
            path: "/in".into(),
            subfolders: false,
        }];
        let mut p = Preview::new(folders, HashSet::new(), screen, 0, |_| {});
        let paths = (0..n).map(|i| format!("/in/{i:03}.jpg").into()).collect();
        let sizes = [(1500, 1000), (1000, 1500), (1600, 900), (1000, 1000)];
        let sizes = (0..n).map(|i| Some(sizes[i * i % 7 % 4])).collect();
        p.take(Part::Files(paths), |_| None);
        p.take(Part::Sizes(0, sizes), |_| None);
        p.step(screen, Instant::now());
        p
    }

    #[test]
    fn arrows_reach_every_photo() {
        for screen in [ACROSS, DOWN] {
            let mut p = preview(100, screen);
            let mut seen = HashSet::from([0]);
            let mut open = vec![0];
            while let Some(at) = open.pop() {
                for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                    p.move_to(at);
                    p.step_to(x, y);
                    let to = p.position(p.cursor.unwrap());
                    if seen.insert(to) {
                        open.push(to);
                    }
                }
            }
            let missing: Vec<usize> = (0..100).filter(|i| !seen.contains(i)).collect();
            assert!(missing.is_empty(), "{missing:?}");
        }
    }

    #[test]
    fn keys_scroll_to_the_cursor() {
        for screen in [ACROSS, DOWN] {
            let mut p = preview(100, screen);
            assert_eq!(p.cursor, Some(0));
            p.go_to_last();
            assert_eq!(p.cursor, Some(99));
            p.step_page(-1.0);
            assert!(p.target < p.scroll_end() && p.cursor < Some(99));
            p.step_page(-1.0);
            p.go_to_first();
            assert_eq!((p.cursor, p.target), (Some(0), 0.0));
        }
    }

    #[test]
    fn turning_keeps_the_cursor_on_screen() {
        let mut p = preview(100, ACROSS);
        p.move_to(50);
        p.scroll = p.target;
        p.step(DOWN, Instant::now());
        p.reveal_cursor();
        p.scroll = p.target;
        assert_eq!(p.cursor, Some(50));
        assert!(p.near(0.0).contains(&50));
    }

    #[test]
    fn the_selection_goes_away_and_comes_back() {
        let mut p = preview(100, ACROSS);
        assert_eq!(p.picked(), [PathBuf::from("/in/000.jpg")]);
        for at in [1, 2] {
            p.move_to(at);
            p.toggle();
        }
        let picked = p.picked();
        assert_eq!(picked, ["/in/001.jpg", "/in/002.jpg"].map(PathBuf::from));
        let paths: HashSet<&Path> = picked.iter().map(PathBuf::as_path).collect();
        p.remove(&paths);
        p.step(ACROSS, Instant::now());
        assert_eq!((p.strip.shown[1], p.cursor), (3, Some(3)));
        assert_eq!(p.title(), "in · 98 photos");
        assert!(p.restore(&paths));
        assert_eq!((p.strip.shown[1], p.cursor, p.selected()), (1, Some(1), 0));
        assert!(!p.restore(&HashSet::from([Path::new("/in/new.jpg")])));
        assert!(p.restore(&HashSet::from([Path::new("/out/a.jpg")])));
    }

    #[test]
    fn the_cursor_follows_the_pointer_until_a_key_is_pressed() {
        let mut p = preview(100, ACROSS);
        let r = p.strip.places[0];
        p.move_to(2);
        p.point(Some((r.x + 5.0, r.y + 5.0)));
        p.step(ACROSS, Instant::now());
        assert_eq!(p.cursor, Some(0));
        // The second block comes to where the first one was.
        p.scroll_by(p.strip.blocks[1].start - r.x, false);
        p.step(ACROSS, Instant::now());
        assert_eq!(p.cursor, Some(p.strip.blocks[1].photos.start));
        p.go_to_first();
        p.step(ACROSS, Instant::now());
        assert_eq!(p.cursor, Some(0));
    }

    #[test]
    fn photos_on_screen_load_first() {
        let p = preview(200, ACROSS);
        let jobs = p.loader.0.0.lock().unwrap();
        let ids: Vec<usize> = jobs
            .photos
            .iter()
            .map(|j| match j {
                Job::Photo(id, ..) => *id,
                _ => panic!("not a photo"),
            })
            .collect();
        let near = p.near(0.0);
        assert_eq!(ids[..near.len()], near);
        assert!(ids.len() > near.len() && ids.len() < 200);
    }

    #[test]
    fn broken_photos_are_left_out() {
        let mut p = preview(3, ACROSS);
        p.take(Part::Sizes(1, vec![None]), |_| None);
        p.step(ACROSS, Instant::now());
        assert_eq!(p.strip.shown, [0, 2]);
        assert_eq!(p.title(), "in · 2 photos");
    }
}
