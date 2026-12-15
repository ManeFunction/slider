# Slider

A small, fast photo and video slideshow with quick sorting into folders.

- Plays photos and videos from several folders as one pool, in order or shuffled.
- Photos stay on screen for a set time (5 s by default); videos play to the end.
- **M** opens a move menu in the top-left corner: send the file on screen to a
  folder with a number or a letter key, the arrow keys or the mouse. The next
  file comes up and the menu stays open until **Esc**.
- **D** sends the file on screen to the Trash.
- **Cmd+Z** (Ctrl+Z on Linux) undoes moves and deletions, one by one.
- Picks up where you left off: the next start shows the file you quit on, with
  the same autoplay, shuffle, photo time, full screen and info line.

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
./target/release/slider                    # folders from the config
./target/release/slider ~/Photos/Inbox -r  # or folders given here (-r: with subfolders)
```

Options: `-s` shuffle, `-d SEC` seconds per photo, `-f` full screen,
`-n` start fresh (ignore the saved session), `-c FILE` another config. `slider --help` lists them all.

## Keys

| Key | Action |
|---|---|
| Space | autoplay on/off |
| ← → | previous / next file |
| Home (Fn+←), Cmd+← | first file of this folder; press again for the first file of all |
| M | open the move menu |
| S | shuffle on/off (all folders as one pool) |
| + − | photo time ±1 s |
| I | file info (number, name, mode) |
| F, Cmd+F | full screen; Esc leaves it |
| D, Cmd+Backspace | move the file to the Trash (Cmd+Backspace also works in the move menu) |
| Cmd+Z | undo the last move or deletion |
| Q, Cmd+Q | quit |

In the move menu: the number (1–9, then 0) or the underlined letter picks an
entry; ↑ ↓ and Enter work too, and so does the mouse (hover and click).
Backspace goes up a level, Esc closes the menu. Space, ← →, Home and Cmd+← keep working.
Keys are matched by position, so the menu works with the Russian layout on.

## Config

The first start writes `~/.config/slider/config.toml` from
[config.example.toml](config.example.toml). The main parts:

```toml
photo_duration = 5
shuffle = false

[[source]]
path = "~/Pictures/Inbox"
subfolders = true          # also take files from subfolders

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
config itself). It holds autoplay, shuffle, photo time, full screen, the info
line and the file on screen. Saved values beat the config; options given on the
command line beat both. If the last file is gone, the slideshow starts at the
file that followed it. `slider -n` ignores the saved session once.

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
`click:X,Y`, `snap:NAME` (writes `NAME.ppm`), `quit`. `SLIDER_MPV_LOG=1` prints
mpv's log.
