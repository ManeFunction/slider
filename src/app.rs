//! The window, the libmpv player inside it, and all input handling.

use std::collections::{HashMap, HashSet};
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
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey};
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{Fullscreen, Window, WindowId};

use crate::backdrop::Backdrop;
use crate::collage;
use crate::config::{self, RawNode};
use crate::editor::Editor;
use crate::files::{self, Dialog, Moved};
use crate::heif::{self, HeifProtocol};
use crate::hints::{self, Placed, Press};
use crate::keys;
use crate::library::Library;
use crate::measure;
use crate::menu::{self, Choice, Layout, MenuNode, MoveMenu, Rect};
#[cfg(target_os = "macos")]
use crate::menubar::MenuBar;
use crate::menubar::MenuCommand;
use crate::mosaic::{Direction, Screen};
use crate::overlay::{self, Caret, Labels};
use crate::painter::Painter;
use crate::preview::{self, Preview};
use crate::selftest::{Script, Step};
use crate::sources::{self, Hit, Panel, PanelLayout, Row, Source};
use crate::state::{self, State};

/// Everything the app starts with, gathered by `main`.
pub struct Settings {
    pub library: Library,
    /// The folders that play, as edited in the sources panel.
    pub sources: Vec<Source>,
    /// False when the folders came from the command line: then they are not
    /// saved, and `kept_sources` (the saved list) is written back as it was.
    pub save_sources: bool,
    pub kept_sources: Option<Vec<Source>>,
    /// Folders left out of every scan: the move targets while
    /// `exclude_targets` is on, else none.
    pub skip: HashSet<PathBuf>,
    pub move_targets: HashSet<PathBuf>,
    pub exclude_targets: bool,
    pub menu: Vec<MenuNode>,
    /// The menu as saved in the state; `None` while it comes from the config.
    pub moves: Option<Vec<RawNode>>,
    pub photo_duration: f64,
    pub shuffle: bool,
    pub autoplay: bool,
    pub fullscreen: bool,
    pub show_info: bool,
    pub show_counter: bool,
    pub show_path: bool,
    /// The preview scrolls down, not across.
    pub preview_down: bool,
    pub font: String,
    /// Where the session is saved.
    pub state_path: PathBuf,
    /// The file (and its place) to start from.
    pub resume: (Option<PathBuf>, Option<usize>),
    /// Problems found at startup, shown once the window is up.
    pub notices: Vec<String>,
}

#[derive(Debug)]
pub enum UserEvent {
    /// mpv has events queued.
    Mpv,
    /// mpv has a new frame to draw.
    Redraw,
    /// A file dialog closed (with no paths when cancelled).
    Picked(Dialog, std::io::Result<Vec<PathBuf>>),
    /// A part of the collage with this number is ready.
    Collage(u64, collage::Part),
    /// Files of the preview with this number were read.
    Preview(u64, preview::Part),
    /// An entry was picked in the menu bar.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Menu(MenuCommand),
}

const OVERLAY_MENU: &str = "1";
const OVERLAY_INFO: &str = "2";
const OVERLAY_TOAST: &str = "3";
const OVERLAY_MESSAGE: &str = "4";
const OVERLAY_PANEL: &str = "5";
const OVERLAY_COUNTER: &str = "6";
const OVERLAY_PATH: &str = "7";
/// These two are only on the backdrop's player.
const OVERLAY_PREVIEW: &str = "8";
const OVERLAY_PHOTO: &str = "9";

const TOAST_TIME: Duration = Duration::from_millis(1800);
const ERROR_TIME: Duration = Duration::from_secs(6);
const CURSOR_IDLE: Duration = Duration::from_secs(2);
const CARET_BLINK: Duration = Duration::from_millis(530);
/// The longest wait between two frames while the preview moves.
const PREVIEW_FRAME: Duration = Duration::from_millis(8);

/// How far one step of a mouse wheel scrolls the preview, in points.
const WHEEL_STEP: f64 = 100.0;

struct Gl {
    window: Window,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

/// The blinking caret of the name field.
struct Blink {
    on: bool,
    next_at: Instant,
}

/// The line above the preview, as it is on screen.
struct PreviewHeader {
    area: Rect,
    hints: Vec<Placed>,
    /// What it and the label of the highlighted photo say.
    texts: (String, Option<String>),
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
    /// The move folder editor is open (never together with the menu).
    editing: bool,
    editor: Editor,
    /// Covers the slideshow while folders are edited; made on first use.
    backdrop: Option<Backdrop>,
    /// The slideshow is paused behind the backdrop or the preview.
    waiting: bool,
    /// All photos of a folder, opened from the folders panel and shown in its
    /// place. The backdrop's player draws the text over them.
    preview: Option<Preview>,
    preview_header: Option<PreviewHeader>,
    /// The number of the last preview, for telling late answers.
    previews: u64,
    /// Draws the preview; made on first use.
    painter: Option<Painter>,
    /// Set while a name is typed; `None` makes the next draw start it anew.
    blink: Option<Blink>,
    /// Where the menu or the editor is on screen.
    layout: Option<Layout>,
    panel_open: bool,
    panel: Panel,
    panel_layout: Option<PanelLayout>,
    /// The sources changed: read them again before the next wait.
    sources_dirty: bool,
    /// Folders dropped onto the window, added before the next wait.
    dropped: Vec<PathBuf>,
    /// A file dialog is open.
    picking: bool,
    /// Pixel scrolling (trackpads) left over from the last wheel event.
    wheel: f64,
    /// Files that were moved together are undone together.
    undo: Vec<Vec<Moved>>,
    /// Moves taken back; a new move drops them.
    redo: Vec<Vec<Moved>>,
    toast: Option<Toast>,
    show_info: bool,
    show_counter: bool,
    show_path: bool,
    shuffled: bool,
    paused: bool,
    duration: f64,
    fullscreen: bool,
    mods: ModifiersState,
    pointer: PhysicalPosition<f64>,
    /// The button of a panel that shows as being under the pointer.
    hover: Option<Press>,
    cursor_hide_at: Option<Instant>,
    cursor_visible: bool,
    empty: bool,
    display: Option<Display>,
    script: Option<Script>,
    snap: Option<String>,
    #[cfg(target_os = "macos")]
    menu_bar: Option<MenuBar>,
}

impl App {
    pub fn new(settings: Settings, proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            shuffled: settings.shuffle,
            paused: !settings.autoplay,
            duration: settings.photo_duration,
            fullscreen: settings.fullscreen,
            show_info: settings.show_info,
            show_counter: settings.show_counter,
            show_path: settings.show_path,
            settings,
            proxy,
            gl: None,
            mpv: None,
            render: None,
            heif: None,
            moving: false,
            menu: MoveMenu::default(),
            editing: false,
            editor: Editor::default(),
            backdrop: None,
            waiting: false,
            preview: None,
            preview_header: None,
            previews: 0,
            painter: None,
            blink: None,
            layout: None,
            panel_open: false,
            panel: Panel::default(),
            panel_layout: None,
            sources_dirty: false,
            dropped: Vec::new(),
            picking: false,
            wheel: 0.0,
            undo: Vec::new(),
            redo: Vec::new(),
            toast: None,
            pointer: PhysicalPosition::new(0.0, 0.0),
            hover: None,
            cursor_hide_at: None,
            cursor_visible: true,
            mods: ModifiersState::empty(),
            empty: false,
            display: None,
            script: Script::from_env(),
            snap: None,
            #[cfg(target_os = "macos")]
            menu_bar: None,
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
                // Keep drawing while idle, so the OSD (the sources panel, the
                // "no folders" hint) shows before anything plays.
                ("force-window", "yes"),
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
        self.render = Some(self.render_context(mpv, display)?);
        self.mpv = Some(mpv);
        Ok(mpv)
    }

    /// Lets `mpv` draw into the window.
    fn render_context(
        &self,
        mpv: &'static Mpv,
        display: Display,
    ) -> Result<RenderContext<'static>, libmpv2::Error> {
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
        Ok(render)
    }

    /// Starts the player that shows the collages.
    fn start_backdrop(&self) -> Result<Backdrop, Box<dyn Error>> {
        let display = self.display.clone().ok_or("no display")?;
        let font = self.settings.font.clone();
        let mut mpv = Mpv::with_initializer(|init| {
            for (k, v) in [
                ("vo", "libmpv"),
                ("config", "no"),
                ("load-scripts", "no"),
                ("osc", "no"),
                ("ytdl", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("terminal", "no"),
                ("idle", "yes"),
                ("force-window", "yes"),
                ("osd-level", "0"),
                ("image-display-duration", "inf"),
                // See-through where nothing is drawn: the preview is behind.
                ("background", "color"),
                ("background-color", "#00000000"),
            ] {
                init.set_option(k, v)?;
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
        // Leaked for the same reason as the main player.
        let mpv: &'static Mpv = Box::leak(Box::new(mpv));
        Backdrop::new(mpv, self.render_context(mpv, display)?)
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
            exclude_move_targets: Some(self.settings.exclude_targets),
            photo_duration: Some(self.duration),
            fullscreen: Some(self.fullscreen),
            show_info: Some(self.show_info),
            show_counter: Some(self.show_counter),
            show_path: Some(self.show_path),
            preview_scrolls_down: Some(self.settings.preview_down),
            last_file: current,
            last_index,
            sources: if self.settings.save_sources {
                Some(self.settings.sources.clone())
            } else {
                self.settings.kept_sources.clone()
            },
            moves: self.settings.moves.clone(),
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
        if let Some(mpv) = self.mpv {
            self.overlay_on(mpv, id, ass);
        }
        // The rest is about the file on screen, which the backdrop covers.
        if let Some(b) = &self.backdrop
            && matches!(id, OVERLAY_MENU | OVERLAY_PANEL | OVERLAY_TOAST)
        {
            self.overlay_on(b.mpv, id, ass);
        }
    }

    fn overlay_on(&self, mpv: &Mpv, id: &str, ass: Option<&str>) {
        let (w, h) = self.size();
        let (w, h) = ((w as i64).to_string(), (h as i64).to_string());
        let _ = match ass {
            Some(data) => mpv.command("osd-overlay", &[id, "ass-events", data, &w, &h]),
            None => mpv.command("osd-overlay", &[id, "none", ""]),
        };
    }

    fn draw_menu(&mut self) {
        let caret = match &self.editor.field {
            Some(f) => {
                let blink = self.blink.get_or_insert_with(|| Blink {
                    on: true,
                    next_at: Instant::now() + CARET_BLINK,
                });
                Some(Caret {
                    at: f.caret_column(),
                    on: blink.on,
                })
            }
            None => {
                self.blink = None;
                None
            }
        };
        let root = &self.settings.menu;
        let (nav, header) = if self.editing {
            (&self.editor.nav, self.editor.header(root))
        } else if self.moving {
            (&self.menu, vec![menu::header()])
        } else {
            self.layout = None;
            self.overlay(OVERLAY_MENU, None);
            return;
        };
        let labels = self.labels();
        let measure = |text: &str, fs: f64| labels.text_width(text, fs);
        let layout = nav.layout(root, self.font_size(), &header, &measure);
        let hover = hints::hit(&layout.hints, self.pointer.x, self.pointer.y);
        let ass = overlay::menu(nav, root, &layout, &header, caret, hover);
        self.hover = hover;
        self.layout = Some(layout);
        self.overlay(OVERLAY_MENU, Some(&ass));
    }

    fn draw_toast(&self) {
        match &self.toast {
            Some(t) => {
                let ass = self.labels().toast(&t.text, t.error);
                self.overlay(OVERLAY_TOAST, Some(&ass));
            }
            None => self.overlay(OVERLAY_TOAST, None),
        }
    }

    /// The info line, the counter and the path, which follow the file on screen.
    fn draw_status(&self) {
        self.draw_info();
        self.draw_corner();
    }

    /// The file on screen, counted from 1, and the number of files.
    fn position(&self, mpv: &Mpv) -> (i64, i64) {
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
        (pos + 1, count)
    }

    fn labels(&self) -> Labels<impl Fn(&str) -> Option<f64> + use<>> {
        let (mpv, size) = (self.mpv, self.size());
        Labels {
            size,
            font_size: self.font_size(),
            left_edge: move |ass: &str| measure::left_edge(mpv?, ass, size),
        }
    }

    /// The bottom-right corner: the counter, and the file's path under it.
    fn draw_corner(&self) {
        let mpv = self.mpv.filter(|_| !self.empty);
        let labels = self.labels();
        let width = labels.size.0;
        let path = mpv
            .filter(|_| self.show_path)
            .and_then(|m| m.get_property::<String>("path").ok())
            .map(|p| {
                let mut room = width - labels.font_size * 2.0;
                if let Some(info) = self.info_line() {
                    room -= labels.info_width(&info) + labels.font_size;
                }
                let path = heif::path_of(&p).display().to_string();
                labels.corner(&path, 0, room)
            });
        let row = usize::from(path.is_some());
        let counter = mpv.filter(|_| self.show_counter).map(|m| {
            let (pos, count) = self.position(m);
            labels.corner(&format!("{pos} / {count}"), row, width)
        });
        self.overlay(OVERLAY_PATH, path.as_deref());
        self.overlay(OVERLAY_COUNTER, counter.as_deref());
    }

    fn draw_info(&self) {
        let ass = self.info_line().map(|line| self.labels().info(&line));
        self.overlay(OVERLAY_INFO, ass.as_deref());
    }

    /// The text of the info line, when it shows.
    fn info_line(&self) -> Option<String> {
        let mpv = self.mpv.filter(|_| self.show_info)?;
        let (pos, count) = self.position(mpv);
        let name = mpv.get_property::<String>("filename").unwrap_or_default();
        let mode = if self.paused {
            "manual".to_string()
        } else {
            format!("auto {} s", fmt_secs(self.duration))
        };
        let shuffle = if self.shuffled { " · shuffle" } else { "" };
        Some(format!("{pos} / {count} · {name} · {mode}{shuffle}"))
    }

    fn draw_message(&self) {
        if self.empty {
            let (w, h) = self.size();
            let hint = if self.settings.sources.is_empty() {
                "No folders to play.\nPress O, then A to add one, or drop folders onto the window."
            } else {
                "No photos or videos in these folders.\nPress O to change them."
            };
            let ass = overlay::message(hint, w, h, self.font_size());
            self.overlay(OVERLAY_MESSAGE, Some(&ass));
        } else {
            self.overlay(OVERLAY_MESSAGE, None);
        }
    }

    fn draw_panel(&mut self) {
        if !self.panel_open {
            self.panel_layout = None;
            self.overlay(OVERLAY_PANEL, None);
            return;
        }
        let (fs, h) = (self.font_size(), self.size().1);
        // Bottom-left corner, above the info line and the path when they show.
        let mut bottom = h - fs;
        if self.show_info || self.show_path {
            bottom -= fs * 0.85 * 1.6 + fs * 0.3;
        }
        let labels = self.labels();
        let measure = |text: &str, fs: f64| labels.text_width(text, fs);
        let layout = self
            .panel
            .layout(&self.settings.sources, fs, bottom, &measure);
        self.hover = hints::hit(&layout.hints, self.pointer.x, self.pointer.y);
        let ass = overlay::sources_panel(
            &self.panel,
            &self.settings.sources,
            &layout,
            self.shuffled,
            self.settings.exclude_targets,
            self.hover,
        );
        self.panel_layout = Some(layout);
        self.overlay(OVERLAY_PANEL, Some(&ass));
    }

    /// The line above the preview and the label of the highlighted photo.
    fn draw_preview(&mut self) {
        let Some(mpv) = self.backdrop.as_ref().map(|b| b.mpv) else {
            return;
        };
        let Some(preview) = &self.preview else {
            if self.preview_header.take().is_some() {
                for id in [OVERLAY_PREVIEW, OVERLAY_PHOTO, OVERLAY_MESSAGE] {
                    self.overlay_on(mpv, id, None);
                }
            }
            return;
        };
        let texts = (preview.title(), preview.details());
        let (fs, (w, h)) = (self.font_size(), self.size());
        let labels = self.labels();
        let measure = |text: &str, fs: f64| labels.text_width(text, fs);
        let line = vec![
            hints::plain(format!("{}   Space select", texts.0)),
            hints::button("[D]elete", KeyCode::KeyD),
            if self.settings.preview_down {
                hints::button("Scroll [H]orizontally", KeyCode::KeyH)
            } else {
                hints::button("Scroll [V]ertically", KeyCode::KeyV)
            },
            hints::close_button(),
        ];
        let (pad, row_h) = (fs * 0.7, fs * 1.6);
        let lines = [line];
        let area = Rect {
            x: fs,
            y: fs,
            w: hints::box_width(&lines, pad, row_h, fs * 0.8, &measure),
            h: row_h,
        };
        let placed = hints::place(&lines, area, pad, fs * 0.8, &measure);
        self.hover = hints::hit(&placed, self.pointer.x, self.pointer.y);
        let header = overlay::preview_header(area, &placed, fs * 0.8, self.hover);
        let photo = texts.1.as_ref().map(|t| labels.corner(t, 0, w - fs * 2.0));
        let message = preview
            .is_empty()
            .then(|| overlay::message("No photos here", w, h, fs));
        self.overlay_on(mpv, OVERLAY_PREVIEW, Some(&header));
        self.overlay_on(mpv, OVERLAY_PHOTO, photo.as_deref());
        self.overlay_on(mpv, OVERLAY_MESSAGE, message.as_deref());
        self.preview_header = Some(PreviewHeader {
            area,
            hints: placed,
            texts,
        });
    }

    fn redraw_overlays(&mut self) {
        self.draw_menu();
        self.draw_panel();
        self.draw_preview();
        self.draw_toast();
        self.draw_status();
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
        let (w, h) = (size.width as i32, size.height as i32);
        // While the backdrop is on both players draw, the visible one last: a
        // player whose frames nobody takes gets stuck.
        let unit = self.font_size();
        let previewing = self.preview.is_some();
        let backdrop = self.backdrop.as_ref().filter(|b| b.is_on() || previewing);
        let drawn = match backdrop {
            Some(b)
                if let (Some(preview), Some(painter)) = (&mut self.preview, &mut self.painter) =>
            {
                let _ = render.render::<()>(0, w, h, true);
                let mut drawn = Ok(());
                painter.fill_layer((w, h), |framebuffer| {
                    drawn = b.render.render::<()>(framebuffer, w, h, false);
                });
                painter.frame((w, h), |p| preview.draw(p, unit, Instant::now()));
                drawn
            }
            Some(b) if b.covers() => {
                let _ = render.render::<()>(0, w, h, true);
                b.render.render::<()>(0, w, h, true)
            }
            Some(b) => {
                let _ = b.render.render::<()>(0, w, h, true);
                render.render::<()>(0, w, h, true)
            }
            None => render.render::<()>(0, w, h, true),
        };
        if drawn.is_ok() {
            if let (Some(name), Some(script), Some(display)) =
                (self.snap.take(), &self.script, &self.display)
            {
                script.snap(display, &name, w, h);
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
        self.draw_status();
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
        self.draw_status();
        self.draw_panel();
    }

    /// Takes move targets out of the slideshow, or lets them play again.
    fn toggle_exclude_targets(&mut self) {
        let on = !self.settings.exclude_targets;
        self.settings.exclude_targets = on;
        self.settings.skip = if on {
            self.settings.move_targets.clone()
        } else {
            HashSet::new()
        };
        self.panel
            .refresh(&self.settings.sources, &self.settings.skip);
        self.panel.clamp(&self.settings.sources);
        self.sources_dirty = true;
        self.notify(
            if on {
                "Move targets left out"
            } else {
                "Move targets play too"
            },
            false,
        );
        self.draw_panel();
    }

    fn change_duration(&mut self, delta: f64) {
        self.duration = (self.duration + delta).clamp(1.0, 3600.0).round();
        if let Some(mpv) = self.mpv {
            let _ = mpv.set_property("image-display-duration", self.duration);
        }
        self.notify(&format!("Photo time: {} s", fmt_secs(self.duration)), false);
        self.draw_status();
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
            self.notify("No move folders yet: press Shift+M to add some", true);
            return;
        }
        self.close_panel();
        self.end_preview();
        self.leave_move_mode();
        self.moving = true;
        self.menu.reset();
        self.set_cursor_visible(true);
        self.draw_menu();
    }

    /// Closes the move menu or its editor.
    fn leave_move_mode(&mut self) {
        self.moving = false;
        self.editing = false;
        self.editor.field = None;
        self.draw_menu();
    }

    fn toggle_counter(&mut self) {
        self.show_counter = !self.show_counter;
        self.draw_corner();
    }

    fn toggle_path(&mut self) {
        self.show_path = !self.show_path;
        self.draw_corner();
        self.draw_panel();
    }

    /// Whether what a menu bar entry shows is on screen.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn shows(&self, command: MenuCommand) -> bool {
        match command {
            MenuCommand::Folders => self.panel_open,
            MenuCommand::Move => self.moving,
            MenuCommand::MoveEditor => self.editing,
            MenuCommand::PhotoNumber => self.show_counter,
            MenuCommand::PhotoPath => self.show_path,
            MenuCommand::Fullscreen => self.fullscreen,
            MenuCommand::Undo | MenuCommand::Redo => false,
        }
    }

    /// Does what a menu bar entry says. A panel opens in place of the one that
    /// shows, or closes when it's the one that shows.
    fn menu_command(&mut self, command: MenuCommand) {
        let any_time = matches!(
            command,
            MenuCommand::PhotoNumber | MenuCommand::PhotoPath | MenuCommand::Fullscreen
        );
        if !any_time && self.editing {
            if self.editor.field.is_some() {
                return self.notify("Finish the name first", true);
            }
            if self.editor_blocked() {
                return;
            }
        }
        let close = self.shows(command);
        match command {
            MenuCommand::Folders if close => self.close_panel(),
            MenuCommand::Folders => self.open_panel(),
            MenuCommand::Move | MenuCommand::MoveEditor if close => self.leave_move_mode(),
            MenuCommand::Move => self.enter_move_mode(),
            MenuCommand::MoveEditor => self.open_editor(),
            MenuCommand::PhotoNumber => self.toggle_counter(),
            MenuCommand::PhotoPath => self.toggle_path(),
            MenuCommand::Fullscreen => self.toggle_fullscreen(),
            MenuCommand::Undo => self.undo(),
            MenuCommand::Redo => self.redo(),
        }
        self.save_state();
    }

    // ── move folder editor ───────────────────────────────────────────────

    /// Opens the editor, at the same place when the move menu is open.
    fn open_editor(&mut self) {
        let (open, cursor) = if self.moving {
            (self.menu.open.clone(), self.menu.cursor)
        } else {
            (Vec::new(), 0)
        };
        self.close_panel();
        self.end_preview();
        self.leave_move_mode();
        self.editor.start(open, cursor);
        self.editing = true;
        self.set_cursor_visible(true);
        self.need_backdrop();
        self.draw_menu();
    }

    /// Starts the player for the collages, unless it runs already.
    fn need_backdrop(&mut self) {
        if self.backdrop.is_some() {
            return;
        }
        match self.start_backdrop() {
            Ok(b) => self.backdrop = Some(b),
            Err(e) => self.notify(&format!("Can't show the folder's photos: {e}"), true),
        }
        self.draw_toast();
    }

    /// Whether something takes the place of the slideshow: the preview, or a
    /// collage in the editor and in the folders panel once it has folders.
    fn slideshow_waits(&self) -> bool {
        self.preview.is_some()
            || self.backdrop.is_some()
                && (self.editing || (self.panel_open && !self.settings.sources.is_empty()))
    }

    /// The folders whose photos the collage shows.
    fn collage_folders(&self) -> Vec<Source> {
        if self.editing {
            return self
                .editor
                .highlighted_folders(&self.settings.menu)
                .into_iter()
                .map(|path| Source {
                    path,
                    subfolders: false,
                })
                .collect();
        }
        let list = &self.settings.sources;
        match self.panel.row_at_cursor(list) {
            Row::Source(i) => vec![list[i].clone()],
            Row::Sub { source, sub } => vec![Source {
                path: self.panel.tree(&list[source]).0[sub].path.clone(),
                subfolders: true,
            }],
            // The switches are about all folders.
            Row::Shuffle | Row::Exclude => list.clone(),
        }
    }

    /// Keeps the collage in step with the highlighted folder and the window's
    /// size. The slideshow waits while it's covered.
    fn update_backdrop(&mut self) {
        let waits = self.slideshow_waits();
        if waits && self.preview.is_none() {
            let Some(size) = self.gl.as_ref().map(|g| g.window.inner_size()) else {
                return;
            };
            if size.width == 0 || size.height == 0 {
                return;
            }
            let request = collage::Request {
                folders: self.collage_folders(),
                skip: if self.editing {
                    HashSet::new()
                } else {
                    self.settings.skip.clone()
                },
                size: (size.width as usize, size.height as usize),
            };
            let proxy = self.proxy.clone();
            if let Some(b) = &mut self.backdrop {
                b.show(request, move |id, part| {
                    let _ = proxy.send_event(UserEvent::Collage(id, part));
                });
            }
        } else if let Some(b) = self.backdrop.as_mut().filter(|b| b.is_on()) {
            b.hide();
        }
        if waits == self.waiting {
            return;
        }
        self.waiting = waits;
        if let Some(mpv) = self.mpv {
            let _ = mpv.set_property("pause", self.paused || waits);
        }
        self.request_redraw();
    }

    fn show_collage(&mut self, id: u64, part: collage::Part) {
        let empty = matches!(part, collage::Part::Empty);
        let photo = matches!(part, collage::Part::Photo(..));
        let Some(backdrop) = &mut self.backdrop else {
            return;
        };
        if !backdrop.take(id, part) || photo {
            return;
        }
        let (w, h) = self.size();
        let ass = empty.then(|| overlay::message("No photos here yet", w, h, self.font_size()));
        if let Some(b) = &self.backdrop {
            self.overlay_on(b.mpv, OVERLAY_MESSAGE, ass.as_deref());
        }
        self.request_redraw();
    }

    // ── preview ──────────────────────────────────────────────────────────

    /// Opens the preview of the folder highlighted in the panel.
    fn open_preview(&mut self) {
        if self.settings.sources.is_empty() {
            return self.notify("No folders to preview yet", true);
        }
        self.start_preview(self.collage_folders());
    }

    fn start_preview(&mut self, folders: Vec<Source>) {
        self.need_backdrop();
        if self.backdrop.is_none() {
            return;
        }
        if self.painter.is_none() {
            match self.display.as_ref().map(Painter::new) {
                Some(Ok(p)) => self.painter = Some(p),
                Some(Err(e)) => return self.notify(&format!("Can't show the preview: {e}"), true),
                None => return,
            }
        }
        self.close_panel();
        self.end_preview();
        self.previews += 1;
        let (id, proxy) = (self.previews, self.proxy.clone());
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
        self.preview = Some(Preview::new(
            folders,
            self.settings.skip.clone(),
            self.preview_screen(),
            threads,
            move |part| {
                let _ = proxy.send_event(UserEvent::Preview(id, part));
            },
        ));
        self.set_cursor_visible(true);
        self.draw_preview();
    }

    fn end_preview(&mut self) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        if let Some(painter) = &self.painter {
            preview.close(painter);
        }
        self.draw_preview();
        self.request_redraw();
    }

    /// Goes back to the folders panel, to the same row.
    fn leave_preview(&mut self) {
        self.end_preview();
        self.show_panel();
    }

    fn preview_screen(&self) -> Screen {
        let ((w, h), fs) = (self.size(), self.font_size());
        Screen {
            w,
            h,
            top: (fs * 3.2).round(),
            bottom: (fs * 2.6).round(),
            direction: if self.settings.preview_down {
                Direction::Down
            } else {
                Direction::Across
            },
        }
    }

    fn update_preview(&mut self, now: Instant) {
        let screen = self.preview_screen();
        let Some(preview) = &mut self.preview else {
            return;
        };
        if !preview.step(screen, now) {
            return;
        }
        let texts = (preview.title(), preview.details());
        if self
            .preview_header
            .as_ref()
            .is_none_or(|h| h.texts != texts)
        {
            self.draw_preview();
        }
        self.request_redraw();
    }

    fn preview_key(&mut self, code: KeyCode) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        match code {
            KeyCode::Escape => {
                if !preview.clear_selection() {
                    self.leave_preview();
                }
            }
            KeyCode::KeyP | KeyCode::KeyO => self.leave_preview(),
            KeyCode::Space => preview.toggle(),
            KeyCode::ArrowLeft => preview.step_to(-1.0, 0.0),
            KeyCode::ArrowRight => preview.step_to(1.0, 0.0),
            KeyCode::ArrowUp => preview.step_to(0.0, -1.0),
            KeyCode::ArrowDown => preview.step_to(0.0, 1.0),
            KeyCode::PageUp => preview.step_page(-1.0),
            KeyCode::PageDown => preview.step_page(1.0),
            KeyCode::Home => preview.go_to_first(),
            KeyCode::End => preview.go_to_last(),
            KeyCode::KeyD | KeyCode::Delete => self.trash_previewed(),
            KeyCode::KeyV => self.turn_preview(true),
            KeyCode::KeyH => self.turn_preview(false),
            KeyCode::KeyF => self.toggle_fullscreen(),
            _ => {}
        }
    }

    /// Makes the preview scroll down or across.
    fn turn_preview(&mut self, down: bool) {
        if self.settings.preview_down == down {
            return;
        }
        self.settings.preview_down = down;
        let screen = self.preview_screen();
        if let Some(preview) = &mut self.preview {
            preview.step(screen, Instant::now());
            preview.reveal_cursor();
        }
        self.draw_preview();
    }

    /// Moves the photos selected in the preview to the Trash, or the
    /// highlighted one.
    fn trash_previewed(&mut self) {
        let files = self.preview.as_ref().map(Preview::picked);
        let files = files.unwrap_or_default();
        if files.is_empty() {
            return;
        }
        let (moved, errors) = self.take_away(files, true, files::trash);
        self.forget_previewed(&moved);
        if let Some((_, e)) = errors.first() {
            let n = errors.len();
            self.notify(
                &format!("Can't move {} to Trash: {e}", photos_text(n)),
                true,
            );
        } else {
            self.notify(&format!("Moved to Trash: {}", moved_text(&moved)), false);
        }
        if !moved.is_empty() {
            self.undo.push(moved);
            self.redo.clear();
        }
    }

    /// Takes moved files out of the preview.
    fn forget_previewed(&mut self, moved: &[Moved]) {
        if let Some(preview) = &mut self.preview {
            preview.remove(&moved.iter().map(|m| m.from.as_path()).collect());
        }
    }

    fn request_redraw(&self) {
        if let Some(gl) = &self.gl {
            gl.window.request_redraw();
        }
    }

    /// Changes wait while a dialog is open: its answer goes to the entry or
    /// the column it was opened for.
    fn editor_blocked(&mut self) -> bool {
        if self.picking {
            self.notify("Close the file dialog first", true);
        }
        self.picking
    }

    fn editor_key(&mut self, code: KeyCode) {
        if self.editor_blocked() {
            return;
        }
        let root = &mut self.settings.menu;
        match code {
            KeyCode::Escape => {
                if !self.editor.nav.back() {
                    return self.leave_move_mode();
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let delta = if code == KeyCode::ArrowUp { -1 } else { 1 };
                if !self.mods.shift_key() {
                    self.editor.nav.step(root, delta);
                } else if self.editor.shift(root, delta) {
                    return self.menu_edited();
                }
            }
            KeyCode::ArrowRight => {
                self.editor.open_highlighted(root);
            }
            KeyCode::ArrowLeft => {
                self.editor.nav.back();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if !self.editor.open_highlighted(root) {
                    self.editor.start_rename(root);
                }
            }
            KeyCode::KeyR => self.editor.start_rename(root),
            KeyCode::KeyC => self.editor.start_category(),
            KeyCode::KeyA => return self.ask(Dialog::Targets),
            KeyCode::KeyP => {
                if self.editor.on_folder(root) {
                    return self.ask(Dialog::TargetPath);
                }
                return self.notify("Only folders have a path", true);
            }
            KeyCode::Backspace | KeyCode::Delete => {
                if let Some(name) = self.editor.remove(root) {
                    self.menu_edited();
                    self.notify(
                        &format!("Removed from the menu: {name} (the files stay)"),
                        false,
                    );
                }
                return;
            }
            KeyCode::KeyI => return self.ask(Dialog::Import),
            KeyCode::KeyE => {
                if root.is_empty() {
                    return self.notify("Nothing to export yet", true);
                }
                return self.ask(Dialog::Export);
            }
            _ => return,
        }
        self.draw_menu();
    }

    /// A key while a name is typed; `text` is what the key types.
    fn field_key(&mut self, code: KeyCode, text: Option<&str>, repeat: bool) {
        let Some(field) = &mut self.editor.field else {
            return;
        };
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter if !repeat => {
                match self.editor.commit(&mut self.settings.menu) {
                    Ok(true) => return self.menu_edited(),
                    Ok(false) => {}
                    Err(e) => self.notify(&e, true),
                }
            }
            KeyCode::Escape => self.editor.field = None,
            KeyCode::Backspace => field.backspace(),
            KeyCode::Delete => field.delete(),
            KeyCode::ArrowLeft => field.left(),
            KeyCode::ArrowRight => field.right(),
            KeyCode::Home | KeyCode::ArrowUp => field.home(),
            KeyCode::End | KeyCode::ArrowDown => field.end(),
            _ => field.insert(text.unwrap_or_default()),
        }
        // The caret stays solid while keys are pressed.
        self.blink = None;
        self.draw_menu();
    }

    /// Takes back the last change to the menu in its editor, else the last move.
    fn undo(&mut self) {
        if self.editing {
            self.undo_edit();
        } else {
            self.undo_move();
        }
    }

    fn redo(&mut self) {
        if self.editing {
            self.redo_edit();
        } else {
            self.redo_move();
        }
    }

    fn redo_edit(&mut self) {
        if self.editor_blocked() {
            return;
        }
        if self.editor.redo(&mut self.settings.menu) {
            self.menu_edited();
            self.notify("Redone", false);
        } else {
            self.notify("No menu changes to redo", false);
        }
    }

    fn undo_edit(&mut self) {
        if self.editor_blocked() {
            return;
        }
        if self.editor.undo(&mut self.settings.menu) {
            self.menu_edited();
            self.notify("Undone", false);
        } else {
            self.notify("No menu changes to undo", false);
        }
    }

    /// Adds folders to the column open in the editor.
    fn add_targets(&mut self, paths: Vec<PathBuf>) {
        let dirs: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir()).collect();
        if dirs.is_empty() {
            return self.notify("Only folders can be added", true);
        }
        match self.editor.add(&mut self.settings.menu, &dirs) {
            0 => self.notify("Already in this menu", false),
            n => {
                self.menu_edited();
                self.notify(&added_text(n), false);
            }
        }
    }

    fn import_targets(&mut self, path: &Path) {
        match config::import_menu(path) {
            Ok(new) => {
                self.editor.replace(&mut self.settings.menu, new);
                self.menu_edited();
                self.notify(
                    "Move folders imported · Cmd/Ctrl+Z brings the old ones back",
                    false,
                );
            }
            Err(e) => self.notify(&format!("Can't import: {e}"), true),
        }
    }

    fn export_targets(&mut self, path: &Path) {
        match config::export_menu(path, &self.settings.menu) {
            Ok(()) => self.notify(
                &format!("Exported to {}", sources::display_path(path)),
                false,
            ),
            Err(e) => self.notify(&format!("Can't export: {e}"), true),
        }
    }

    /// Saves the changed menu and brings what depends on it up to date.
    fn menu_edited(&mut self) {
        self.settings.moves = Some(config::to_raw(&self.settings.menu));
        // Its remembered places may not exist any more.
        self.menu = MoveMenu::default();
        let mut targets = Vec::new();
        config::move_targets(&self.settings.menu, &mut targets);
        let targets: HashSet<PathBuf> = targets.into_iter().collect();
        if targets != self.settings.move_targets {
            if self.settings.exclude_targets {
                self.settings.skip = targets.clone();
                self.sources_dirty = true;
            }
            self.settings.move_targets = targets;
        }
        self.save_state();
        self.draw_menu();
    }

    // ── sources ──────────────────────────────────────────────────────────

    fn open_panel(&mut self) {
        self.end_preview();
        self.show_panel();
        if !self.settings.save_sources {
            self.notify(
                "Folders from the command line: changes last for this run only",
                false,
            );
        }
    }

    fn show_panel(&mut self) {
        self.leave_move_mode();
        self.panel_open = true;
        self.panel
            .refresh(&self.settings.sources, &self.settings.skip);
        self.panel.clamp(&self.settings.sources);
        self.panel.reveal();
        self.set_cursor_visible(true);
        self.need_backdrop();
        self.draw_panel();
    }

    fn close_panel(&mut self) {
        if self.panel_open {
            self.panel_open = false;
            self.draw_panel();
        }
    }

    /// Takes the subfolders of source `i` in (unfolded) or leaves them out.
    fn set_subfolders(&mut self, i: usize, on: bool) {
        let Some(s) = self.settings.sources.get(i) else {
            return;
        };
        if s.subfolders == on || (on && !self.panel.has_subfolders(s)) {
            return;
        }
        self.settings.sources[i].subfolders = on;
        self.panel
            .refresh(&self.settings.sources, &self.settings.skip);
        self.panel.select_source(&self.settings.sources, i);
        self.sources_dirty = true;
        self.draw_panel();
    }

    /// Enter on a row: fold or unfold a source, or switch shuffle.
    fn activate_row(&mut self) {
        match self.panel.row_at_cursor(&self.settings.sources) {
            Row::Source(i) => self.set_subfolders(i, !self.settings.sources[i].subfolders),
            Row::Sub { source, .. } => self.set_subfolders(source, false),
            Row::Shuffle => self.toggle_shuffle(),
            Row::Exclude => self.toggle_exclude_targets(),
        }
    }

    fn remove_at_cursor(&mut self) {
        let Row::Source(i) = self.panel.row_at_cursor(&self.settings.sources) else {
            return;
        };
        let gone = self.settings.sources.remove(i);
        self.panel
            .refresh(&self.settings.sources, &self.settings.skip);
        self.panel.clamp(&self.settings.sources);
        self.panel.reveal();
        self.sources_dirty = true;
        self.draw_panel();
        self.notify(
            &format!(
                "Removed from the list: {} (its files stay)",
                sources::display_path(&gone.path)
            ),
            false,
        );
    }

    /// Opens a system file dialog; the answer comes back as `UserEvent::Picked`.
    fn ask(&mut self, dialog: Dialog) {
        if self.picking {
            return;
        }
        self.picking = true;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(UserEvent::Picked(dialog, files::ask(dialog)));
        });
    }

    /// Takes the answer of a file dialog.
    fn picked(&mut self, dialog: Dialog, paths: Vec<PathBuf>) {
        let Some(first) = paths.first().cloned() else {
            return;
        };
        match dialog {
            Dialog::Sources => self.add_folders(paths),
            Dialog::Targets => self.add_targets(paths),
            Dialog::TargetPath => {
                if self.editor.set_path(&mut self.settings.menu, first) {
                    self.menu_edited();
                }
            }
            Dialog::Import => self.import_targets(&first),
            Dialog::Export => self.export_targets(&first),
        }
    }

    /// Adds folders to the sources and shows them in the panel.
    fn add_folders(&mut self, paths: Vec<PathBuf>) {
        let dirs: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir()).collect();
        if dirs.is_empty() {
            self.notify("Only folders can be added", true);
            return;
        }
        let (added, first) = sources::add(&mut self.settings.sources, &dirs);
        if !self.panel_open {
            self.open_panel();
        } else {
            self.panel
                .refresh(&self.settings.sources, &self.settings.skip);
        }
        if let Some(i) = first {
            self.panel.select_source(&self.settings.sources, i);
        }
        self.draw_panel();
        if added > 0 {
            self.sources_dirty = true;
            self.notify(&added_text(added), false);
        } else {
            self.notify("Already in the list", false);
        }
    }

    /// Reads the sources again and rebuilds the playlist, keeping the file on
    /// screen when it still belongs to the slideshow.
    fn reload_library(&mut self) {
        let mut errors = Vec::new();
        self.settings.library =
            Library::scan(&self.settings.sources, &self.settings.skip, &mut errors);
        for e in &errors {
            eprintln!("slider: {e}");
        }
        if let Some(first) = errors.first() {
            self.notify(&format!("Can't read {first}"), true);
        }
        let current = self
            .mpv
            .and_then(|m| m.get_property::<String>("path").ok())
            .map(|p| heif::path_of(&p));
        let library = &self.settings.library;
        if library.is_empty() {
            self.command("stop", &[]);
            self.empty = true;
            if let Some(gl) = &self.gl {
                gl.window.set_title("Slider");
            }
        } else if let Some(i) = current.as_ref().and_then(|c| library.position(c)) {
            let order = library.order(i, self.shuffled);
            self.command("playlist-clear", &[]);
            let _ = self.append_files(&order[1..]);
        } else {
            let start = library.start(None, None, self.shuffled);
            let order = library.order(start, self.shuffled);
            if let Err(e) = self.load_files(&order, "replace") {
                self.notify(&format!("Can't play: {e}"), true);
            }
            self.empty = false;
        }
        self.draw_message();
        self.draw_status();
        self.save_state();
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
                self.undo.push(vec![Moved {
                    from,
                    to,
                    index,
                    place,
                    trashed: true,
                }]);
                self.redo.clear();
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
                self.undo.push(vec![Moved {
                    from,
                    to,
                    index,
                    place,
                    trashed: false,
                }]);
                self.redo.clear();
                self.command("playlist-remove", &["current"]);
                self.notify(&format!("→ {}", trail.join(" › ")), false);
            }
            Err(e) => self.notify(&format!("Can't move: {e}"), true),
        }
    }

    /// Moves files away with `act` and takes them out of the slideshow, which
    /// goes on to the next one if it was at one of them. Returns what was
    /// moved, in the order of moving, and the files that were not.
    fn take_away(
        &mut self,
        files: Vec<PathBuf>,
        trashed: bool,
        act: impl Fn(&Path) -> std::io::Result<PathBuf>,
    ) -> (Vec<Moved>, Vec<(PathBuf, std::io::Error)>) {
        let indices = self.playlist_indices(&files);
        let count = self.playlist_count();
        let mut files: Vec<(Option<i64>, PathBuf)> = files
            .into_iter()
            .map(|f| (indices.get(&f).copied(), f))
            .collect();
        // From the end, so the numbers of the others stay as they are.
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        let (mut moved, mut errors) = (Vec::new(), Vec::new());
        for (index, from) in files {
            match act(&from) {
                Ok(to) => {
                    let library = &mut self.settings.library;
                    let place = library.remove(&from).unwrap_or(library.len());
                    if let Some(i) = index {
                        self.command("playlist-remove", &[&i.to_string()]);
                    }
                    moved.push(Moved {
                        from,
                        to,
                        index: index.unwrap_or(count),
                        place,
                        trashed,
                    });
                }
                Err(e) => errors.push((from, e)),
            }
        }
        if self.settings.library.is_empty() && !self.empty {
            self.empty = true;
            self.draw_message();
        }
        // The counter changes even when the file on screen stays.
        self.draw_status();
        (moved, errors)
    }

    fn undo_move(&mut self) {
        let Some(group) = self.undo.pop() else {
            self.notify("Nothing to undo", false);
            return;
        };
        let (mut back, mut stuck) = (Vec::new(), Vec::new());
        let mut error = None;
        // The last one first, so each finds the place it had.
        for m in group.into_iter().rev() {
            if let Err(e) = files::move_back(&m) {
                error = error.or(Some(e));
                stuck.push(m);
                continue;
            }
            self.settings.library.insert(m.place, m.from.clone());
            let index = m.index.clamp(0, self.playlist_count()).to_string();
            self.command("loadfile", &[&heif::url(&m.from), "insert-at", &index]);
            back.push((m, index));
        }
        if !stuck.is_empty() {
            stuck.reverse();
            self.undo.push(stuck);
        }
        // The preview hides the slideshow, so that stays where it is.
        if let Some((_, index)) = back.first()
            && (self.preview.is_none() || self.empty)
        {
            self.command("playlist-play-index", &[index]);
        }
        if self.empty && !back.is_empty() {
            self.empty = false;
            self.draw_message();
        }
        self.draw_status();
        let back: Vec<Moved> = back.into_iter().map(|b| b.0).rev().collect();
        if let Some(preview) = &mut self.preview {
            let paths = back.iter().map(|m| m.from.as_path()).collect();
            if !preview.restore(&paths) {
                let folders = preview.folders().to_vec();
                self.start_preview(folders);
            }
        }
        if let Some(e) = error {
            self.notify(&format!("Can't undo: {e}"), true);
        } else if let [m] = &back[..] {
            let dir = m.from.parent().map(file_name).unwrap_or_default();
            let text = format!("Undone: {} is back in {dir}", file_name(&m.from));
            self.notify(&text, false);
        } else {
            self.notify(&format!("Undone: {} are back", moved_text(&back)), false);
        }
        if !back.is_empty() {
            self.redo.push(back);
        }
    }

    /// Moves the files of the last undone move again, also when another one is
    /// on screen by now.
    fn redo_move(&mut self) {
        // Never take away a file that a collage covers.
        if self.slideshow_waits() && self.preview.is_none() {
            return self.notify("Close the folders panel first", true);
        }
        let Some(group) = self.redo.pop() else {
            return self.notify("Nothing to redo", false);
        };
        // Files that were moved together went to the same folder.
        let like = group[0].clone();
        let files = group.iter().map(|m| m.from.clone()).collect();
        let (moved, errors) = self.take_away(files, like.trashed, |file| {
            files::move_again(&Moved {
                from: file.to_path_buf(),
                ..like.clone()
            })
        });
        self.forget_previewed(&moved);
        if let Some((_, e)) = errors.first() {
            self.notify(&format!("Can't redo: {e}"), true);
            let failed = |m: &Moved| errors.iter().any(|(from, _)| *from == m.from);
            self.redo.push(group.into_iter().filter(failed).collect());
        } else {
            let dir = if like.trashed {
                "Trash".into()
            } else {
                moved[0].to.parent().map(file_name).unwrap_or_default()
            };
            self.notify(&format!("Redone: {} → {dir}", moved_text(&moved)), false);
        }
        if !moved.is_empty() {
            self.undo.push(moved);
        }
    }

    fn playlist_count(&self) -> i64 {
        self.mpv
            .and_then(|m| m.get_property("playlist-count").ok())
            .unwrap_or(0)
    }

    /// Where files stand in mpv's playlist.
    fn playlist_indices(&self, files: &[PathBuf]) -> HashMap<PathBuf, i64> {
        let wanted: HashSet<&PathBuf> = files.iter().collect();
        let Some(mpv) = self.mpv else {
            return HashMap::new();
        };
        (0..self.playlist_count())
            .filter_map(|i| {
                let url = mpv.get_property::<String>(&format!("playlist/{i}/filename"));
                let path = heif::path_of(&url.ok()?);
                wanted.contains(&path).then_some((path, i))
            })
            .collect()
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
        let code = plus_minus(&event.logical_key).unwrap_or(code);
        self.press(el, code, event.text.as_deref(), event.repeat);
        self.save_state();
    }

    /// Sends a key to the name field while one is open, else to the app.
    fn press(&mut self, el: &ActiveEventLoop, code: KeyCode, text: Option<&str>, repeat: bool) {
        if self.editor.field.is_none() {
            self.handle_key(el, code, repeat);
        } else if !self.primary() {
            self.field_key(code, text, repeat);
        } else if matches!(code, KeyCode::KeyQ | KeyCode::KeyW) {
            el.exit();
        }
    }

    /// Presses a key with these modifiers, whatever is held right now.
    fn press_with(&mut self, el: &ActiveEventLoop, press: Press) {
        let held = std::mem::replace(&mut self.mods, press.mods);
        self.press(el, press.code, None, false);
        self.mods = held;
    }

    /// The button of the open panel that is under the pointer.
    fn button_at_pointer(&self) -> Option<Press> {
        let placed = if self.preview.is_some() {
            &self.preview_header.as_ref()?.hints
        } else if self.panel_open {
            &self.panel_layout.as_ref()?.hints
        } else {
            &self.layout.as_ref()?.hints
        };
        hints::hit(placed, self.pointer.x, self.pointer.y)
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
                | KeyCode::PageUp
                | KeyCode::PageDown
        );
        if repeat && !repeatable {
            return;
        }

        let waits = self.editing || self.slideshow_waits();
        if self.primary() {
            match code {
                KeyCode::KeyZ if self.mods.shift_key() => self.redo(),
                KeyCode::KeyZ => self.undo(),
                KeyCode::ArrowLeft if waits => {}
                KeyCode::ArrowLeft => self.go_to_start(),
                KeyCode::Backspace | KeyCode::Delete if self.preview.is_some() => {
                    self.trash_previewed()
                }
                // Never delete a file that a collage covers.
                KeyCode::Backspace | KeyCode::Delete if waits => {}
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

        if self.preview.is_some() {
            return match code {
                KeyCode::KeyQ => el.exit(),
                _ => self.preview_key(code),
            };
        }

        // Keys that work the same everywhere, unless the slideshow waits
        // behind a collage.
        match code {
            _ if waits => {}
            KeyCode::Space => return self.toggle_autoplay(),
            KeyCode::ArrowRight => return self.command("playlist-next", &[]),
            KeyCode::ArrowLeft => return self.command("playlist-prev", &[]),
            KeyCode::Home => return self.go_to_start(),
            _ => {}
        }

        if code == KeyCode::KeyM && self.mods.shift_key() {
            if !self.editing {
                self.open_editor();
            } else if !self.editor_blocked() {
                self.leave_move_mode();
            }
            return;
        }
        if self.editing {
            return self.editor_key(code);
        }

        if self.panel_open {
            let list = &self.settings.sources;
            match code {
                KeyCode::Escape | KeyCode::KeyO => return self.close_panel(),
                KeyCode::ArrowUp => {
                    self.panel.step(list, -1);
                    return self.draw_panel();
                }
                KeyCode::ArrowDown => {
                    self.panel.step(list, 1);
                    return self.draw_panel();
                }
                KeyCode::Enter | KeyCode::NumpadEnter => return self.activate_row(),
                KeyCode::KeyA => return self.ask(Dialog::Sources),
                KeyCode::KeyE => return self.toggle_exclude_targets(),
                KeyCode::KeyP => return self.open_preview(),
                KeyCode::Backspace | KeyCode::Delete => return self.remove_at_cursor(),
                // These are about the file on screen, which the collage covers.
                KeyCode::KeyD | KeyCode::KeyI | KeyCode::KeyN if waits => return,
                // Other keys (S, F, M, Q…) work as they do outside the panel.
                _ => {}
            }
        }

        if self.moving {
            let root = &self.settings.menu;
            let choice = match code {
                KeyCode::Escape => {
                    if !self.menu.back() {
                        return self.leave_move_mode();
                    }
                    Choice::Nothing
                }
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
                KeyCode::Delete => return self.trash_current(),
                // D trashes unless an entry in this column has D as its hotkey.
                KeyCode::KeyD if !self.menu.has_key(root, 'd') => return self.trash_current(),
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
            KeyCode::KeyO => self.open_panel(),
            KeyCode::KeyD | KeyCode::Delete => self.trash_current(),
            KeyCode::KeyS => self.toggle_shuffle(),
            KeyCode::KeyF => self.toggle_fullscreen(),
            KeyCode::KeyI => {
                self.show_info = !self.show_info;
                self.draw_status();
                self.draw_panel();
            }
            KeyCode::KeyN => self.toggle_counter(),
            KeyCode::KeyP => self.toggle_path(),
            KeyCode::KeyQ => el.exit(),
            KeyCode::Escape if self.fullscreen => self.toggle_fullscreen(),
            KeyCode::ArrowUp | KeyCode::Equal | KeyCode::NumpadAdd => self.change_duration(1.0),
            KeyCode::ArrowDown | KeyCode::Minus | KeyCode::NumpadSubtract => {
                self.change_duration(-1.0)
            }
            _ => {}
        }
    }

    fn on_pointer_moved(&mut self, pos: PhysicalPosition<f64>) {
        let moved = self.pointer != pos;
        self.pointer = pos;
        self.set_cursor_visible(true);
        if moved {
            self.point_in_preview();
        }
        if self.button_at_pointer() != self.hover {
            if self.preview.is_some() {
                self.draw_preview();
            } else if self.panel_open {
                self.draw_panel();
            } else {
                self.draw_menu();
            }
        }
        // In the folders panel and the editor only a click moves the highlight:
        // on its way to a button the pointer would leave the picked entry.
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

    /// Whether the pointer is over the line above the preview.
    fn on_preview_header(&self) -> bool {
        let header = self.preview_header.as_ref();
        header.is_some_and(|h| h.area.contains(self.pointer.x, self.pointer.y))
    }

    /// Lets the highlight of the preview follow the pointer.
    fn point_in_preview(&mut self) {
        let pointer = (!self.on_preview_header()).then_some((self.pointer.x, self.pointer.y));
        if let Some(preview) = &mut self.preview {
            preview.point(pointer);
        }
    }

    fn on_click(&mut self, el: &ActiveEventLoop) {
        if let Some(press) = self.button_at_pointer() {
            self.press_with(el, press);
            self.save_state();
            return;
        }
        let on_header = self.on_preview_header();
        if let Some(preview) = &mut self.preview {
            if !on_header {
                preview.click(self.pointer.x, self.pointer.y);
            }
            return;
        }
        if self.panel_open {
            let hit = self
                .panel_layout
                .as_ref()
                .and_then(|l| l.hit(self.pointer.x, self.pointer.y));
            match hit {
                Some(Hit::Toggle(i)) => {
                    self.set_subfolders(i, !self.settings.sources[i].subfolders)
                }
                Some(Hit::Row(i)) => {
                    self.panel.cursor = i;
                    match self.panel.row_at_cursor(&self.settings.sources) {
                        Row::Shuffle => self.toggle_shuffle(),
                        Row::Exclude => self.toggle_exclude_targets(),
                        _ => self.draw_panel(),
                    }
                }
                None => {}
            }
            self.save_state();
            return;
        }
        let busy = self.editor.field.is_some() || self.picking;
        if !self.moving && (!self.editing || busy) {
            return;
        }
        let hit = self
            .layout
            .as_ref()
            .and_then(|l| l.hit(self.pointer.x, self.pointer.y))
            .map(|r| (r.depth, r.index));
        if let Some((depth, index)) = hit {
            if self.editing {
                self.editor.select(&self.settings.menu, depth, index);
                return self.draw_menu();
            }
            let choice = self.menu.choose_at(&self.settings.menu, depth, index);
            self.apply_choice(choice);
        }
    }

    /// The wheel scrolls the preview, or the folder list while the pointer is
    /// over the panel.
    fn on_wheel(&mut self, delta: MouseScrollDelta) {
        if let Some(preview) = &mut self.preview {
            // A plain wheel scrolls across too.
            let along = |x: f64, y: f64| {
                let across = !self.settings.preview_down && x.abs() > y.abs();
                if across { -x } else { -y }
            };
            match delta {
                MouseScrollDelta::LineDelta(x, y) => {
                    let lines = along(f64::from(x), f64::from(y));
                    preview.scroll_by(
                        lines
                            * WHEEL_STEP
                            * self.gl.as_ref().map_or(1.0, |g| g.window.scale_factor()),
                        true,
                    );
                }
                MouseScrollDelta::PixelDelta(p) => preview.scroll_by(along(p.x, p.y), false),
            }
            return self.point_in_preview();
        }
        let Some(layout) = self.panel_layout.as_ref().filter(|_| self.panel_open) else {
            return;
        };
        if !layout.contains(self.pointer.x, self.pointer.y) {
            return;
        }
        let rows = match delta {
            MouseScrollDelta::LineDelta(_, y) => -(y.round() as isize),
            MouseScrollDelta::PixelDelta(p) => {
                self.wheel -= p.y / (layout.font_size * 1.6);
                let whole = self.wheel.trunc();
                self.wheel -= whole;
                whole as isize
            }
        };
        if rows != 0 {
            self.panel.scroll_by(&self.settings.sources, rows);
            self.draw_panel();
        }
    }

    fn drain_mpv_events(&mut self, el: &ActiveEventLoop) {
        if self.backdrop.as_mut().is_some_and(Backdrop::drain_events) {
            self.request_redraw();
        }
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
            self.draw_status();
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
            Step::Key(code) => self.press(el, code, None, false),
            Step::ShiftKey(code) => {
                let mods = ModifiersState::SHIFT;
                self.press_with(el, Press { mods, code });
            }
            // The key doesn't matter: the field takes the text.
            Step::Type(text) => self.field_key(KeyCode::KeyA, Some(&text), false),
            Step::Import(path) => self.picked(Dialog::Import, vec![path]),
            Step::Export(path) => self.picked(Dialog::Export, vec![path]),
            Step::PrimaryKey(code) => {
                let mods = hints::PRIMARY;
                self.press_with(el, Press { mods, code });
            }
            Step::Move(x, y) => self.on_pointer_moved(PhysicalPosition::new(x, y)),
            Step::Drop(path) => self.dropped.push(path),
            Step::Click(x, y) => {
                self.on_pointer_moved(PhysicalPosition::new(x, y));
                self.on_click(el);
            }
            Step::Snap(name) => {
                self.snap = Some(name);
                if let Some(gl) = &self.gl {
                    gl.window.request_redraw();
                }
            }
            Step::Menu(_index) =>
            {
                #[cfg(target_os = "macos")]
                if let Some(bar) = &self.menu_bar {
                    bar.pick(_index);
                }
            }
            Step::Quit => el.exit(),
            Step::Wait(_) => {}
        }
    }
}

/// The key that typed + or −, read from the character, so it works on any
/// layout (on Dvorak, = and − are not on the US = and − keys).
fn plus_minus(key: &Key) -> Option<KeyCode> {
    let Key::Character(s) = key else {
        return None;
    };
    match s.as_str() {
        "+" | "=" => Some(KeyCode::Equal),
        "-" | "_" | "−" => Some(KeyCode::Minus),
        _ => None,
    }
}

fn added_text(n: usize) -> String {
    match n {
        1 => "Added 1 folder".to_string(),
        n => format!("Added {n} folders"),
    }
}

fn photos_text(n: usize) -> String {
    match n {
        1 => "1 photo".to_string(),
        n => format!("{n} photos"),
    }
}

/// The name of a moved file, or the number of them.
fn moved_text(moved: &[Moved]) -> String {
    match moved {
        [one] => file_name(&one.from),
        all => photos_text(all.len()),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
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
        #[cfg(target_os = "macos")]
        {
            self.menu_bar = MenuBar::install(self.proxy.clone());
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Mpv => self.drain_mpv_events(el),
            UserEvent::Redraw => self.request_redraw(),
            UserEvent::Collage(id, part) => self.show_collage(id, part),
            UserEvent::Preview(id, part) => {
                if let (Some(preview), Some(painter)) = (&mut self.preview, &self.painter)
                    && id == self.previews
                {
                    preview.take(part, |tile| painter.upload(tile));
                }
            }
            UserEvent::Menu(command) => self.menu_command(command),
            UserEvent::Picked(dialog, result) => {
                self.picking = false;
                match result {
                    Ok(paths) => self.picked(dialog, paths),
                    Err(e) => self.notify(&format!("Can't open the file dialog: {e}"), true),
                }
                if let Some(gl) = &self.gl {
                    gl.window.focus_window();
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
            } => self.on_click(el),
            WindowEvent::MouseWheel { delta, .. } => self.on_wheel(delta),
            WindowEvent::DroppedFile(path) => self.dropped.push(path),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        self.run_script(el, now);
        // The window's own full screen button changes it too.
        if let Some(gl) = &self.gl {
            self.fullscreen = gl.window.fullscreen().is_some();
        }
        if !self.dropped.is_empty() {
            let paths = std::mem::take(&mut self.dropped);
            if !self.editing {
                self.add_folders(paths);
            } else if self.editor.field.is_some() {
                self.notify("Finish the name first", true);
            } else if !self.editor_blocked() {
                self.add_targets(paths);
            }
        }
        if std::mem::take(&mut self.sources_dirty) {
            self.reload_library();
        }
        self.update_backdrop();
        self.update_preview(now);
        if let Some(b) = &mut self.backdrop {
            b.animate(now);
        }
        if self.toast.as_ref().is_some_and(|t| t.until <= now) {
            self.toast = None;
            self.draw_toast();
        }
        if let Some(b) = self.blink.as_mut().filter(|b| b.next_at <= now) {
            b.on = !b.on;
            b.next_at = now + CARET_BLINK;
            self.draw_menu();
        }
        if self.cursor_hide_at.is_some_and(|t| t <= now) {
            if self.moving || self.editing || self.panel_open || self.preview.is_some() {
                self.cursor_hide_at = None;
            } else {
                self.set_cursor_visible(false);
            }
        }
        #[cfg(target_os = "macos")]
        {
            let checked = MenuCommand::ALL.map(|c| self.shows(c));
            if let Some(bar) = &mut self.menu_bar {
                bar.show_checked(checked);
            }
        }
        let next = [
            self.toast.as_ref().map(|t| t.until),
            self.cursor_hide_at,
            self.blink.as_ref().map(|b| b.next_at),
            self.backdrop.as_ref().and_then(Backdrop::next_frame),
            self.preview
                .as_ref()
                .filter(|p| p.is_moving(now))
                .map(|_| now + PREVIEW_FRAME),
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
        self.end_preview();
        // The render contexts must go while their GL context is still current.
        if let Some(b) = self.backdrop.take() {
            let _ = b.mpv.command("stop", &[]);
        }
        self.render = None;
        if let Some(mpv) = self.mpv {
            let _ = mpv.command("stop", &[]);
        }
    }
}
