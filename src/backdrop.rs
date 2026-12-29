//! What covers the slideshow while folders are edited (O and Shift+M): a second mpv
//! player that shows the collage of the highlighted folder. The slideshow's
//! own player keeps its file and its place.

use std::error::Error;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libmpv2::Mpv;
use libmpv2::events::Event;
use libmpv2::render::RenderContext;

use crate::collage::{self, Request};
use crate::heif;

const SCHEME: &str = "slidercollage";
/// Folders passed quickly on the way to another one get no collage.
const SETTLE: Duration = Duration::from_millis(80);

pub struct Backdrop {
    pub mpv: &'static Mpv,
    pub render: RenderContext<'static>,
    /// The picture that mpv reads.
    picture: Arc<Mutex<Vec<u8>>>,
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
    /// another thread, and `done` gets its number and the picture.
    pub fn show(
        &mut self,
        request: Request,
        done: impl FnOnce(u64, Option<Vec<u8>>) + Send + 'static,
    ) {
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
                done(id, collage::make(&request, wanted));
            }
        });
    }

    /// Takes a finished picture. Returns false when it came too late.
    pub fn take(&mut self, id: u64, picture: Option<Vec<u8>>) -> bool {
        if !self.is_on() || self.latest.load(Ordering::Relaxed) != id {
            return false;
        }
        match picture {
            Some(p) => {
                *self.picture.lock().unwrap() = p;
                let _ = self
                    .mpv
                    .command("loadfile", &[&format!("{SCHEME}://{id}"), "replace"]);
            }
            None => {
                self.clear();
                self.ready = true;
            }
        }
        true
    }

    pub fn hide(&mut self) {
        self.request = None;
        self.ready = false;
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.clear();
    }

    fn clear(&self) {
        let _ = self.mpv.command("stop", &[]);
        *self.picture.lock().unwrap() = Vec::new();
    }

    /// Reads mpv's events. Returns true when the first picture is there.
    pub fn drain_events(&mut self) -> bool {
        let was = self.ready;
        while let Some(event) = self.mpv.wait_event(0.0) {
            if matches!(event, Ok(Event::PlaybackRestart)) && self.is_on() {
                self.ready = true;
            }
        }
        self.ready != was
    }
}
