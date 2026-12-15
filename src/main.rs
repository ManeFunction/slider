//! Slider: a light photo and video slideshow with quick sorting into folders.

mod app;
mod config;
mod files;
mod heif;
mod imageio;
mod keys;
mod library;
mod menu;
mod overlay;
mod selftest;
mod state;

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;

use winit::event_loop::EventLoop;

const HELP: &str = "\
Slider: a photo and video slideshow with quick sorting into folders.

Usage: slider [options] [folder...]

Folders given here replace the sources in the config.
The app remembers autoplay, shuffle, photo time, full screen, the info line
and the file on screen, and picks up there next time.

Options:
  -r, --subfolders     also play files from subfolders of the folders given here
  -s, --shuffle        random order across all folders
  -d, --duration SEC   seconds per photo (default 5)
  -f, --fullscreen     start in full screen
  -n, --fresh          ignore the saved session: start from the first file
                       with the settings from the config
  -c, --config FILE    config file (default ~/.config/slider/config.toml)
  -h, --help           show this help

Keys:
  Space          autoplay on/off        ← →    previous / next
  Home, Cmd/Ctrl+←  first file of this folder; again: first file of all
  M              move menu              S      shuffle on/off
  + −            photo time ±1 s        I      file info
  F              full screen            Q      quit
  D              move the file to the Trash (Cmd/Ctrl+Backspace in the menu too)
  Cmd/Ctrl+Z     undo the last move or deletion

In the move menu: number or underlined letter picks an entry; ↑ ↓ and Enter,
or the mouse, work too; Backspace goes up a level; Esc closes the menu.";

struct Args {
    folders: Vec<PathBuf>,
    subfolders: bool,
    shuffle: bool,
    duration: Option<f64>,
    fullscreen: bool,
    fresh: bool,
    config: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        folders: Vec::new(),
        subfolders: false,
        shuffle: false,
        duration: None,
        fullscreen: false,
        fresh: false,
        config: None,
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                std::process::exit(0);
            }
            Some("-r" | "--subfolders") => args.subfolders = true,
            Some("-s" | "--shuffle") => args.shuffle = true,
            Some("-f" | "--fullscreen") => args.fullscreen = true,
            Some("-n" | "--fresh") => args.fresh = true,
            Some("-d" | "--duration") => {
                let v = it.next().ok_or("--duration needs a number of seconds")?;
                let secs: f64 = v
                    .to_str()
                    .and_then(|s| s.parse().ok())
                    .filter(|s: &f64| *s > 0.0)
                    .ok_or("--duration needs a number of seconds above 0")?;
                args.duration = Some(secs);
            }
            Some("-c" | "--config") => {
                args.config = Some(it.next().ok_or("--config needs a file")?.into());
            }
            Some(s) if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option {s} (see --help)"));
            }
            _ => args.folders.push(PathBuf::from(arg)),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("slider: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut notices = Vec::new();
    let config_path = args.config.clone().unwrap_or_else(config::default_path);
    let cfg = match config::load(&config_path, args.config.is_none()) {
        Ok((c, created)) => {
            if created {
                notices.push(format!(
                    "Created a config to edit: {}",
                    config_path.display()
                ));
            }
            c
        }
        Err(e) => {
            eprintln!("slider: {e}");
            notices.push(e.lines().last().unwrap_or(&e).to_string());
            config::Config::default()
        }
    };
    let menu = config::build_menu(&cfg.moves).unwrap_or_else(|e| {
        eprintln!("slider: move menu: {e}");
        notices.push(format!("Move menu: {e}"));
        Vec::new()
    });

    let sources: Vec<(PathBuf, bool)> = if args.folders.is_empty() {
        cfg.source
            .iter()
            .map(|s| (config::expand(&s.path), s.subfolders))
            .collect()
    } else {
        args.folders
            .iter()
            .map(|f| (f.clone(), args.subfolders))
            .collect()
    };
    let mut skip = HashSet::new();
    if cfg.exclude_move_targets {
        let mut targets = Vec::new();
        config::move_targets(&menu, &mut targets);
        skip.extend(targets);
    }
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut roots = Vec::new();
    for (dir, subfolders) in &sources {
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.clone());
        files::scan(&dir, *subfolders, &skip, &mut files, &mut errors);
        roots.push(dir);
    }
    // A folder given twice, or nested in another source, must not repeat files.
    let mut seen = HashSet::new();
    files.retain(|f| seen.insert(f.clone()));
    for e in &errors {
        eprintln!("slider: {e}");
    }
    if let Some(first) = errors.first() {
        notices.push(format!("Can't read {first}"));
    }

    let empty_hint = if sources.is_empty() {
        format!(
            "No folders to play.\nAdd [[source]] folders to {}\nor start with: slider <folder>…",
            config_path.display()
        )
    } else {
        "No photos or videos found in the source folders.".to_string()
    };

    // The last session's choices beat the config; flags given now beat both.
    let state_path = state::path_for(&config_path);
    let saved = if args.fresh {
        state::State::default()
    } else {
        state::load(&state_path)
    };
    let settings = app::Settings {
        library: library::Library::new(files, roots),
        menu,
        photo_duration: args
            .duration
            .or(saved.photo_duration.filter(|d| *d > 0.0))
            .unwrap_or(cfg.photo_duration),
        shuffle: args.shuffle || saved.shuffle.unwrap_or(cfg.shuffle),
        autoplay: saved.autoplay.unwrap_or(cfg.autoplay),
        fullscreen: args.fullscreen || saved.fullscreen.unwrap_or(cfg.fullscreen),
        show_info: saved.show_info.unwrap_or(false),
        font: cfg.font,
        state_path,
        resume: (saved.last_file, saved.last_index),
        notices,
        empty_hint,
    };

    let event_loop = match EventLoop::<app::UserEvent>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("slider: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut app = app::App::new(settings, event_loop.create_proxy());
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("slider: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
