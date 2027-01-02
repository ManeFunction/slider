# Slider

> [!NOTE]
> This project is in active development stage and do not have any official releases yet!

A small and fast slideshow for photos and videos that also lets you sort them into folders while you watch.

- It plays photos and videos from several folders as one pool, in order or shuffled.
- **O** opens the folders panel. There you can add folders (or just drop them onto the window), remove them, take in
  their subfolders with **[+]**, and switch shuffle.
- Photos stay on screen for a set time (5 s by default), and videos always play to the end.
- **M** opens the move menu in the top-left corner, where you send the file on screen to a folder with a number or
  a letter key, the arrow keys or the mouse. The next file comes up and the menu stays open until you close it with
  **Esc**, so you can sort a bunch of files in a row.
- **Shift+M** lets you edit that menu right in the app, and also export it to a file and import it back.
- **P** in the folders panel opens a preview of the highlighted folder, with all its photos in a long collage that you can
  scroll, so you can quickly select duplicates and similar shots and delete them together.
- **D** sends the file on screen to the Trash.
- **Cmd+Z** (Ctrl+Z on Linux) undoes moves and deletions, one by one (photos deleted together in the preview come
  back together), and **Cmd+Shift+Z** redoes them.
- It picks up where you left off: the next start shows the file you quit on, with the same autoplay, shuffle, photo
  time, full screen, info line, photo number and path.

It's built in Rust on [libmpv](https://mpv.io) (it does the decoding and drawing, with hardware video decoding), winit
and OpenGL. There is no UI toolkit at all, menus and messages are drawn by mpv's on-screen display, and the binary is
only about 1.6 MB.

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
| Shift+M | edit the move menu |
| S | shuffle on/off (all folders as one pool) |
| ↑ ↓, + − | photo time ±1 s |
| I | file info (number, name, mode) |
| N | photo number `N / M` in the bottom-right corner (on by default) |
| P | full path of the file on screen, under the number (off by default) |
| F, Cmd+F | full screen; Esc leaves it |
| D, Cmd+Backspace | move the file to the Trash; in the move menu too, where an entry with the hotkey D wins over it |
| Cmd+Z | undo the last move or deletion; in the move folder editor, the last change to the menu |
| Cmd+Shift+Z | redo what was undone last, in the same way |
| Q, Cmd+Q | quit |

In the move menu you pick an entry by its number (1 to 9, then 0) or by the underlined letter, but ↑ ↓ with Enter and the
mouse (hover and click) work too. **Esc** goes up a level, and at the top level it closes the menu. Backspace also goes
up, but never closes it. Space, ← →, Home, Cmd+← and D keep working while it's open. Keys are matched by position, so
the menu also works with the Russian layout on.

On macOS all of this is also in the menu bar, so you can open the panels with just the mouse. The folders panel is
**Open** in the app menu (**slider**), and the move menu, its editor, **Photo Number** and **Photo Path** are under
**Show**. Undo and redo are under **Edit**, and full screen is **Window > Fullscreen**. A checkmark shows what is on now, and picking it again turns it off. The
underlined letter is the hotkey.

Inside the panels the key hints that look like buttons (**Add**, **Rename** and so on) are really buttons: a click does
the same thing as the key, and if the key is a letter of the name, it is underlined. The cross does what **Esc** does. So
you only need the keyboard to type names.

## Move folder editor

**Shift+M** opens the move menu for editing, so you don't have to touch the config by hand. If the menu is already open,
you stay at the same place in it. The line above the list shows where the highlighted folder actually is on disk.

While the editor is open, the screen shows a collage of random photos from the highlighted folder instead of the current
file, so you can see what you are editing. The layout shows first, and each photo fades into its place as soon as it's
loaded, so you don't have to wait for all of them. For a category it takes photos from all of its folders. Videos are not
included for now, and a folder without photos just says so.

- ↑ ↓ (or a click) pick an entry. **Enter** opens a category or renames a folder, and a click on a category that's
  already picked opens it too. **→** and **←** open a category and go back.
- **Esc** goes up a level, and at the top level it closes the editor. **Shift+M** closes it from anywhere, except while
  you are typing a name.
- **A** adds folders to the open list, or you can just drop them onto the window.
- **C** makes a new category.
- **R** renames an entry. The hotkey letter goes in brackets, same as in the config: `[F]orest`.
- **P** points an entry to another folder and keeps its name.
- **Shift+↑ ↓** moves an entry up or down, and its number changes with it.
- **Backspace** removes an entry, and a category goes with everything in it. But that's only about the menu, your files
  and folders stay on disk.
- **E** exports the whole menu to a file, and **I** imports it back. Import **replaces** the current menu and doesn't merge
  with it. The file has the same `[[move]]` format as the config, so you can import a whole config too, or paste an
  exported file into one.
- **Cmd+Z** undoes changes to the menu one by one, including an import, and **Cmd+Shift+Z** redoes them. There is no
  button for these, but on macOS they are also in the **Edit** menu.

Every change is saved at once, there is no save button. The slideshow waits behind the collage and continues from the same
file when you close the editor. Its keys do nothing here, and D and Cmd+Backspace do not delete anything, so you can't
lose a photo while cleaning up the menu. The only thing you can't
do for now is move an entry to another category, you need to remove it and add it again there.

## Folders panel

**O** lists the folders the slideshow plays from, with the shuffle switch at the bottom. If a folder has subfolders, it
shows a **[+]** box, which means that they are left out for now. Click the box (or press **Enter**) and it turns to
**[−]**: the folder unfolds into its whole subfolder tree, and all of those subfolders play too. **Enter** (or a click on
[−]) folds it again. Hidden folders are never taken in, and neither are move targets while `exclude_move_targets` is on.

The same collage as in the move folder editor shows here too, with photos from the highlighted folder (and from its
subfolders, if they play). On the two switches at the bottom it takes photos from all the folders. The slideshow waits
until you close the panel, and D, Space and ← → do nothing meanwhile.

What you can do in the panel:

- ↑ ↓ (or a click) pick a row.
- **A** opens the folder dialog. Dropping folders onto the window adds them too.
- **Backspace** removes the folder from the list, but the files stay on disk.
- **S** (or a click on the switch) turns shuffle on and off.
- **E** (or a click on the switch below shuffle) turns *Exclude move targets* on and off. It starts from
  `exclude_move_targets` in the config, and after that your choice is remembered.
- **P** opens the preview of the highlighted folder.
- **Esc** or **O** closes the panel.

Every change applies at once, and when you close the panel, the slideshow continues from the same file if it is still there.

## Preview

**P** (or the **Preview** button) in the folders panel shows all the photos of the highlighted folder as one long
collage that you can scroll. The photos are about as large as in the collage behind the panel, but they are not random
here, they go in the same order as in the folder. It's made for cleaning up: similar photos are usually next to each other, so you scroll,
select the ones you don't need and delete them all at once. If the subfolders of that folder play, their photos are here
too, and on the two switches at the bottom of the panel you get the photos of all the folders. Videos are not included
for now, same as in the collage.

- The wheel or the trackpad scrolls, and the highlight follows the pointer.
- It scrolls horizontally by default. **V** (or the **Scroll Vertically** button) switches to vertical scrolling and **H**
  switches back, and your choice is remembered.
- The arrow keys move the highlight to the closest photo on that side, **Page Up** and **Page Down** jump by about a screen, and **Home** and **End** go to
  the first and the last photo.
- **Space** (or a click) selects the highlighted photo, and the same again takes it out of the selection.
- **D** (or **Cmd+Backspace**) moves the selected photos to the Trash. If nothing is selected, it takes the highlighted one.
- **Cmd+Z** brings back everything that was deleted together, and **Cmd+Shift+Z** deletes it again.
- **Esc** clears the selection, and if there is none, it goes back to the folders panel. **P** goes back right away.

The path and the size in pixels of the highlighted photo are in the bottom-right corner, so you can see which of two
duplicates is the better one. The slideshow waits behind the preview, and deleted photos leave it too.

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

The `[[move]]` entries work until you change the menu in the app (**Shift+M**). After that the app keeps its own list and
**ignores the ones in the config**, so if you edit them later and nothing happens, that's why. To go back to them, just
import the config file in the editor.

The letter in brackets is the hotkey of the entry. It shows underlined, without the brackets, and it may be anywhere in
the name. Russian letters work too. The only thing is that letters must differ within one level of the menu, and if they
clash, the app reports it when it starts.

If the target folder already has a file with the same name, the moved one gets a number: `photo (1).jpg`. Moves between
disks copy the file first and only then delete the original.

## Saved session

The app **never rewrites your config**. Everything it needs to remember goes to `config.state.toml` next to it: the folder
list from the panel, the move menu (if you edited it in the app), autoplay, shuffle, photo time, full screen, the info
line, the photo number and path, the scrolling direction of the preview, and the file on screen. Saved values beat the config, and options given on the command line beat both.
If the last file is gone, the slideshow starts at the file that followed it. `slider -n` ignores the saved session once,
except for the folder list and the move menu.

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

The steps are `wait:MS`, `key:KeyM`, `cmd:KeyZ` (with Cmd/Ctrl), `shift:KeyM`, `type:TEXT` (into a name field, no spaces),
`import:FILE` and `export:FILE` (the move menu, without the file dialog), `move:X,Y`, `click:X,Y`, `drop:PATH` (a folder
dropped onto the window), `snap:NAME` (writes `NAME.ppm`) and `quit`. `SLIDER_MPV_LOG=1` prints mpv's log.
