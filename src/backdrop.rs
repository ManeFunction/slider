//! What covers the slideshow while folders are edited (O and Shift+M): a second mpv
//! player that shows the collage of the highlighted folder. The slideshow's
//! own player keeps its file and its place.

use std::error::Error;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libmpv2::Mpv;
use libmpv2::events::Event;
use libmpv2::render::RenderContext;

use crate::collage::{self, Part, Request};
use crate::heif;
use crate::menu::Rect;
use crate::overlay::{self, Placeholder};

const SCHEME: &str = "slidercollage";
/// Folders passed quickly on the way to another one get no collage.
const SETTLE: Duration = Duration::from_millis(80);
/// The overlay with the places that wait for photos, under all the others.
const OVERLAY_SKELETON: &str = "0";
const SKELETON_Z: &str = "-1";
/// Time between two steps of the animation.
const FRAME: Duration = Duration::from_millis(33);
/// One wave of light over the waiting places.
const PULSE: Duration = Duration::from_millis(1500);
/// How long a photo takes to appear.
const FADE: Duration = Duration::from_millis(300);

/// How far a photo of the collage is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    Loading,
    /// It's in the picture, but not in the file that mpv has.
    Pasted,
    /// It's in the file that mpv is opening.
    Sent,
    /// It's on screen, and its placeholder fades out since then.
    Fading(Instant),
    Shown,
}

/// The places of a collage whose photos are still on their way.
struct Skeleton {
    places: Vec<(Rect, Stage)>,
    radius: f64,
    size: (usize, usize),
    started: Instant,
    /// The next step of the animation; `None` until the empty collage shows.
    next_at: Option<Instant>,
}

impl Skeleton {
    fn placeholders(&self, now: Instant) -> Vec<Placeholder> {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let time = (now - self.started).as_secs_f64() / PULSE.as_secs_f64();
        self.places
            .iter()
            .filter(|(_, stage)| *stage != Stage::Shown)
            .map(|&(rect, stage)| {
                // The light goes from the top left corner to the bottom right one.
                let along = ((rect.x + rect.w / 2.0) / w + (rect.y + rect.h / 2.0) / h) / 2.0;
                let wave = (time - along) * std::f64::consts::TAU;
                Placeholder {
                    rect,
                    glow: (1.0 - wave.cos()) / 2.0,
                    opacity: match stage {
                        Stage::Fading(since) => {
                            1.0 - (now - since).as_secs_f64() / FADE.as_secs_f64()
                        }
                        _ => 1.0,
                    },
                }
            })
            .collect()
    }
}

pub struct Backdrop {
    pub mpv: &'static Mpv,
    pub render: RenderContext<'static>,
    /// The picture that mpv reads.
    picture: Arc<Mutex<Vec<u8>>>,
    /// `None` once all the photos are on screen.
    skeleton: Option<Skeleton>,
    /// Pictures given to mpv so far; the number is in the URL.
    files: u64,
    /// mpv is opening the last of them.
    opening: bool,
    /// What shows or is being made; `None` while the backdrop is off.
    request: Option<Request>,
    /// The number of the last request, for telling late answers.
    latest: Arc<AtomicU64>,
    /// There is something to show, so it covers the slideshow.
    ready: bool,
}

impl Backdrop {
    pub fn new(mpv: &'static Mpv, render: RenderContext<'static>) -> Result<Self, Box<dyn Error>> {
        let picture = Arc::new(Mutex::new(Vec::new()));
        let stream = heif::register_stream(mpv, SCHEME, picture.clone(), |picture, _| {
            Cursor::new(picture.lock().unwrap().clone())
        })?;
        // mpv may read from it for as long as it lives, which is to the end.
        std::mem::forget(stream);
        Ok(Self {
            mpv,
            render,
            picture,
            skeleton: None,
            files: 0,
            opening: false,
            request: None,
            latest: Arc::default(),
            ready: false,
        })
    }

    pub fn is_on(&self) -> bool {
        self.request.is_some()
    }

    pub fn covers(&self) -> bool {
        self.is_on() && self.ready
    }

    /// Asks for a collage, unless it's the one already there. It's made on
    /// another thread, and `done` gets its number with each part of it.
    pub fn show(&mut self, request: Request, done: impl Fn(u64, Part) + Send + Sync + 'static) {
        if self.request.as_ref() == Some(&request) {
            return;
        }
        self.request = Some(request.clone());
        let id = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        let latest = self.latest.clone();
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE);
            let wanted = || latest.load(Ordering::Relaxed) == id;
            if wanted() {
                collage::make(&request, wanted, |part| done(id, part));
            }
        });
    }

    /// Takes a part of the collage. Returns false when it came too late.
    pub fn take(&mut self, id: u64, part: Part) -> bool {
        let Some(request) = &self.request else {
            return false;
        };
        if self.latest.load(Ordering::Relaxed) != id {
            return false;
        }
        match part {
            Part::Empty => {
                self.clear();
                self.ready = true;
            }
            Part::Layout(layout) => {
                let size = request.size;
                *self.picture.lock().unwrap() = collage::blank(size);
                let loading = |r| (r, Stage::Loading);
                self.skeleton = Some(Skeleton {
                    places: layout.places.into_iter().map(loading).collect(),
                    radius: layout.radius,
                    size,
                    started: Instant::now(),
                    next_at: None,
                });
                self.open_picture();
            }
            Part::Photo(i, tile) => {
                let Some(skeleton) = &mut self.skeleton else {
                    return false;
                };
                // The place of a broken photo stays empty.
                if let Some(tile) = tile {
                    tile.paste(&mut self.picture.lock().unwrap(), skeleton.size);
                }
                skeleton.places[i].1 = Stage::Pasted;
                // Photos that come meanwhile go into the next file together.
                if !self.opening {
                    self.open_picture();
                }
            }
        }
        true
    }

    /// Gives mpv the picture as it is now.
    fn open_picture(&mut self) {
        for (_, stage) in self.skeleton.iter_mut().flat_map(|s| &mut s.places) {
            if *stage == Stage::Pasted {
                *stage = Stage::Sent;
            }
        }
        self.files += 1;
        let url = self.url();
        self.opening = self.mpv.command("loadfile", &[&url, "replace"]).is_ok();
    }

    fn url(&self) -> String {
        format!("{SCHEME}://{}", self.files)
    }

    /// mpv shows the last picture it got.
    fn picture_shows(&mut self) {
        self.opening = false;
        self.ready = true;
        let now = Instant::now();
        let Some(skeleton) = &mut self.skeleton else {
            return;
        };
        for (_, stage) in &mut skeleton.places {
            if *stage == Stage::Sent {
                *stage = Stage::Fading(now);
            }
        }
        let more = skeleton.places.iter().any(|p| p.1 == Stage::Pasted);
        if skeleton.next_at.is_none() {
            skeleton.next_at = Some(now);
            self.animate(now);
        }
        if more {
            self.open_picture();
        }
    }

    /// When `animate` has to be called next.
    pub fn next_frame(&self) -> Option<Instant> {
        self.skeleton.as_ref()?.next_at
    }

    /// Draws the next step of the loading animation, when its time has come.
    pub fn animate(&mut self, now: Instant) {
        let Some(skeleton) = &mut self.skeleton else {
            return;
        };
        if skeleton.next_at.is_none_or(|t| now < t) {
            return;
        }
        for (_, stage) in &mut skeleton.places {
            if matches!(stage, Stage::Fading(since) if now >= *since + FADE) {
                *stage = Stage::Shown;
            }
        }
        let places = skeleton.placeholders(now);
        if places.is_empty() {
            return self.drop_skeleton();
        }
        skeleton.next_at = Some(now + FRAME);
        let ass = overlay::skeleton(&places, skeleton.radius);
        let (w, h) = (skeleton.size.0.to_string(), skeleton.size.1.to_string());
        let _ = self.mpv.command(
            "osd-overlay",
            &[OVERLAY_SKELETON, "ass-events", &ass, &w, &h, SKELETON_Z],
        );
    }

    fn drop_skeleton(&mut self) {
        self.skeleton = None;
        let _ = self
            .mpv
            .command("osd-overlay", &[OVERLAY_SKELETON, "none", ""]);
    }

    pub fn hide(&mut self) {
        self.request = None;
        self.ready = false;
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.clear();
    }

    fn clear(&mut self) {
        self.drop_skeleton();
        self.opening = false;
        let _ = self.mpv.command("stop", &[]);
        *self.picture.lock().unwrap() = Vec::new();
    }

    /// Reads mpv's events. Returns true when the first picture is there.
    pub fn drain_events(&mut self) -> bool {
        let was = self.ready;
        while let Some(event) = self.mpv.wait_event(0.0) {
            if matches!(event, Ok(Event::PlaybackRestart)) && self.is_on() {
                // It may still be about a picture that was replaced since.
                let path = self.mpv.get_property::<String>("path");
                if path.is_ok_and(|p| p == self.url()) {
                    self.picture_shows();
                }
            }
        }
        self.ready != was
    }
}
