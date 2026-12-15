# MineVerse Studio

Desktop catalog for your video collection: it indexes video files, grabs thumbnail "scenes" along the timeline,
and lets you tag, rate, cast and search them, mark moments, and play everything in an embedded player.
Your catalog is one password-protected file; nothing is uploaded anywhere.

Written in Rust (egui). A clean-room, functional clone of an existing WPF/.NET application, with extra features
(Moments, view counter, export, MCP server).

## Contents

- [Features](#features)
- [Requirements](#requirements)
- [Build and run](#build-and-run)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [MCP server (AI assistants)](#mcp-server-ai-assistants)
- [Files and settings](#files-and-settings)
- [Project layout](#project-layout)
- [Third-party software and licences](#third-party-software-and-licences)

## Features

### Window layout
- Dockable-style panes: **left group** (tabs at the bottom: Video Catalog, Add Videos, Actors, Moments),
  **centre** Video Scenes, **bottom** Video Player, **right side panes** (Video Details, Keywording, Actions, Cast, Moments).
- Dark theme with the original application's palette and fonts. Panes can be resized; *Window > Reset Current Layout*
  restores the default. Window menu toggles the Video Player and other panes.
- Start page: list of recent catalogs (Open / Browse / New; right click > *Remove from list* forgets one, the file stays).
  Nothing opens automatically.

### Catalogs and security
- **New / Open / Save** a catalog (`.fvc`). The last catalogs are remembered.
- The whole file is encrypted: **AES-256-GCM, key derived with Argon2id** from your password. The decrypted data lives
  only in memory and never touches the disk.
- Saves on *Ctrl+S*, *File > Save*, on close, after indexing, and every 3 minutes (write to a temporary file, then rename).
- *File > Change Password...*. Opening a plain SQLite catalog asks for a password and re-saves it encrypted.
- Only one program can open a catalog at a time (lock file `<catalog>.fvc.lock`).

### Adding videos
- **Add Videos** pane: pick files or a folder, or drag and drop them. Optional subfolders.
- Thumbnail interval: 60 / 120 / 300 s or a custom number of seconds.
- Shared properties for the batch: genre, rating, keywords.
- Background indexing (does not freeze the window): duration and resolution via `ffprobe`, a 320 px JPEG scene every N
  seconds via `ffmpeg`, automatic cover image. Progress bar, cancel, already cataloged files are skipped.
  Indexing runs at below-normal CPU priority so the PC stays responsive.
- Videos cannot be removed while indexing runs.

### Video Catalog
- List (Details) or **Small / Medium / Large icon** view; the choice is saved per catalog.
- Columns: ID, Title, Length, Preview, Path, Rating, Views, Moments, Added, Size, Link. Sortable headers.
- Search box (*Ctrl+F*): title, path, description, keywords, actors. *Sort by* with direction button.
- **Filter Videos** dialog: text (title / description / link / path), genre, rating (below / equal / above), keywords
  (any / all), cast, moment types. Reset button.
- Multi-select: *Ctrl+click*, *Shift+click* range, *Ctrl+A*. Remove, add actor to cast act on the whole selection
  (with a confirmation for more than one video).
- Context menu: play, open folder, remove, and more. *Ctrl+PgUp / Ctrl+PgDn* = previous / next video.
- Status bar: number of videos and total size of the catalog.

### Video Scenes
- Grid of scene thumbnails with a time label; zoom slider; show/hide time.
- Click a scene = play from that time. Search scenes by scene keyword.
- Context menu: *Use image as Video Thumbnail*, *Keywording*, *Use image for New Actor portrait*, *Remove frame(s)*,
  *Play from here*, *Save as* (thumbnail to a file).
- **Add a scene manually** at any time (*Capture* button in the player grabs the current frame).

### Video Details and Keywording
- Title, genre (with an editor for genres), rating, link, description, view count and last viewed.
- Buttons: Play, play in the default player, show in folder, remove from the catalog (the file is kept).
- **Keywording**: tag a video, its scenes, or both; suggestions from all existing keywords.

### Actors and Cast
- Actors pane: search, create, edit (name, link, biography, gender), delete, filter videos by actor.
- Portrait from a file, a scene, drag and drop, or the clipboard (*Ctrl+V*). Without a portrait a silhouette
  (man / woman / neutral) is drawn. A badge shows how many videos the actor is in.
- **Cast** pane: add actors to a video by drag and drop or the menu; several actors at once with *Ctrl+click*.
  *Add Actor* (*Ctrl+Q*) creates an actor from anywhere.

### Embedded video player
- Based on **libvlc** (loaded at runtime from a VLC install or a bundled copy); falls back to `ffplay` when VLC is missing.
- Play / pause, stop, rewind and forward 10 s, seek bar (click or drag, smooth glide), time, volume and mute,
  fullscreen (*F*, *Alt+Enter*, double click; *Esc* exits).
- Capture the current frame as a scene.
- Optional **external player** (*Window > Play in external player*): catalog double click, *Play from here* and
  moments open in the system default player (VLC, mpv, MPC-HC/BE, PotPlayer start at the right position).
- Counts views: +1 when playback of a video starts.

### Moments
Typed intervals of a video (for example "best part", "intro", "mistake"), with colour, glyph or custom icon.
- **File > Moment Types...**: create, edit, reorder, delete types.
- Mark in the player with *I* (start) and *O* (end), or the In / Out buttons, or right click on the video / the strip;
  the New Moment window takes a type (keys 1-9) and a comment.
- **Moment strip** under the seek bar (two lanes), click to jump; right click = Edit / Delete.
- *[* and *]* (or the buttons) jump to the previous / next moment.
- Plates with the moment's type and comment appear over the video while it plays (*Window > Show moments on video*).
- **Moments** side pane (moments of the selected video) and **Moments** left tab (all moments: search, type chips,
  sort, preview, double click plays).
- Filter videos by moment type; "Moments" catalog column.

### Maintenance and export
- **File > Find Duplicates and Missing Files...**: lists missing files and duplicates (same size, same length and same content: a hash of 1 MB from the start, middle and end of the file),
  refreshes stored file sizes, removes ticked videos from the catalog.
- **File > Export Video List...**: all videos to **.xlsx, .csv (UTF-8 with BOM) or .json**; you choose the fields
  (title, actors, tags, path, length, quality, size). Spreadsheet formulas in text are neutralised in CSV.

### Help
- *Help > Keyboard shortcuts* and *Help > About*.

## Requirements

- Windows 10/11, 64-bit (the only verified platform; the code has macOS and Linux branches that are not tested).
- `ffmpeg` and `ffprobe` (and optionally `ffplay`): in `<app folder>\ffmpeg\`, or next to `fvc.exe`, or in `PATH`.
- VLC 3.x 64-bit for the embedded player: `FVC_VLC_DIR`, or `<app folder>\vlc\` (`libvlc.dll`, `libvlccore.dll`,
  `plugins\`), or the installed VLC (`%ProgramFiles%\VideoLAN\VLC`).

## Build and run

```
cargo build --release
target\release\fvc.exe [catalog.fvc] [--mcp-port N]
fvc --mcp catalog.fvc        # stdio MCP server, no window
cargo test --release         # ffmpeg / VLC tests are skipped when the tools are missing
```

Stop the running app before building (the exe is locked).

## Keyboard shortcuts

| Action | Keys |
|---|---|
| New / open / save catalog | Ctrl+N / Ctrl+O / Ctrl+S |
| New actor | Ctrl+Q |
| Add video | Ctrl+Shift+A |
| Previous / next video | Ctrl+PgUp / Ctrl+PgDn |
| Quick search in the catalog | Ctrl+F |
| Select all videos | Ctrl+A |
| Play / pause | Space |
| Back / forward 10 s | Left or A / Right or D |
| Fullscreen / exit | F or Alt+Enter / Esc |
| Moment start / end | I / O |
| Previous / next moment | [ / ] |
| Moment type in the New Moment window | 1 - 9 |
| Delete selected scenes or videos | Delete |

## MCP server (AI assistants)

The catalog can be driven by an AI assistant over the Model Context Protocol, with about 50 tools: search videos,
edit details, keywords, actors, genres, moments, index files, export, play in the window, and more.

- `fvc --mcp <catalog>`: stdio, headless; password in `FVC_PASSWORD`.
- `fvc <catalog> --mcp-port N`: HTTP `127.0.0.1:N/mcp` inside the running window; optional token `FVC_MCP_TOKEN`.
- Local only: foreign `Origin` is refused. The same catalog lock applies.

Full tool list, security notes and examples: [`docs/mcp.md`](docs/mcp.md), [`howto_mcp_connect.md`](howto_mcp_connect.md).

## Files and settings

- Catalog: one encrypted `.fvc` file (SQLite inside, tables compatible with the original application).
- Settings and recent catalogs: `%APPDATA%\MineVerseStudio` (`~/Library/Application Support/MineVerseStudio`,
  `$XDG_CONFIG_HOME` or `~/.config` on other systems).

## Project layout

| Path | Purpose |
|---|---|
| `src/main.rs` | window setup, command line |
| `src/app.rs`, `src/app/` | the whole UI, moments UI, MCP backend, headless UI tests |
| `src/db.rs` | SQLite catalog (in memory), schema and migrations |
| `src/crypt.rs`, `src/lock.rs` | file encryption, catalog lock |
| `src/indexer.rs` | background indexing with ffprobe / ffmpeg |
| `src/vlc.rs` | libvlc player |
| `src/moments.rs`, `src/maintenance.rs`, `src/export.rs` | moments logic, catalog check, export |
| `src/mcp/` | MCP server |
| `process.md` | progress log and TODO list |

## Third-party software and licences

FFmpeg, libvlc (VideoLAN) and the Rust crates keep their own licences. Texts, source links and the compliance checklist
are in [`dist/licenses/`](dist/licenses/NOTICE.md); ship that folder with every build.
