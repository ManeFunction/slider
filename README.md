# Slider

A small, fast photo and video slideshow with quick sorting into folders.

- Plays photos and videos from several folders as one pool, in order or shuffled.
- **O** opens the folders panel: add folders (or drop them onto the window),
  remove them, take in their subfolders with **[+]**, and switch shuffle.
- Photos stay on screen for a set time (5 s by default); videos play to the end.
- **M** opens a move menu in the top-left corner: send the file on screen to a
  folder with a number or a letter key, the arrow keys or the mouse. The next
  file comes up and the menu stays open until **Esc**.
- **D** sends the file on screen to the Trash.
- **Cmd+Z** (Ctrl+Z on Linux) undoes moves and deletions, one by one.
- Picks up where you left off: the next start shows the file you quit on, with
  the same autoplay, shuffle, photo time, full screen, info line and counter.

Built in Rust on [libmpv](https://mpv.io) (decoding and drawing, hardware video
decoding), winit and OpenGL. There is no UI toolkit: menus and messages are
drawn by mpv's on-screen display. The binary is about 1 MB.

## Requirements

- macOS (Intel now; Apple Silicon and Linux are planned).
- libmpv: either [IINA](https://iina.io) installed in `/Applications` (its copy
  is used), or `brew install mpv`. Set `SLIDER_LIBMPV_DIR` to use another folder.
- Rust to build it.

## Build and run

```sh
cargo build --release
./target/release/slider                    # the saved folders (press O to pick them)
./target/release/slider ~/Photos/Inbox -r  # or folders given here, this run only (-r: with subfolders)
```

Options: `-s` shuffle, `-d SEC` seconds per photo, `-f` full screen,
`-n` start fresh (ignore the saved session), `-c FILE` another config. `slider --help` lists them all.

## Keys

| Key | Action |
|---|---|
| Space | autoplay on/off |
| ← → | previous / next file |
| Home (Fn+←), Cmd+← | first file of this folder; press again for the first file of all |
| O | open the folders panel |
| M | open the move menu |
| S | shuffle on/off (all folders as one pool) |
| ↑ ↓, + − | photo time ±1 s |
| I | file info (number, name, mode) |
| N | file counter `N / M` in the bottom-right corner (on by default) |
| F, Cmd+F | full screen; Esc leaves it |
| D, Cmd+Backspace | move the file to the Trash; in the move menu too, where an entry with the hotkey D wins over it |
| Cmd+Z | undo the last move or deletion |
| Q, Cmd+Q | quit |

In the move menu: the number (1–9, then 0) or the underlined letter picks an
entry; ↑ ↓ and Enter work too, and so does the mouse (hover and click).
Backspace goes up a level, Esc closes the menu. Space, ← →, Home, Cmd+← and D keep working.
Keys are matched by position, so the menu works with the Russian layout on.

## Folders panel

**O** lists the folders the slideshow plays from, with the shuffle switch at
the bottom. A folder that has subfolders shows a **[+]** box: its subfolders
are left out. Click the box (or press **Enter**) and it turns to **[−]**:
the folder unfolds into its whole subfolder tree, and all of those subfolders
play too. **Enter** (or a click on [−]) folds it again. Hidden folders are
never taken in, and neither are move targets while `exclude_move_targets` is on.

↑ ↓ (or the mouse) pick a row, **A** opens the folder dialog, dropping
folders onto the window adds them too, **Backspace** removes the folder from
the list (the files stay on disk), **S** or a click on the switch turns shuffle
on and off, **E** or a click on the switch below it turns *Exclude move targets*
on and off (it starts from `exclude_move_targets` in the config and is then
remembered), and **Esc** or **O** closes the panel. Every change applies at once;
the file on screen keeps playing if it is still in the slideshow.

## Config

The first start writes `~/.config/slider/config.toml` from
[config.example.toml](config.example.toml). The main parts:

```toml
photo_duration = 5
shuffle = false

[[move]]
name = "[L]andscapes"      # a category: it has items

  [[move.items]]
  name = "Fi[e]lds"        # a folder: it has a path
  path = "~/Pictures/Fields"

  [[move.items]]
  name = "[M]ountains"     # categories may hold categories

    [[move.items.items]]
    name = "[A]lps"
    path = "~/Pictures/Alps"

[[move]]
name = "[T]rash"           # folders may sit at the top level
path = "~/Pictures/Trash"
```

The letter in brackets is the entry's hotkey: it shows underlined, without the
brackets, and may be anywhere in the name. Russian letters work too. Letters must
differ within one level of the menu; the app reports a clash when it starts.

A file whose name is taken in the target folder gets a number: `photo (1).jpg`.
Moves between disks copy the file, then delete the original.

## Saved session

The app writes `config.state.toml` next to the config (it never rewrites the
config itself). It holds the folder list from the panel, autoplay, shuffle,
photo time, full screen, the info line, the counter and the file on screen. Saved values
beat the config; options given on the command line beat both. If the last file
is gone, the slideshow starts at the file that followed it. `slider -n`
ignores the saved session once, except the folder list.

Folders given on the command line play for that run only and leave the saved
list alone. Configs from older versions may still have `[[source]]` entries:
they are taken over into the saved list on the first start, and ignored after
that. A state file that can't be read is kept as `config.state.broken`.

## Formats

Anything FFmpeg reads: JPEG, PNG, WebP, GIF, AVIF, TIFF, BMP, JPEG XL; MP4,
MOV, MKV, WebM, AVI and more. EXIF rotation is applied. HEIC/HEIF photos
(iPhone) are decoded by macOS ImageIO, because mpv shows only the first tile of
a tiled HEIC.

## Development

`cargo test` runs the unit tests. Debug builds can replay a script of keys and
save frames, for checking the UI without a person at the keyboard:

```sh
SLIDER_TEST_SNAPS=/tmp/snaps SLIDER_TEST_SCRIPT="wait:1500 key:KeyM snap:menu key:Digit1 snap:open quit" \
  cargo run -- -c test.toml
```

Steps: `wait:MS`, `key:KeyM`, `cmd:KeyZ` (with Cmd/Ctrl), `move:X,Y`,
`click:X,Y`, `drop:PATH` (a folder dropped onto the window), `snap:NAME` (writes `NAME.ppm`), `quit`. `SLIDER_MPV_LOG=1` prints
mpv's log.
