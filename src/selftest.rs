//! Debug builds only: replays a script of keys and clicks and saves frames,
//! so the app can be checked without a person at the keyboard.
//!
//! `SLIDER_TEST_SCRIPT="wait:1500 key:KeyM snap:menu click:60,120 key:Escape quit"`
//! `SLIDER_TEST_SNAPS=/some/dir` (frames are written as `<name>.ppm`)

use std::collections::VecDeque;
use std::ffi::{CString, c_void};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use glutin::display::{Display, GlDisplay};
use winit::keyboard::KeyCode;

#[derive(Debug)]
pub enum Step {
    Wait(Duration),
    Key(KeyCode),
    /// The key with Cmd (macOS) or Ctrl held.
    PrimaryKey(KeyCode),
    ShiftKey(KeyCode),
    /// Text typed into a name field.
    Type(String),
    /// A file picked in the import or export dialog, without the dialog.
    Import(PathBuf),
    Export(PathBuf),
    Move(f64, f64),
    Click(f64, f64),
    /// A file or folder dropped onto the window.
    Drop(PathBuf),
    Snap(String),
    /// One of the app's entries in the macOS menu bar, from 0 (`MenuCommand::ALL`).
    Menu(usize),
    Quit,
}

pub struct Script {
    steps: VecDeque<Step>,
    pub next_at: Instant,
    pub started: Instant,
    dir: PathBuf,
}

impl Script {
    pub fn from_env() -> Option<Script> {
        if !cfg!(debug_assertions) {
            return None;
        }
        let text = std::env::var("SLIDER_TEST_SCRIPT").ok()?;
        let dir = std::env::var_os("SLIDER_TEST_SNAPS")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let steps = text.split_whitespace().filter_map(parse).collect();
        Some(Script {
            steps,
            next_at: Instant::now(),
            started: Instant::now(),
            dir,
        })
    }

    /// The next step, when its time has come.
    pub fn due(&mut self, now: Instant) -> Option<Step> {
        if now < self.next_at {
            return None;
        }
        let step = self.steps.pop_front()?;
        if let Step::Wait(d) = step {
            self.next_at = now + d;
            return None;
        }
        self.next_at = now + Duration::from_millis(150);
        Some(step)
    }

    /// Reads the back buffer and writes it as a PPM file.
    pub fn snap(&self, display: &Display, name: &str, w: i32, h: i32) {
        type ReadPixels = unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut c_void);
        type PixelStore = unsafe extern "C" fn(u32, i32);
        let read = display.get_proc_address(&CString::new("glReadPixels").unwrap());
        let store = display.get_proc_address(&CString::new("glPixelStorei").unwrap());
        if read.is_null() || store.is_null() {
            return;
        }
        let mut px = vec![0u8; (w * h * 3) as usize];
        unsafe {
            let store: PixelStore = std::mem::transmute(store);
            let read: ReadPixels = std::mem::transmute(read);
            store(0x0D05, 1); // GL_PACK_ALIGNMENT
            read(0, 0, w, h, 0x1907, 0x1401, px.as_mut_ptr().cast()); // GL_RGB, GL_UNSIGNED_BYTE
        }
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for row in px.chunks((w * 3) as usize).rev() {
            out.extend_from_slice(row);
        }
        let _ = std::fs::write(self.dir.join(format!("{name}.ppm")), out);
    }
}

fn parse(token: &str) -> Option<Step> {
    let (kind, arg) = token.split_once(':').unwrap_or((token, ""));
    let point = || {
        let (x, y) = arg.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    };
    Some(match kind {
        "wait" => Step::Wait(Duration::from_millis(arg.parse().ok()?)),
        "key" => Step::Key(key_code(arg)?),
        "cmd" => Step::PrimaryKey(key_code(arg)?),
        "shift" => Step::ShiftKey(key_code(arg)?),
        "type" => Step::Type(arg.to_string()),
        "import" => Step::Import(PathBuf::from(arg)),
        "export" => Step::Export(PathBuf::from(arg)),
        "move" => point().map(|(x, y)| Step::Move(x, y))?,
        "click" => point().map(|(x, y)| Step::Click(x, y))?,
        "snap" => Step::Snap(arg.to_string()),
        "drop" => Step::Drop(PathBuf::from(arg)),
        "menu" => Step::Menu(arg.parse().ok()?),
        "quit" => Step::Quit,
        _ => return None,
    })
}

fn key_code(name: &str) -> Option<KeyCode> {
    use KeyCode::*;
    let all = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Digit0, Digit1, Digit2,
        Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Space, ArrowLeft, ArrowRight,
        ArrowUp, ArrowDown, Enter, Escape, Backspace, Delete, Home, End, PageUp, PageDown, Equal,
        Minus,
    ];
    all.into_iter().find(|k| format!("{k:?}") == name)
}
