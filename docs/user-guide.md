# greycard user guide

greycard is a raw photo editor for Linux, macOS and Windows. This page
gets you installed and started; the chapters below cover each part of
the editor.

It is a test build, so some things are missing. When a picture looks
wrong, or the editor does something you didn't
expect, please [report it](#reporting-a-problem).

## System requirements

### The editor

Opening, culling, developing, and exporting.

| | Minimum | Recommended |
|---|---|---|
| **Operating system** | Linux with glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Linux Mint 21, or later), and 2.38 for the AI features (Ubuntu 24.04, Fedora 39, Debian 13); macOS 13.4 or newer; Windows 10 or newer, 64-bit | The same |
| **Processor** | Any 64-bit Intel or AMD processor; Apple silicon or an Intel Mac; Windows on ARM; ARM64 Linux | The same; for the AI features, see below |
| **Graphics** | None: greycard draws in software and develops on the CPU, slowly | A GPU with Vulkan (Linux, Windows) or Metal (Mac) |
| **Memory** | 8 GB | 16 GB |
| **Graphics memory** | 4 GB, with fallbacks | 8 GB |
| **Disk** | 1 GB | 10 GB |

- **Without a GPU** greycard still opens, and says so in the status
  line at the start, once more after the first develop, and in the
  log. A 24 MP frame takes about 14 s on a 2012 quad-core.
- **On Linux**, the tarball and the AppImage both need glibc 2.35.
  The learned denoiser, the AI masks, and the generative remove need
  2.38, the floor of the runtime under them; on an older system the
  rest of the editor works without them.
- **On a Mac**, the Intel build is newer than the Apple silicon one.
  A Mac's graphics memory is its memory.
- **On Windows on ARM**, take the `aarch64-windows` files. It is a new
  build and not yet tried on a real machine.
- **On ARM64 Linux**, take the `aarch64-linux` tarball or the
  `linux-aarch64` AppImage. The AI features run on the CPU alone, and
  the generative remove is greyed. It is a new build and not yet tried
  on a real machine.
- **A 4 GB card** develops; when it runs short, greycard lets go of
  what it can make again.
- **The disk** holds the program (under 200 MB unpacked) and its
  caches: thumbnails up to 300 MB, and previews of your library's
  frames up to 8 GB, about 0.5 MB a frame. Both limits are in
  [Settings](guide/settings.md#thumbnails).

### AI features

The learned denoiser, the learned masks, and the two removes download
their models the first time you use them. Each needs this beyond the
editor:

| Feature | Graphics memory, or the CPU | Download | Not available |
|---|---|---|---|
| **Learned denoiser** | 2 to 5 GB; a smaller card runs it in smaller pieces, slower. Without a GPU, on the CPU, slower again | 5 to 20 MB a tier, as much again for X-Trans raws, and up to 8 GB of saved results | |
| **Learned masks** | Sky 0.8 GiB, Object 2.5, People 4.4, Subject and Background 5.9, and an Object with **Fine edges** on runs Subject's model too; a card short of it runs the mask on the CPU. There a People shape takes several seconds, an iris about thirty | Sky 96 MB, Subject 114 MB, Object 184 MB, People 1.04 GB, Depth 1.34 GB (669 MB more on a Mac) | |
| **Patch fill** (the eraser) | 2 GB, or on the CPU about 3.5 GB of memory | 210 MB | |
| **Generative remove** | 6.3 GiB, and 16-bit floats in shaders: on NVIDIA, a GTX 16 or RTX 20 series card or newer | 5.5 GB, and 390 MB for **Fast** | Intel Macs, Windows on ARM, ARM64 Linux, machines without a GPU, and older NVIDIA cards |

- **The processor.** The AI features run on ONNX Runtime. The copy
  that comes with greycard needs AVX2: most Intel Core processors from
  2013 on, and AMD's from 2015 on. On an older one, and on Windows on
  ARM, greycard offers Microsoft's runtime instead (a 139 MB
  download, of which about 24 MB is kept on Linux and 16 MB on
  Windows) and runs the models on the CPU alone,
  slower ([On an older processor](guide/masks.md#on-an-older-processor),
  [On Windows on ARM](guide/masks.md#on-windows-on-arm)).
- **On an Intel Mac**, the denoiser and the Sky mask run through Core
  ML; Subject, Background, Object, People, and the patch fill run on
  the CPU alone ([On an Intel Mac](guide/masks.md#on-an-intel-mac)).
- **Every model** at once is about 9 GB, 5.9 of it the generative
  remove. With them and full caches, plan on 26 GB.

## Before you start

- **Raw files.** Tested with Canon, Fujifilm GFX and X-Trans, Sony,
  Panasonic, Nikon, Olympus and OM System, Pentax, Leica, Ricoh,
  Samsung, Hasselblad X2D 100C, and GoPro HERO9 Black raws.
  Nikon's High Efficiency raws (TicoRAW) don't open yet; only a build
  from source with the `nikon-he` feature reads them
  ([building.md](building.md)). Canon CRW raws open, without their date
  or ISO.
- **HEIC and HEIF.** They open on a Mac, and on Linux and Windows with
  libheif installed. A PQ or HLG (HDR) one does not.
- **Large pictures.** A JPEG, PNG, or TIFF of more than 500 megapixels
  is refused.
- **Copies or a backup.** greycard never changes a raw file, but it is
  a test build.
- **On Linux, a file chooser.** greycard asks the desktop's file
  chooser portal, which GNOME, KDE and most desktops run. On a window
  manager such as i3 started without one, install `zenity` (or
  `kdialog`) and greycard uses it instead, or run the session under
  `dbus-run-session` with `xdg-desktop-portal` and
  `xdg-desktop-portal-gtk` installed. A folder named on the command
  line, `greycard-ui ~/Pictures/shoot`, opens without either.

## Installing

Download the file for your system from the
[releases page](https://github.com/jessolmstead/greycard/releases).

- **Linux:** unpack the `.tar.gz` and run `sh install.sh` in its
  folder. `sh uninstall.sh` removes it.
- **Linux, without installing:** `greycard-<version>-linux-x86_64.AppImage`
  (`-linux-aarch64` on ARM64) is the editor in one file, nothing to
  unpack. Make it executable (`chmod +x`) and run it, with a folder or
  a raw after it if you like;
  `--cli` first runs the command line, `greycard`, instead. It needs
  FUSE, which most desktops have; where it is missing, as in many
  containers, add `--appimage-extract-and-run`. It puts nothing in your
  menus or Open with unless your launcher takes in AppImages itself.
  Its settings, cache, and downloaded models are the same ones an
  installed copy uses, so the two can be swapped. It needs the same
  glibc as the tarball ([System requirements](#system-requirements)).
- **macOS:** open `greycard-<version>-aarch64-macos.dmg`, or
  `-x86_64-macos.dmg` on an Intel Mac, and drag greycard onto
  Applications. The app is signed and notarized, so it
  opens with one question the first time. For the `greycard` command
  too, take the `.tar.gz` instead and run `sh install.sh`;
  [testing-on-a-mac.md](testing-on-a-mac.md) has both step by step.
  With [Homebrew](https://brew.sh), `brew install --cask greycard`
  installs the app and the command, and `brew upgrade` keeps it
  current; a new version reaches Homebrew a little after its release.
- **Windows:** run `greycard-<version>-x86_64-windows-setup.exe`, or
  `-aarch64-windows-setup.exe` on Windows on ARM. It installs for you
  alone, without asking for an administrator: the Start Menu entry,
  `greycard` on your Path, and greycard in **Open with** for raws. If
  Windows warns about an unknown publisher, click **More info**, then
  **Run anyway**. Remove it from **Settings > Apps > Installed apps**.
  Your settings, presets, and downloaded models stay either way.
- **Windows, without installing:** take
  `greycard-<version>-x86_64-windows.zip` (or `-aarch64-windows.zip`),
  unpack it anywhere, and run `bin\greycard-ui.exe`.

To check a download, put the release's `SHA256SUMS` beside it and run
`sha256sum -c SHA256SUMS --ignore-missing` there (`shasum -a 256 -c
SHA256SUMS` on a Mac).

Releases after 0.14.1 also carry a signed record that greycard's own
release workflow made each file. To check it, use a current
[GitHub CLI](https://cli.github.com), signed in:

```
gh attestation verify <file> --repo jessolmstead/greycard --signer-workflow jessolmstead/greycard/.github/workflows/release.yml
```

## The basics

1. **Open a folder** with **Ctrl+O** or **Open folder...**. The
   filmstrip along the bottom holds the folder's frames.
2. **Browse** with the arrow keys. **Library** and **Develop** in the
   left strip (or **G** and **D**) switch between browsing/culling and
   editing. Double-click a tile or press **E** in the grid to
   open the Loupe, for culling. You see the camera's own preview first;
   greycard's develop replaces it a moment later.
3. **Edit** using the right tool strip in Develop: **Edit**, **Crop**,
   **Masks**, **Retouch**, **Effects**, **Film**, and **Info** at the
   bottom.
4. **Export** with the **Export** button at the right of the top bar,
   or **Ctrl+Shift+E**.

The window has a top bar, a strip at each side, a panel beside each,
and the filmstrip along the bottom. Hide any of them to give the
picture its room, or all at once with **Tab** ([Making room for the
picture](guide/library.md#making-room-for-the-picture)).

Your edits are saved as you go, in a `.gcd` file beside each raw. Copy
those along with the raws to move a shoot.

Work that takes a while (an export, an import, a backup, a merge, a
model download, the library's index, the masks of frames you pasted
onto) runs in the background as a **job**. While there are jobs, the right of the top bar says what the
first one is doing, such as "Exporting" or "Indexing", with how many
more run or wait beside it, and a ring that fills as the work goes and
turns while it can't say how far it is. Click it for the jobs list:
each job's name, where it has got, and a bar. A square stops a job
that can stop. A job waiting for another to finish, such as a second
merge, or for the open frame to be closed, as the masks of other
frames do, is dimmed until it starts; a waiting index pass can be taken
off with its **×**. A finished job leaves the list a few seconds
later. A job where something did not go turns the ring and its words
red, and stays on the list until its **×** dismisses it.

### The menu bar

The menu bar holds the main commands, under **File**, **Edit**,
**Frame**, **View**, and **Help**. It shows the shortcuts that use
**Ctrl**, **Alt**, or ⌘, and, except on a Mac, **Tab** and the function
keys; **Keys** in the **Help** menu lists them all. What does not apply
just then is greyed. On a Mac it is at the top of the screen, with
**Settings** and **Quit** under **greycard**, and on Windows at the top
of the window. On Linux it stays hidden: tap **Alt** to show it for one
pick, or press **Ctrl+M** to keep it there.

### What greycard tells you

A finished action, such as an export canceled, says so for a few
seconds at the bottom of the window, as a rating, a flag, or a label
does. The status line keeps what lasts: what is under way, and
warnings.

If the graphics card fails, greycard saves, starts again without it,
and says so in a line at the top of the view. **Attempt to re-enable GPU**
starts it once more on the card.

### Text size

The window opens no taller than your screen, so on a 13 or 14 inch
laptop the buttons of a menu such as Export stay in reach.

Text and controls too small? **Scale**, under **Interface** in
**Settings** (**Ctrl+,**), makes them up to three times the size, from the
next start ([Scale](guide/settings.md#scale)).

## The chapters

Working with your frames:

- [Folders and the library](guide/library.md): opening folders, library
  roots, the folder tree, the filter and saved filters, sorting,
  collections, a raw's camera JPEG, where edits are kept, RawTherapee
  profiles
- [Importing](guide/import.md): from a card, a folder where it is, or
  a Lightroom Classic catalog
- [Culling and rating](guide/culling.md): ratings, flags, labels,
  the lightbox, stacks, rejects and deleting
- [Archives and backup](guide/archives.md): a NAS or a big drive as
  the long-term copy, back up and bring back, and
  [working on two computers](guide/archives.md#working-on-two-computers),
  such as a laptop and a desktop, with edits synced through it

Editing:

- [The Edit, Effects, and Film tabs](guide/develop.md): every section
  of the panel, from the look to film stocks and scanned negatives
- [Crop and retouch](guide/crop-and-retouch.md)
- [Masks](guide/masks.md), including Quick Brushes
- [Scopes and color](guide/scopes-and-color.md)
- [Presets, history and several frames](guide/presets-and-history.md):
  presets, snapshots, the history, versions of a frame, sync and paste
- [Fitting your camera's look](guide/camera-match.md)
- [Merging frames](guide/merge.md): HDR, panorama and focus stack

Finishing and reference:

- [Exporting](guide/export.md)
- [Settings](guide/settings.md)
- [The preset format](guide/preset-format.md): the `.gcp` JSON reference

## Keys

Press **?** in the editor, or choose **Keys (?)** from the **Help**
(**?**) menu at the right of the top bar, for these in the Keys menu,
which you can search. It is made from the table the editor reads its
keys from, so it always matches the build you have. The **Help** menu
also opens this guide and the bug form.

To change a key, open **Settings** (Ctrl+,) and choose **Keys**:
click an action's key, then press the new one, modifiers and all;
**Esc** keeps the old. The grid's stack key follows the soft proof's
(S). The frame step (← →), the way back and forward (Alt+← →), and
the turn ([ ]) are a key each way; the step's Shift form follows its
keys, and the step moved is the Loupe's: the grid and the lightbox
keep the arrows unless you put something else on them. Pick (P),
reject (X), and unflag (U) each have a key, and their Shift forms
follow in every view, so Pick moved to L takes Shift+L too; an action
you had already put on one of those letters keeps it, and the flag
then works with Shift until you give it another key. Each rating (0 to
5) and each of the four labels (6 to 9) has a key too, with no Shift
form. With a brush or a repair in hand the brackets size it
wherever the turn is bound. Redo has two keys, Ctrl+Shift+Z and
Ctrl+Y; moved, it has only its new key, which may be one of the two,
and both come back when it is set to Ctrl+Shift+Z again or on
**Reset to defaults**. The
other lines with more than one key (the up and down arrows, + −, F6 to
F8, and the filter's),
**Enter**, **Tab**, and **F11** cannot be moved, but an action can
take one; **Delete** or **Backspace** alone, while a key listens,
means None; a focused slider keeps its own keys. **Esc** cannot be
taken. A key that does two things says so in red; of two actions,
the one you moved there gets the press, and of two both moved there
or both by default, the higher in the list; an action moved onto a
moved step's or flag's Shift form gets it. **Reset to defaults** puts
every key back. The tables below are the defaults; the Keys menu
shows your own.

### Moving around

| Key | Does |
|---|---|
| ← → | Previous or next frame |
| Shift+← → | Previous or next frame, added to the selection |
| ↑ ↓ | In the grid, the frame above or below (with Shift, added) |
| ↓ | In Compare, swap the pinned frame with the one beside it |
| ↑ | In Compare, pin the frame on the right in place of the left one, and bring in the next |
| Home, End | The first or the last frame (with Shift, added) |
| Alt+← → | Back or forward through the screens shown |
| Ctrl+A | Select every frame shown |
| Ctrl+click | Add a frame to the selection, or take it out |
| Shift+click | Select every frame from the open one to this one (with Ctrl, added) |
| Alt+wheel | In the Loupe, Compare, and Develop, previous or next frame (with Shift, added) |
| Alt+side buttons | In the Loupe, Compare, and Develop, previous or next frame (with Shift, added) |

**Alt+←** and **Alt+→**, the two arrows at the left of the top bar,
**Back** and **Forward** in the **View** menu, or a mouse's back and
forward buttons go back and forward through the screens you have
seen, like a browser's. A screen is a
folder or collection, a module, and the module's view. For example,
back from Develop returns to the grid you opened it from, and back
again returns to the folder before. Changing a tool, a frame, or a
filter does not count as a new screen. To have the mouse's buttons
move between frames in the Loupe and Compare instead, set **Mouse side
buttons in Loupe and Compare views** in Settings to **Previous or next
frame**. Whatever it is set to, **Alt** with the side buttons, or
with the wheel over the picture, moves between frames in the Loupe,
Compare, and Develop (Alt is Option on a Mac).

### Views

| Key | Does |
|---|---|
| G | Library's grid, and back to the Loupe |
| E | In Library, the Loupe on one frame; in Develop, the Edit tab |
| D | Develop: the Loupe with the edit panel |
| Ctrl+1 or Ctrl+Alt+1 | Library, as it was left: the grid, the Loupe, or Compare |
| Ctrl+2 or Ctrl+Alt+2 | Develop, on the open frame |
| I | Info: the frame's metadata, and back |
| L | The lightbox, and back |
| V | In Compare, two or four frames side by side |
| Enter | Open the frame chosen in the grid or the lightbox; from the Loupe, Develop |
| + − | Bigger or smaller tiles in the grid; fewer or more across the lightbox; in the Loupe and Develop, zoom in or out |
| Tab | Hide the panels, the filmstrip, the top bar, and the side strips, and bring them back (in the lightbox, the left panel). Click the handle left on an edge to bring back what was there |
| F5 | Toggle the top bar alone |
| F6, F7, F8 | Toggle the filmstrip, the left panel, or the right panel alone |
| F9 | Toggle the side strips alone |
| Alt, Ctrl+M | On Linux, show the menu bar for one pick; keep it shown or hidden |
| F11 | Full screen, and back (on a Mac, the window's green button) |
| Space | Fit (or fill) or 1:1, where the camera focused when the raw says |
| Z | Fit (or fill) or 3:1, the same way |
| F | A mat of the canvas around the picture at Fit, or none |
| Shift+L | The next canvas: black, the three greys, or white |
| Ctrl+B | A white canvas, and back to the one before |
| Ctrl+Shift+B | A black canvas, and back to the one before |
| J | In the Loupe, shadow and highlight clipping warnings; in the lightbox, the ratings, flags, and labels on the tiles |
| Shift+J | In the Loupe, focus peaking: the sharpest parts painted over the picture |
| Shift+I | In Develop, fold or show the frame details and scopes |
| S | Soft proof (in the grid, a stack: below) |

**Ctrl+wheel** over the grid changes the tile size as **+** and **−**
do.

In Compare, zoom or pan with **Shift** held to move the open frame
alone; the other tiles keep their view.

With a repair or a mask's shape in hand, **Space** or **Shift** held
with a drag moves the picture; a tap of **Space** still zooms.

### Rating and sorting

| Key | Does |
|---|---|
| 1 to 5 | 1 to 5 stars, a key each |
| 0 | No stars |
| P | Pick |
| X | Reject |
| U | Unflag |
| Shift+P, Shift+X, Shift+U | Pick, reject, unflag |
| 6, 7, 8, 9 | Red, yellow, green, or blue label (again to clear) |
| [ ] | Turn the frame a quarter left or right; not part of the edit |
| B | Add the selected frames to a collection, or take them out |
| Ctrl+G | Stack the selected frames |
| Ctrl+Shift+G | Unstack them |
| S, Shift+S | In the grid, open or close a stack; make the frame its top |
| Shift+[ Shift+] | In the grid, move the frame up or down in its stack |
| Ctrl+' | New version of the frame |
| Delete | Delete the selected frames, after a confirmation |

### Editing

| Key | Does |
|---|---|
| Ctrl+Z | Undo |
| Ctrl+Shift+Z or Ctrl+Y | Redo |
| Ctrl+C | Copy the open frame's settings |
| Ctrl+V | Paste them onto the selected frames |
| Ctrl+Shift+S | Sync the selected frames to the open one |
| C or R | Crop, and Done; in Library, Compare with the open frame pinned, and in Compare, unpin or pin it |
| V | In Develop, black and white on and off |
| H or Q | Retouch: heal, clone, and fill, and back |
| Shift+E | Effects: vignette, grain, bloom, halation, diffusion, and lens blur, and back |
| Shift+F | Film: the negative and the paper it is printed on, and back |
| W | White balance from a neutral patch: the pipette |
| M | Show or hide the Masks tab |
| Shift+M | New mask with a Radial, placed by the next drag |
| Delete | On the Masks tab, remove the selected shape or mask |
| Ctrl+I | On the Masks tab, invert the selected shape or mask |
| [ ] | Brush size, smaller and bigger |
| Shift+[ Shift+] | Brush feather, less and more |
| Ctrl+[ Ctrl+] | Brush opacity, less and more |
| O | Show the mask; in the crop, the next guide over it |
| Shift+O | In the crop, turn the golden spiral or the triangles |
| \ | Show the frame as it was, and back; in Compare, open the pinned frame or the one beside it |
| Y | Show the Original beside the edit, and back |
| Shift+Y | Side by side or split |
| ↑ ↓ ← →, + − | Nudge the focused slider, or its typed value with ↑ ↓; Shift on an arrow for more, Ctrl on the slider for less, and Shift on a drag for finer |
| Wheel | Nudge the focused slider, any slider with Shift; Ctrl for finer steps |
| Alt+drag | On a tone slider, Dehaze, or the histogram, show what clips |
| , . | The previous or the next slider |
| Tab, Shift+Tab | In a slider's typed value, the next or the previous one |

### Files, menus, and help

| Key | Does |
|---|---|
| Ctrl+F or / | Type in the filter, which also narrows by rating, flag, label, or metadata |
| Ctrl+O | Open a folder |
| Ctrl+Shift+I | Import from a card |
| Ctrl+Shift+E | Export |
| Ctrl+E | Export with the last settings |
| Ctrl+, | Settings |
| Ctrl+Q | Quit, on Linux and Windows |
| ? | The Keys menu |
| Esc | Close a menu, put a tool down, leave the crop, let go of a set, or go back to one frame |

In the filter's text field, **Esc** clears the text and gives the keys
back to the frames.

On a Mac, Ctrl is ⌘, and the Keys menu says Cmd (⌘C, ⌘V, ⌘Z,
⌘+click). Control+click is a right-click, and delete (⌫) deletes, after
asking.

## Known rough edges

- The default look and the tone sliders don't match Lightroom's feel
  yet. Highlights and Whites came closer in 0.7; tell us when a frame
  looks too dark, too flat or odd in a way you can name.
- The high-quality denoisers are slow, taking tens of seconds on a
  large frame.
- On a Mac, double-clicking a raw or a `.gcd` in Finder launches
  greycard but does not open that file.

## Reporting a problem

Choose **Report a problem...** from the **Help** (**?**) menu at the
right of the top bar. It opens
the bug form in your browser with the version, OS and GPU already
filled in, and it shows the log file in your file manager so you can
drag it into the form. In the report, include:

1. What you did and what you expected, in a sentence each.
2. The log. The three runs before are kept as `greycard-ui-1.log`
   (the latest), `greycard-ui-2.log`, and `greycard-ui-3.log`.
3. The raw file and the camera model, if a picture renders wrong. This
   is the most useful report you can send.

If the form doesn't work, the logs are here:

| System | Log folder |
|---|---|
| Linux | `~/.local/state/greycard` |
| macOS | `~/Library/Logs/greycard` |
| Windows | `%LOCALAPPDATA%\greycard\logs` |

