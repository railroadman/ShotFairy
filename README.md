# ShotFairy

ShotFairy is a Windows screenshot tool for sending visual context to AI chats. Capture a region or the whole
screen, mark it up with numbered annotations, and paste the pictures together with a generated prompt that
refers to each numbered mark.

This is a Rust port of the original ShotFairy (WPF / .NET).

## Features

- Global hotkeys for region capture, whole-screen save and starting a new series
- Annotation editor: arrows, lines, rectangles, pen, highlighter, text, blur, crop, eraser and comment pins
- Capture strip that holds the current series and packages it for pasting
- History of past series: edit titles, notes and annotations of a saved series, add or delete details and save
  back into the same series, or reopen a series on the strip
- Light and dark themes, UI in several languages, optional start with Windows

## Build and run

Requires Windows and a recent stable Rust toolchain.

```
cargo build --release
target\release\shotfairy.exe
```

A debug build (`cargo run`) opens a console window next to the app; the release build does not.

## Menu

In the "•••" menu on the strip:

- **Light theme** switches between the light and dark palettes. The choice is stored in `settings.json` (field `Theme`).
- **Start with Windows** adds or removes the `ShotFairy` value in
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- **New series** (folder icon on the strip, the "•••" menu, or Ctrl + Shift + N) moves the current strip to History
  without confirmation and starts an empty series.
- **History…** lists all past series. Series are stored in `%LOCALAPPDATA%\ShotFairy\sessions\` and are not deleted
  automatically.
- **Help: hotkeys…** opens a window with all shortcuts listed below.

The tray icon menu has "Start with Windows" and "Help: hotkeys…" as well.

## Hotkeys

### Global

| Keys | Action |
|---|---|
| Ctrl + Alt + S | New capture (default, can be changed in `settings.json`) |
| Ctrl + Alt + Shift + S | Save the whole screen (off by default) |
| Ctrl + Shift + N | New series (the strip goes to History; can be changed in `settings.json`) |
| Ctrl + V | Paste the prepared package into the target window |

### Editor: tools

| Key | Tool |
|---|---|
| V | Select |
| R | Region |
| A | Arrow |
| L | Line |
| P | Pencil |
| H | Highlight |
| T | Text |
| E | Eraser |
| B | Blur |
| C | Crop |
| N | Add comment |

### Editor: actions

| Keys | Action |
|---|---|
| Ctrl+Z | Undo |
| Ctrl+Y | Redo |
| Enter | Done |
| Ctrl+C | Done |
| Esc | Cancel the capture |
| Delete | Delete the selected annotation |
| Ctrl+mouse wheel | Zoom |
| Mouse wheel | Scroll while zoomed in |
| Shift+mouse wheel | Scroll horizontally |
| Space+drag | Pan the image |

## Not ported yet

- Settings window
- Save-package dialog
- About window
- Onboarding
- Colour picker (eyedropper with loupe)

## Development

```
cargo test --workspace
cargo llvm-cov --workspace --summary-only   # line coverage, needs cargo-llvm-cov
```

The workspace is split into crates:

- `shotfairy-core`: session model, hotkey rules, validation, JSON
- `shotfairy-infra`: settings, session store, history, export files
- `shotfairy-render`: annotation rendering and the editor surface
- `shotfairy-win`: Windows layer (clipboard, capture, hotkeys, tray, sound)
- `shotfairy-app`: session workspace, engine, strip, editor and History windows

Build output is large (several GB with coverage builds). Remove it with `cargo clean` or
`cargo llvm-cov clean --workspace` when needed.
