//! Slider: a light photo and video slideshow with quick sorting into folders.

mod app;
mod backdrop;
mod collage;
mod config;
mod editor;
mod files;
mod heif;
mod hints;
mod imageio;
mod keys;
mod library;
mod measure;
mod menu;
mod menubar;
mod mosaic;
mod overlay;
mod painter;
mod preview;
mod selftest;
mod sources;
mod state;

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;

use winit::event_loop::EventLoop;

const HELP: &str = "\
Slider: a photo and video slideshow with quick sorting into folders.

Usage: slider [options] [folder...]

Folders given here are played instead of the saved ones, for this run only.
The app remembers the folders, autoplay, shuffle, photo time, full screen,
the info line, the photo number and path, and the file on screen, and picks up
there next time.

Options:
  -r, --subfolders     also play files from subfolders of the folders given here
  -s, --shuffle        random order across all folders
  -d, --duration SEC   seconds per photo (default 5)
  -f, --fullscreen     start in full screen
  -n, --fresh          ignore the saved session (but not the folders): start
                       from the first file with the settings from the config
  -c, --config FILE    config file (default ~/.config/slider/config.toml)
  -h, --help           show this help

Keys:
  Space          autoplay on/off        ← →    previous / next
  Home, Cmd/Ctrl+←  first file of this folder; again: first file of all
  O              folders panel          S      shuffle on/off
  M              move menu              Shift+M  edit the move folders
  ↑ ↓, + −       photo time ±1 s        I      file info
  N              photo number on/off    P      photo path on/off
  F              full screen            Q      quit
  D, Delete      move the file to the Trash (in the menu too, unless an entry
                 there uses D; Cmd/Ctrl+Backspace always works)
  Cmd/Ctrl+Z     undo the last move or deletion; with Shift: redo it
On macOS the menu bar has these too: Open (the folders panel) in the app menu,
Undo and Redo under Edit, Fullscreen under Window, the rest under Show.
The key hints on the panels that look like buttons can be clicked.

In the move menu: number or underlined letter picks an entry; ↑ ↓ and Enter,
or the mouse, work too; ← → still change the file; Esc goes up a level, and
closes the menu at the top level; Backspace only goes up.

In the folders panel: ↑ ↓ pick a folder; Enter or a click on [+] takes in its
subfolders and shows them, Enter or [−] leaves them out again; A adds a folder
(or drop folders onto the window); Backspace removes one from the list;
S switches shuffle; E switches Exclude move targets; Esc closes the panel.

In the move folder editor: a click picks an entry, and one more opens a
category; → opens one too and ← goes back; Enter
opens a category or renames a folder; A adds folders (or drop them onto the window);
C makes a category; R renames; P picks another folder for the entry; Shift+↑ ↓ reorders; Backspace removes the entry;
Cmd/Ctrl+Z undoes, with Shift it redoes; I imports and E exports the menu; Esc goes back.

Both the folders panel and the editor show random photos of the highlighted
folder, and the slideshow waits until they close.";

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

    // The last session's choices beat the config; flags given now beat both.
    // The folder list and the move menu are kept even with --fresh.
    let state_path = state::path_for(&config_path);
    let saved = state::load(&state_path);
    let moves = saved.moves.clone();
    let menu = config::build_menu(moves.as_deref().unwrap_or(&cfg.moves)).unwrap_or_else(|e| {
        eprintln!("slider: move menu: {e}");
        notices.push(format!("Move menu: {e}"));
        Vec::new()
    });
    let save_sources = args.folders.is_empty();
    let source_list: Vec<sources::Source> = if !save_sources {
        args.folders
            .iter()
            .map(|f| sources::Source {
                path: std::path::absolute(f).unwrap_or_else(|_| f.clone()),
                subfolders: args.subfolders,
            })
            .collect()
    } else if let Some(list) = &saved.sources {
        list.clone()
    } else {
        cfg.source
            .iter()
            .map(|s| {
                let p = config::expand(&s.path);
                sources::Source {
                    path: std::path::absolute(&p).unwrap_or(p),
                    subfolders: s.subfolders,
                }
            })
            .collect()
    };
    let kept_sources = if save_sources {
        None
    } else {
        saved.sources.clone()
    };
    let saved = if args.fresh {
        state::State::default()
    } else {
        saved
    };

    let mut targets = Vec::new();
    config::move_targets(&menu, &mut targets);
    let move_targets: HashSet<PathBuf> = targets.into_iter().collect();
    let exclude_targets = saved
        .exclude_move_targets
        .unwrap_or(cfg.exclude_move_targets);
    let skip = if exclude_targets {
        move_targets.clone()
    } else {
        HashSet::new()
    };
    let mut errors = Vec::new();
    let library = library::Library::scan(&source_list, &skip, &mut errors);
    for e in &errors {
        eprintln!("slider: {e}");
    }
    if let Some(first) = errors.first() {
        notices.push(format!("Can't read {first}"));
    }

    let settings = app::Settings {
        library,
        sources: source_list,
        save_sources,
        kept_sources,
        skip,
        move_targets,
        exclude_targets,
        menu,
        moves,
        photo_duration: args
            .duration
            .or(saved.photo_duration.filter(|d| *d > 0.0))
            .unwrap_or(cfg.photo_duration),
        shuffle: args.shuffle || saved.shuffle.unwrap_or(cfg.shuffle),
        autoplay: saved.autoplay.unwrap_or(cfg.autoplay),
        fullscreen: args.fullscreen || saved.fullscreen.unwrap_or(cfg.fullscreen),
        show_info: saved.show_info.unwrap_or(false),
        show_counter: saved.show_counter.unwrap_or(true),
        show_path: saved.show_path.unwrap_or(false),
        preview_down: saved.preview_scrolls_down.unwrap_or(false),
        font: cfg.font,
        state_path,
        resume: (saved.last_file, saved.last_index),
        notices,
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
