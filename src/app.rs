//! The window, the libmpv player inside it, and all input handling.

use std::error::Error;
use std::ffi::{CString, c_void};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glutin::config::{ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    Version,
};
use glutin::display::{Display, GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use libmpv2::Mpv;
use libmpv2::events::Event;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{Fullscreen, Window, WindowId};

use crate::files::{self, Moved};
use crate::heif::{self, HeifProtocol};
use crate::keys;
use crate::library::Library;
use crate::menu::{Choice, Layout, MenuNode, MoveMenu};
use crate::overlay;
use crate::selftest::{Script, Step};
use crate::state::{self, State};

/// Everything the app starts with, gathered by `main`.
pub struct Settings {
    pub library: Library,
    pub menu: Vec<MenuNode>,
    pub photo_duration: f64,
    pub shuffle: bool,
    pub autoplay: bool,
    pub fullscreen: bool,
    pub show_info: bool,
    pub font: String,
    /// Where the session is saved.
    pub state_path: PathBuf,
    /// The file (and its place) to start from.
    pub resume: (Option<PathBuf>, Option<usize>),
    /// Problems found at startup, shown once the window is up.
    pub notices: Vec<String>,
    /// Shown in the middle of the window when there is nothing to play.
    pub empty_hint: String,
}

#[derive(Debug, Clone, Copy)]
pub enum UserEvent {
    /// mpv has events queued.
    Mpv,
    /// mpv has a new frame to draw.
    Redraw,
}

const OVERLAY_MENU: &str = "1";
const OVERLAY_INFO: &str = "2";
const OVERLAY_TOAST: &str = "3";
const OVERLAY_MESSAGE: &str = "4";

const TOAST_TIME: Duration = Duration::from_millis(1800);
const ERROR_TIME: Duration = Duration::from_secs(6);
const CURSOR_IDLE: Duration = Duration::from_secs(2);

struct Gl {
    window: Window,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

struct Toast {
    text: String,
    error: bool,
    until: Instant,
}

pub struct App {
    settings: Settings,
    proxy: EventLoopProxy<UserEvent>,
    gl: Option<Gl>,
    mpv: Option<&'static Mpv>,
    render: Option<RenderContext<'static>>,
    heif: Option<HeifProtocol>,
    moving: bool,
    menu: MoveMenu,
    layout: Option<Layout>,
    undo: Vec<Moved>,
    toast: Option<Toast>,
    show_info: bool,
    shuffled: bool,
    paused: bool,
    duration: f64,
    fullscreen: bool,
    mods: ModifiersState,
    pointer: PhysicalPosition<f64>,
    cursor_hide_at: Option<Instant>,
    cursor_visible: bool,
    empty: bool,
    display: Option<Display>,
    script: Option<Script>,
    snap: Option<String>,
}

impl App {
    pub fn new(settings: Settings, proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            shuffled: settings.shuffle,
            paused: !settings.autoplay,
            duration: settings.photo_duration,
            fullscreen: settings.fullscreen,
            show_info: settings.show_info,
            settings,
            proxy,
            gl: None,
            mpv: None,
            render: None,
            heif: None,
            moving: false,
            menu: MoveMenu::default(),
            layout: None,
            undo: Vec::new(),
            toast: None,
            pointer: PhysicalPosition::new(0.0, 0.0),
            cursor_hide_at: None,
            cursor_visible: true,
            mods: ModifiersState::empty(),
            empty: false,
            display: None,
            script: Script::from_env(),
            snap: None,
        }
    }

    fn start(&mut self, el: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        let mut attrs = Window::default_attributes()
            .with_title("Slider")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        if self.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(el, ConfigTemplateBuilder::new(), |configs| {
                configs
                    .reduce(|a, b| {
                        if b.num_samples() < a.num_samples() {
                            b
                        } else {
                            a
                        }
                    })
                    .expect("an OpenGL config")
            })?;
        let window = window.ok_or("no window")?;
        let raw = window.window_handle()?.as_raw();
        let display = config.display();
        let core = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 2))))
            .with_profile(GlProfile::Core)
            .build(Some(raw));
        let any = ContextAttributesBuilder::new().build(Some(raw));
        let context = unsafe {
            display
                .create_context(&config, &core)
                .or_else(|_| display.create_context(&config, &any))?
        };
        let surface_attrs = window.build_surface_attributes(Default::default())?;
        let surface = unsafe { display.create_window_surface(&config, &surface_attrs)? };
        let context = context.make_current(&surface)?;
        let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN));

        self.display = Some(display.clone());
        let mpv = self.start_mpv(display)?;
        self.gl = Some(Gl {
            window,
            surface,
            context,
        });
        self.load_playlist(mpv)?;
        for n in std::mem::take(&mut self.settings.notices) {
            self.notify(&n, true);
        }
        self.cursor_hide_at = Some(Instant::now() + CURSOR_IDLE);
        Ok(())
    }

    fn start_mpv(&mut self, display: Display) -> Result<&'static Mpv, Box<dyn Error>> {
        let duration = self.duration.to_string();
        let pause = if self.paused { "yes" } else { "no" };
        let font = self.settings.font.clone();
        let mut mpv = Mpv::with_initializer(|init| {
            for (k, v) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-safe"),
                ("config", "no"),
                ("load-scripts", "no"),
                ("osc", "no"),
                ("ytdl", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("terminal", "no"),
                ("idle", "yes"),
                ("keep-open", "no"),
                ("loop-playlist", "inf"),
                ("prefetch-playlist", "yes"),
                // The playlist is our own file; without this mpv refuses the
                // HEIF stream entries in it as coming from an untrusted playlist.
                ("load-unsafe-playlists", "yes"),
                ("sub-auto", "no"),
                ("audio-display", "no"),
                ("osd-level", "0"),
                ("image-display-duration", duration.as_str()),
                ("pause", pause),
            ] {
                init.set_option(k, v)?;
            }
            if cfg!(debug_assertions) && std::env::var_os("SLIDER_MPV_LOG").is_some() {
                init.set_option("terminal", "yes")?;
                init.set_option("msg-level", "all=v")?;
            }
            if !font.is_empty() {
                init.set_option("osd-font", font.as_str())?;
            }
            Ok(())
        })?;
        let proxy = self.proxy.clone();
        mpv.set_wakeup_callback(move || {
            let _ = proxy.send_event(UserEvent::Mpv);
        });
        // The player lives as long as the process; leaking it lets the render
        // context borrow it for 'static.
        let mpv: &'static Mpv = Box::leak(Box::new(mpv));
        self.heif = Some(heif::register(mpv)?);

        fn proc_address(display: &Display, name: &str) -> *mut c_void {
            match CString::new(name) {
                Ok(name) => display.get_proc_address(&name) as *mut c_void,
                Err(_) => std::ptr::null_mut(),
            }
        }
        let mut render = mpv.create_render_context(vec![
            RenderParam::ApiType(RenderParamApiType::OpenGl),
            RenderParam::InitParams(OpenGLInitParams {
                get_proc_address: proc_address,
                ctx: display,
            }),
        ])?;
        let proxy = self.proxy.clone();
        render.set_update_callback(move || {
            let _ = proxy.send_event(UserEvent::Redraw);
        });
        self.mpv = Some(mpv);
        self.render = Some(render);
        Ok(mpv)
    }

    /// Hands files to mpv through a temporary playlist file, which is far
    /// faster than one command per file.
    fn append_files(&self, files: &[PathBuf]) -> Result<(), Box<dyn Error>> {
        self.load_files(files, "append")
    }

    /// `mode` is a loadlist flag: "append", or "replace" to play the list now.
    fn load_files(&self, files: &[PathBuf], mode: &str) -> Result<(), Box<dyn Error>> {
        let Some(mpv) = self.mpv else { return Ok(()) };
        if files.is_empty() {
            return Ok(());
        }
        let list = std::env::temp_dir().join(format!("slider-{}.m3u", std::process::id()));
        let mut text = String::from("#EXTM3U\n");
        for f in files {
            text.push_str(&heif::url(f));
            text.push('\n');
        }
        std::fs::write(&list, text)?;
        let loaded = mpv.command("loadlist", &[&list.to_string_lossy(), mode]);
        let _ = std::fs::remove_file(&list);
        Ok(loaded?)
    }

    /// Starts the slideshow at the file the last session ended on.
    fn load_playlist(&mut self, mpv: &Mpv) -> Result<(), Box<dyn Error>> {
        let library = &self.settings.library;
        if library.is_empty() {
            self.empty = true;
            self.draw_message();
            return Ok(());
        }
        let (file, index) = &self.settings.resume;
        let start = library.start(file.as_deref(), *index, self.shuffled);
        let order = library.order(start, self.shuffled);
        self.append_files(&order)?;
        mpv.command("playlist-play-index", &["0"])?;
        Ok(())
    }

    /// Rebuilds what plays after the current file, in order or shuffled.
    fn reorder_after_current(&mut self) {
        let current = self
            .mpv
            .and_then(|m| m.get_property::<String>("path").ok())
            .map(|p| heif::path_of(&p));
        let library = &self.settings.library;
        match current.and_then(|c| library.position(&c)) {
            Some(i) => {
                let order = library.order(i, self.shuffled);
                self.command("playlist-clear", &[]);
                let _ = self.append_files(&order[1..]);
            }
            None if !library.is_empty() => {
                let order = library.order(0, self.shuffled);
                self.command("playlist-clear", &[]);
                let _ = self.append_files(&order);
                self.command("playlist-play-index", &["0"]);
            }
            None => {}
        }
    }

    /// Jumps to the first file of the current file's source folder; from
    /// there, to the first file of the whole slideshow.
    fn go_to_start(&mut self) {
        let library = &self.settings.library;
        if library.is_empty() {
            return;
        }
        let current = self
            .mpv
            .and_then(|m| m.get_property::<String>("path").ok())
            .and_then(|p| library.position(&heif::path_of(&p)));
        let (target, all) = match current {
            Some(i) if library.folder_start(i) != i => (library.folder_start(i), false),
            _ => (0, true),
        };
        let order = library.order(target, self.shuffled);
        let name = order[0]
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Err(e) = self.load_files(&order, "replace") {
            self.notify(&format!("Can't jump: {e}"), true);
            return;
        }
        if self.empty {
            self.empty = false;
            self.draw_message();
        }
        if all {
            self.notify("Start of the slideshow", false);
        } else {
            self.notify(&format!("Start of {name}"), false);
        }
    }

    fn save_state(&self) {
        let current = self
            .mpv
            .and_then(|m| m.get_property::<String>("path").ok())
            .map(|p| heif::path_of(&p));
        let last_index = current
            .as_ref()
            .and_then(|c| self.settings.library.position(c));
        let state = State {
            autoplay: Some(!self.paused),
            shuffle: Some(self.shuffled),
            photo_duration: Some(self.duration),
            fullscreen: Some(self.fullscreen),
            show_info: Some(self.show_info),
            last_file: current,
            last_index,
        };
        if let Err(e) = state::save(&self.settings.state_path, &state) {
            eprintln!(
                "slider: can't save {}: {e}",
                self.settings.state_path.display()
            );
        }
    }

    // ── drawing ──────────────────────────────────────────────────────────

    fn size(&self) -> (f64, f64) {
        self.gl.as_ref().map_or((1.0, 1.0), |g| {
            let s = g.window.inner_size();
            (s.width.max(1) as f64, s.height.max(1) as f64)
        })
    }

    fn font_size(&self) -> f64 {
        let scale = self.gl.as_ref().map_or(1.0, |g| g.window.scale_factor());
        (15.0 * scale).max(self.size().1 / 70.0)
    }

    fn overlay(&self, id: &str, ass: Option<&str>) {
        let Some(mpv) = self.mpv else { return };
        let (w, h) = self.size();
        let (w, h) = ((w as i64).to_string(), (h as i64).to_string());
        let _ = match ass {
            Some(data) => mpv.command("osd-overlay", &[id, "ass-events", data, &w, &h]),
            None => mpv.command("osd-overlay", &[id, "none", ""]),
        };
    }

    fn draw_menu(&mut self) {
        if !self.moving {
            self.layout = None;
            self.overlay(OVERLAY_MENU, None);
            return;
        }
        let layout = self.menu.layout(&self.settings.menu, self.font_size());
        let ass = overlay::menu(&self.menu, &self.settings.menu, &layout);
        self.layout = Some(layout);
        self.overlay(OVERLAY_MENU, Some(&ass));
    }

    fn draw_toast(&self) {
        match &self.toast {
            Some(t) => {
                let ass = overlay::toast(&t.text, t.error, self.size().0, self.font_size());
                self.overlay(OVERLAY_TOAST, Some(&ass));
            }
            None => self.overlay(OVERLAY_TOAST, None),
        }
    }

    fn draw_info(&self) {
        let Some(mpv) = self.mpv.filter(|_| self.show_info) else {
            self.overlay(OVERLAY_INFO, None);
            return;
        };
        let mut pos = mpv.get_property::<i64>("playlist-pos").unwrap_or(-1);
        let mut count = mpv.get_property::<i64>("playlist-count").unwrap_or(0);
        // In order, count from the start of the library, not of the rotated playlist.
        if !self.shuffled {
            let current = mpv
                .get_property::<String>("path")
                .map(|p| heif::path_of(&p));
            if let Some(i) = current
                .ok()
                .and_then(|c| self.settings.library.position(&c))
            {
                pos = i as i64;
                count = self.settings.library.len() as i64;
            }
        }
        let name = mpv.get_property::<String>("filename").unwrap_or_default();
        let mode = if self.paused {
            "manual".to_string()
        } else {
            format!("auto {} s", fmt_secs(self.duration))
        };
        let shuffle = if self.shuffled { " · shuffle" } else { "" };
        let line = format!("{} / {count} · {name} · {mode}{shuffle}", pos + 1);
        self.overlay(
            OVERLAY_INFO,
            Some(&overlay::info(&line, self.size().1, self.font_size())),
        );
    }

    fn draw_message(&self) {
        if self.empty {
            let (w, h) = self.size();
            let ass = overlay::message(&self.settings.empty_hint, w, h, self.font_size());
            self.overlay(OVERLAY_MESSAGE, Some(&ass));
        } else {
            self.overlay(OVERLAY_MESSAGE, None);
        }
    }

    fn redraw_overlays(&mut self) {
        self.draw_menu();
        self.draw_toast();
        self.draw_info();
        self.draw_message();
    }

    fn notify(&mut self, text: &str, error: bool) {
        let until = Instant::now() + if error { ERROR_TIME } else { TOAST_TIME };
        self.toast = Some(Toast {
            text: text.to_string(),
            error,
            until,
        });
        self.draw_toast();
    }

    fn render_frame(&mut self) {
        let (Some(gl), Some(render)) = (&self.gl, &self.render) else {
            return;
        };
        let size = gl.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        if render
            .render::<()>(0, size.width as i32, size.height as i32, true)
            .is_ok()
        {
            if let (Some(name), Some(script), Some(display)) =
                (self.snap.take(), &self.script, &self.display)
            {
                script.snap(display, &name, size.width as i32, size.height as i32);
            }
            let _ = gl.surface.swap_buffers(&gl.context);
        }
    }

    // ── actions ──────────────────────────────────────────────────────────

    fn command(&self, name: &str, args: &[&str]) {
        if let Some(mpv) = self.mpv {
            let _ = mpv.command(name, args);
        }
    }

    fn toggle_autoplay(&mut self) {
        self.paused = !self.paused;
        if let Some(mpv) = self.mpv {
            let _ = mpv.set_property("pause", self.paused);
        }
        let text = if self.paused {
            "Autoplay off".to_string()
        } else {
            format!("Autoplay on · {} s per photo", fmt_secs(self.duration))
        };
        self.notify(&text, false);
        self.draw_info();
    }

    fn toggle_shuffle(&mut self) {
        self.shuffled = !self.shuffled;
        self.reorder_after_current();
        self.notify(
            if self.shuffled {
                "Shuffle on"
            } else {
                "Shuffle off"
            },
            false,
        );
        self.draw_info();
    }

    fn change_duration(&mut self, delta: f64) {
        self.duration = (self.duration + delta).clamp(1.0, 3600.0).round();
        if let Some(mpv) = self.mpv {
            let _ = mpv.set_property("image-display-duration", self.duration);
        }
        self.notify(&format!("Photo time: {} s", fmt_secs(self.duration)), false);
        self.draw_info();
    }

    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if let Some(gl) = &self.gl {
            gl.window
                .set_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        }
    }

    fn enter_move_mode(&mut self) {
        if self.settings.menu.is_empty() {
            self.notify(
                "No move folders yet: add [[move]] entries to the config",
                true,
            );
            return;
        }
        self.moving = true;
        self.menu.reset();
        self.set_cursor_visible(true);
        self.draw_menu();
    }

    fn leave_move_mode(&mut self) {
        self.moving = false;
        self.draw_menu();
    }

    fn apply_choice(&mut self, choice: Choice) {
        if let Choice::Folder { path, trail } = choice {
            self.move_current(&path, &trail);
        }
        self.draw_menu();
    }

    /// The file on screen and its place in the playlist.
    fn current_file(&mut self) -> Option<(PathBuf, i64)> {
        let mpv = self.mpv?;
        match (
            mpv.get_property::<String>("path"),
            mpv.get_property::<i64>("playlist-pos"),
        ) {
            (Ok(path), Ok(index)) if index >= 0 => Some((heif::path_of(&path), index)),
            _ => {
                self.notify("No file on screen", true);
                None
            }
        }
    }

    /// Moves the file on screen to the Trash and goes on to the next one.
    fn trash_current(&mut self) {
        let Some((from, index)) = self.current_file() else {
            return;
        };
        match files::trash(&from) {
            Ok(to) => {
                let name = from
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let place = self.settings.library.remove(&from).unwrap_or(0);
                self.undo.push(Moved {
                    from,
                    to,
                    index,
                    place,
                });
                self.command("playlist-remove", &["current"]);
                self.notify(&format!("Moved to Trash: {name}"), false);
            }
            Err(e) => self.notify(&format!("Can't move to Trash: {e}"), true),
        }
    }

    /// Moves the file on screen into `dir` and goes on to the next one.
    fn move_current(&mut self, dir: &Path, trail: &[String]) {
        let Some((from, index)) = self.current_file() else {
            return;
        };
        if from.parent() == Some(dir) {
            self.notify(&format!("Already in {}", trail.join(" › ")), true);
            return;
        }
        match files::move_into(&from, dir) {
            Ok(to) => {
                let place = self.settings.library.remove(&from).unwrap_or(0);
                self.undo.push(Moved {
                    from,
                    to,
                    index,
                    place,
                });
                self.command("playlist-remove", &["current"]);
                self.notify(&format!("→ {}", trail.join(" › ")), false);
            }
            Err(e) => self.notify(&format!("Can't move: {e}"), true),
        }
    }

    fn undo_move(&mut self) {
        let Some(m) = self.undo.pop() else {
            self.notify("Nothing to undo", false);
            return;
        };
        if let Err(e) = files::move_back(&m) {
            self.notify(&format!("Can't undo: {e}"), true);
            self.undo.push(m);
            return;
        }
        let count = self
            .mpv
            .and_then(|m| m.get_property::<i64>("playlist-count").ok())
            .unwrap_or(0);
        self.settings.library.insert(m.place, m.from.clone());
        let index = m.index.clamp(0, count).to_string();
        self.command("loadfile", &[&heif::url(&m.from), "insert-at", &index]);
        self.command("playlist-play-index", &[&index]);
        if self.empty {
            self.empty = false;
            self.draw_message();
        }
        let name = m
            .from
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let dir = m
            .from
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        self.notify(&format!("Undone: {name} is back in {dir}"), false);
    }

    fn set_cursor_visible(&mut self, visible: bool) {
        if visible != self.cursor_visible {
            self.cursor_visible = visible;
            if let Some(gl) = &self.gl {
                gl.window.set_cursor_visible(visible);
            }
        }
        self.cursor_hide_at = visible.then(|| Instant::now() + CURSOR_IDLE);
    }

    // ── input ────────────────────────────────────────────────────────────

    fn primary(&self) -> bool {
        if cfg!(target_os = "macos") {
            self.mods.super_key()
        } else {
            self.mods.control_key()
        }
    }

    fn on_key(&mut self, el: &ActiveEventLoop, event: KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        self.handle_key(el, code, event.repeat);
        self.save_state();
    }

    fn handle_key(&mut self, el: &ActiveEventLoop, code: KeyCode, repeat: bool) {
        let repeatable = matches!(
            code,
            KeyCode::ArrowLeft
                | KeyCode::ArrowRight
                | KeyCode::ArrowUp
                | KeyCode::ArrowDown
                | KeyCode::Equal
                | KeyCode::Minus
                | KeyCode::NumpadAdd
                | KeyCode::NumpadSubtract
        );
        if repeat && !repeatable {
            return;
        }

        if self.primary() {
            match code {
                KeyCode::KeyZ => self.undo_move(),
                KeyCode::ArrowLeft => self.go_to_start(),
                KeyCode::Backspace | KeyCode::Delete => self.trash_current(),
                KeyCode::KeyQ | KeyCode::KeyW => el.exit(),
                KeyCode::KeyF => self.toggle_fullscreen(),
                _ => {}
            }
            return;
        }
        if !self.mods.is_empty() && !self.mods.shift_key() {
            return;
        }

        // Keys that work the same in both modes.
        match code {
            KeyCode::Space => return self.toggle_autoplay(),
            KeyCode::ArrowRight => return self.command("playlist-next", &[]),
            KeyCode::ArrowLeft => return self.command("playlist-prev", &[]),
            KeyCode::Home => return self.go_to_start(),
            _ => {}
        }

        if self.moving {
            let root = &self.settings.menu;
            let choice = match code {
                KeyCode::Escape => return self.leave_move_mode(),
                KeyCode::ArrowUp => {
                    self.menu.step(root, -1);
                    Choice::Nothing
                }
                KeyCode::ArrowDown => {
                    self.menu.step(root, 1);
                    Choice::Nothing
                }
                KeyCode::Backspace => {
                    self.menu.back();
                    Choice::Nothing
                }
                KeyCode::Enter | KeyCode::NumpadEnter => self.menu.choose_highlighted(root),
                _ => {
                    if let Some(n) = keys::digit(code) {
                        self.menu.choose_number(root, n)
                    } else if let Some(c) = keys::key_char(code) {
                        self.menu.choose_key(root, c)
                    } else {
                        return;
                    }
                }
            };
            return self.apply_choice(choice);
        }

        match code {
            KeyCode::KeyM => self.enter_move_mode(),
            KeyCode::KeyD | KeyCode::Delete => self.trash_current(),
            KeyCode::KeyS => self.toggle_shuffle(),
            KeyCode::KeyF => self.toggle_fullscreen(),
            KeyCode::KeyI => {
                self.show_info = !self.show_info;
                self.draw_info();
            }
            KeyCode::KeyQ => el.exit(),
            KeyCode::Escape if self.fullscreen => self.toggle_fullscreen(),
            KeyCode::Equal | KeyCode::NumpadAdd => self.change_duration(1.0),
            KeyCode::Minus | KeyCode::NumpadSubtract => self.change_duration(-1.0),
            _ => {}
        }
    }

    fn on_pointer_moved(&mut self, pos: PhysicalPosition<f64>) {
        self.pointer = pos;
        self.set_cursor_visible(true);
        if !self.moving {
            return;
        }
        let hovered = self
            .layout
            .as_ref()
            .and_then(|l| l.hit(pos.x, pos.y))
            .map(|r| (r.depth, r.index));
        if let Some((depth, index)) = hovered
            && depth == self.menu.open.len()
            && index != self.menu.cursor
        {
            self.menu.cursor = index;
            self.draw_menu();
        }
    }

    fn on_click(&mut self) {
        if !self.moving {
            return;
        }
        let hit = self
            .layout
            .as_ref()
            .and_then(|l| l.hit(self.pointer.x, self.pointer.y))
            .map(|r| (r.depth, r.index));
        if let Some((depth, index)) = hit {
            let choice = self.menu.choose_at(&self.settings.menu, depth, index);
            self.apply_choice(choice);
        }
    }

    fn drain_mpv_events(&mut self, el: &ActiveEventLoop) {
        let Some(mpv) = self.mpv else { return };
        let mut file_changed = false;
        while let Some(ev) = mpv.wait_event(0.0) {
            match ev {
                Ok(Event::FileLoaded) => file_changed = true,
                Ok(Event::Shutdown) => el.exit(),
                _ => {}
            }
        }
        if file_changed {
            if let Some(s) = &self.script {
                eprintln!(
                    "selftest: file loaded {} ms after start",
                    s.started.elapsed().as_millis()
                );
            }
            let name = mpv.get_property::<String>("filename").unwrap_or_default();
            if let Some(gl) = &self.gl {
                gl.window.set_title(&format!("{name} — Slider"));
            }
            self.draw_info();
            self.save_state();
        }
    }
}

impl App {
    fn run_script(&mut self, el: &ActiveEventLoop, now: Instant) {
        let Some(step) = self.script.as_mut().and_then(|s| s.due(now)) else {
            return;
        };
        match step {
            Step::Key(code) => self.handle_key(el, code, false),
            Step::PrimaryKey(code) => {
                let held = std::mem::replace(
                    &mut self.mods,
                    if cfg!(target_os = "macos") {
                        ModifiersState::SUPER
                    } else {
                        ModifiersState::CONTROL
                    },
                );
                self.handle_key(el, code, false);
                self.mods = held;
            }
            Step::Move(x, y) => self.on_pointer_moved(PhysicalPosition::new(x, y)),
            Step::Click(x, y) => {
                self.on_pointer_moved(PhysicalPosition::new(x, y));
                self.on_click();
            }
            Step::Snap(name) => {
                self.snap = Some(name);
                if let Some(gl) = &self.gl {
                    gl.window.request_redraw();
                }
            }
            Step::Quit => el.exit(),
            Step::Wait(_) => {}
        }
    }
}

fn fmt_secs(s: f64) -> String {
    if s.fract() == 0.0 {
        format!("{s:.0}")
    } else {
        format!("{s:.1}")
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gl.is_some() {
            return;
        }
        if let Err(e) = self.start(el) {
            eprintln!("slider: can't start: {e}");
            el.exit();
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Mpv => self.drain_mpv_events(el),
            UserEvent::Redraw => {
                if let Some(gl) = &self.gl {
                    gl.window.request_redraw();
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.render_frame(),
            WindowEvent::Resized(size) => {
                if let (Some(gl), Some(w), Some(h)) = (
                    &self.gl,
                    NonZeroU32::new(size.width),
                    NonZeroU32::new(size.height),
                ) {
                    gl.surface.resize(&gl.context, w, h);
                    gl.window.request_redraw();
                }
                self.redraw_overlays();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.redraw_overlays(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.on_key(el, event),
            WindowEvent::CursorMoved { position, .. } => self.on_pointer_moved(position),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.on_click(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        self.run_script(el, now);
        if self.toast.as_ref().is_some_and(|t| t.until <= now) {
            self.toast = None;
            self.draw_toast();
        }
        if self.cursor_hide_at.is_some_and(|t| t <= now) {
            if self.moving {
                self.cursor_hide_at = None;
            } else {
                self.set_cursor_visible(false);
            }
        }
        let next = [
            self.toast.as_ref().map(|t| t.until),
            self.cursor_hide_at,
            self.script.as_ref().map(|s| s.next_at),
        ]
        .into_iter()
        .flatten()
        .min();
        el.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.save_state();
        // The render context must go while its GL context is still current.
        self.render = None;
        if let Some(mpv) = self.mpv {
            let _ = mpv.command("stop", &[]);
        }
    }
}
