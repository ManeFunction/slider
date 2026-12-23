# Slider

A small and fast slideshow for photos and videos that also lets you sort them into folders while you watch.

- It plays photos and videos from several folders as one pool, in order or shuffled.
- **O** opens the folders panel. There you can add folders (or just drop them onto the window), remove them, take in
  their subfolders with **[+]**, and switch shuffle.
- Photos stay on screen for a set time (5 s by default), and videos always play to the end.
- **M** opens the move menu in the top-left corner, where you send the file on screen to a folder with a number or
  a letter key, the arrow keys or the mouse. The next file comes up and the menu stays open until you press **Esc**,
  so you can sort a bunch of files in a row.
- **D** sends the file on screen to the Trash.
- **Cmd+Z** (Ctrl+Z on Linux) undoes moves and deletions, one by one.
- It picks up where you left off: the next start shows the file you quit on, with the same autoplay, shuffle, photo
  time, full screen, info line and counter.

It's built in Rust on [libmpv](https://mpv.io) (it does the decoding and drawing, with hardware video decoding), winit
and OpenGL. There is no UI toolkit at all, menus and messages are drawn by mpv's on-screen display, and the binary is
only about 1 MB.

## Requirements

- macOS. Only Intel for now, Apple Silicon and Linux are planned.
- libmpv. If you have [IINA](https://iina.io) in `/Applications`, Slider uses its copy, otherwise run
  `brew install mpv`. To use another folder, set `SLIDER_LIBMPV_DIR`.
- Rust, to build it.

## Build and run

```sh
cargo build --release
./target/release/slider                    # the saved folders (press O to pick them)
./target/release/slider ~/Photos/Inbox -r  # or folders given here, this run only (-r: with subfolders)
```

The main options are `-s` for shuffle, `-d SEC` for seconds per photo, `-f` for full screen, `-n` to start fresh
(it ignores the saved session) and `-c FILE` to use another config. `slider --help` lists them all.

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

In the move menu you pick an entry by its number (1 to 9, then 0) or by the underlined letter, but ↑ ↓ with Enter and the
mouse (hover and click) work too. Backspace goes up a level and Esc closes the menu. Space, ← →, Home, Cmd+← and D keep
working while it's open. Keys are matched by position, so the menu also works with the Russian layout on.

## Folders panel

**O** lists the folders the slideshow plays from, with the shuffle switch at the bottom. If a folder has subfolders, it
shows a **[+]** box, which means that they are left out for now. Click the box (or press **Enter**) and it turns to
**[−]**: the folder unfolds into its whole subfolder tree, and all of those subfolders play too. **Enter** (or a click on
[−]) folds it again. Hidden folders are never taken in, and neither are move targets while `exclude_move_targets` is on.

What you can do in the panel:

- ↑ ↓ (or the mouse) pick a row.
- **A** opens the folder dialog. Dropping folders onto the window adds them too.
- **Backspace** removes the folder from the list, but the files stay on disk.
- **S** (or a click on the switch) turns shuffle on and off.
- **E** (or a click on the switch below shuffle) turns *Exclude move targets* on and off. It starts from
  `exclude_move_targets` in the config, and after that your choice is remembered.
- **Esc** or **O** closes the panel.

Every change applies at once, and the file on screen keeps playing if it is still in the slideshow.

## Config

The first start writes `~/.config/slider/config.toml` from [config.example.toml](config.example.toml). The main parts
look like this:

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

The letter in brackets is the hotkey of the entry. It shows underlined, without the brackets, and it may be anywhere in
the name. Russian letters work too. The only thing is that letters must differ within one level of the menu, and if they
clash, the app reports it when it starts.

If the target folder already has a file with the same name, the moved one gets a number: `photo (1).jpg`. Moves between
disks copy the file first and only then delete the original.

## Saved session

The app **never rewrites your config**. Everything it needs to remember goes to `config.state.toml` next to it: the folder
list from the panel, autoplay, shuffle, photo time, full screen, the info line, the counter and the file on screen. Saved
values beat the config, and options given on the command line beat both. If the last file is gone, the slideshow starts at
the file that followed it. `slider -n` ignores the saved session once, except for the folder list.

Folders given on the command line play for that run only and do not touch the saved list. Configs from older versions may
still have `[[source]]` entries, they are taken over into the saved list on the first start and ignored after that. And if
a state file can't be read, it is kept as `config.state.broken`.

## Formats

Anything FFmpeg reads: JPEG, PNG, WebP, GIF, AVIF, TIFF, BMP, JPEG XL, MP4, MOV, MKV, WebM, AVI and more. EXIF rotation is
applied. HEIC/HEIF photos (the iPhone ones) are a special case: mpv shows only the first tile of a tiled HEIC, so they are
decoded by macOS ImageIO instead.

## Development

`cargo test` runs the unit tests. Debug builds can also replay a script of keys and save frames, so you can check the UI
without a person at the keyboard:

```sh
SLIDER_TEST_SNAPS=/tmp/snaps SLIDER_TEST_SCRIPT="wait:1500 key:KeyM snap:menu key:Digit1 snap:open quit" \
  cargo run -- -c test.toml
```

The steps are `wait:MS`, `key:KeyM`, `cmd:KeyZ` (with Cmd/Ctrl), `move:X,Y`, `click:X,Y`, `drop:PATH` (a folder dropped
onto the window), `snap:NAME` (writes `NAME.ppm`) and `quit`. `SLIDER_MPV_LOG=1` prints mpv's log.
