# MineVerse Studio — Rust clone

Clean-room functional clone of the original application executable
(original: WPF/.NET + AvalonDock, System.Data.SQLite, DirectShow/LAV). Goal: look and behave like the original.
Progress log, reverse-engineering findings and TODO list: `process.md` — read it first, update its Done/TODO when a feature lands.

## Stack
Rust 2021, eframe/egui **0.29** (immediate mode), rusqlite 0.32 (bundled SQLite), rfd (file dialogs),
image 0.25 (jpeg/png), arboard (clipboard images), libloading (libvlc 3.x at runtime), ffmpeg/ffprobe CLI,
serde_json + tiny_http + base64 (MCP server: own JSON-RPC, no SDK).

## MCP server (system design decision — keep in sync)
- `src/mcp/` exposes the catalog as MCP tools: `fvc --mcp <catalog>` (stdio, password in `FVC_PASSWORD`) and
  `fvc <catalog> --mcp-port <N>` (HTTP `127.0.0.1:N/mcp` inside the GUI).
  **Documentation: [`docs/mcp.md`](docs/mcp.md)** (run/connect, security, tool table, Act <-> tool map). Design plan: `plan_mcp.md`.
- Keep `docs/mcp.md` current in the same change as the code: tool added / behaviour changed -> tool table; new or changed
  `Act` -> Act <-> tool map (every `Act` must appear there); changed CLI flags, env vars (`FVC_PASSWORD`, `FVC_MCP_TOKEN`),
  transport, protocol version or security checks -> the Connect / Security sections. A stale doc counts as a bug.
- Every change of user-facing functionality keeps MCP in sync, in the same change:
  - new `Act` variant / new data-changing UI action / new pub `Db` fn used by the UI -> add a tool in `src/mcp/tools.rs`
    (`TOOLS` table) or list it as UI-only with the reason in `docs/mcp.md`;
  - changed behaviour or validation of an `Act` handler -> change the matching tool the same way;
  - new tool -> tests in `src/mcp/tests.rs` (success + error); update the tool table in `docs/mcp.md`.
- Tools reach the app only through `trait mcp::Backend` (`App` in `src/app/mcp_backend.rs`, `Headless` in
  `src/mcp/headless.rs`). Never touch UI fields from `tools.rs`; GUI-only effects = a `Backend` method with a
  `gui_only()` default.
- Mutating tools set `mutates: true` (-> `Backend::after_mutation`: GUI reloads, headless saves). Deleting tools set `destructive: true`.
- Tool and argument names are public API: never rename or remove, only add optional arguments.
- Nothing may print to stdout on the `--mcp` path (stdout is the protocol); use `eprintln!`.
- The catalog is locked (`src/lock.rs`, `<catalog>.fvc.lock`) while open in either mode.

## Build / run / test
- `cargo build --release` -> `target\release\fvc.exe [catalog.fvc] [--mcp-port N]`, or `fvc --mcp catalog.fvc` (stdio MCP)
- `cargo test --release` (ffmpeg-dependent MCP / indexing tests print "skipped" when ffmpeg is missing; `index_generated_clip` / `indexes_dropped_video_with_size` need ffmpeg in PATH,
  `decodes_frames` needs VLC). Coverage: `cargo llvm-cov --release --summary-only` (~87% lines).
- Headless UI tests: `src/app/ui_tests.rs` `Harness` runs `App::frame` on a bare `egui::Context`, finds widgets by
  AccessKit label (`click("OK")`, `click_role(.., Role::Label)` for links) and sends synthetic events. Custom-painted
  widgets need `response.widget_info(..)` to be findable. Tests never call rfd dialogs, VLC playback, open/show-in-folder.
  `config_file()` points to a per-thread temp file under `cfg(test)`.
- Build fails with `failed to remove file ...fvc.exe` when the app is running: ask the user to close it.
- Runtime: `ffmpeg`/`ffprobe` in `<exe dir>/ffmpeg/` (or `<exe dir>/`), else PATH; VLC 3.x 64-bit (`FVC_VLC_DIR`, `<exe dir>/vlc`, then the OS install:
  `%ProgramFiles%\VideoLAN\VLC`, `/Applications/VLC.app/Contents/MacOS`, `/usr/lib/...` for `libvlc.so.5`), else `ffplay` fallback.
- Settings / recent catalogs: `<config dir>/MineVerseStudio` (`%APPDATA%`, `~/Library/Application Support`,
  `$XDG_CONFIG_HOME` or `~/.config`).
- Cross-platform: keep OS-specific code behind `#[cfg(windows)]` / `#[cfg(target_os = "macos")]` / `#[cfg(not(any(..)))]`
  (open/show-in-folder helpers, VLC lookup, fonts, config dir). Only Windows builds are verified.
- Bash tool here collapses `\\` to `\` inside commands/heredocs: edit text containing backslashes with Edit, not inline Python.

## Layout of the code
- `src/main.rs` — window setup, CLI args (catalog, `--mcp-port`, `--mcp`).
- `src/mcp/` — MCP server: `protocol.rs` (JSON-RPC), `tools.rs` (tool table + argument helpers), `headless.rs` (stdio backend),
  `stdio.rs`, `http.rs` (tiny_http, forwards requests to the UI thread), `tests.rs`. GUI backend: `src/app/mcp_backend.rs`.
- `src/lock.rs` — exclusive lock of the open catalog file.
- `src/app.rs` — whole UI (`App`). Panes: left group (`Tab::ALL`: Video Catalog / Add Videos / Actors / Moments), centre Video Scenes,
  bottom Video Player, right side panes (`Side::ALL`: Video Details / Keywording / Actions / Cast / Moments), dialogs (Filter, Add/Edit Actor,
  Genres, Moment Types, Duplicates and Missing Files, New catalog, About). `App::frame` = one frame (`update` calls it).
- Moments (clone-only, plan/history in `plan_moments.md`): typed intervals of videos, tables `MomentType` / `Moment`.
  `src/moments.rs` — pure logic (lanes, prev/next/at, `parse_time`, glyph palette, `type_icon_png`, new-type defaults).
  `src/app/moments.rs` — all Moments UI (`impl App`): Moment Types dialog, `moment_icon` (use it for every type icon),
  player strip (`moment_strip`), I / O / `[` `]`, New / Edit Moment window (`MomentPopup`), Moments pane and tab, `apply_moment*`.
  `App::moments` = moments of the video **in the player** (`sync_moments`); `video_moments` = of the selected video.
- `src/export.rs` — File > Export Video List: videos + chosen fields -> .xlsx (`rust_xlsxwriter`) / .csv (UTF-8 BOM) / .json.
- `src/maintenance.rs` — catalog check: missing files, duplicates (same size + length), refreshes `FileSize`.
- `src/db.rs` — `Db` over SQLite; schema copied from the original (`VideoCatalogService.dll`). Keep table/column names
  original-compatible; migrations run in `Db::init`. Default genres seeded when `Genre` is empty.
  The app's catalog lives **in memory** (shared memdb `file:/fvc-..?vfs=memdb`, `Db::load_memory`); the indexer thread
  opens a second connection via `Db::uri`. `Db::image()` serializes it for saving. `Db::open(path)` is test-only.
- `src/crypt.rs` — catalog file = `FVCENC1\0 | salt | nonce | AES-256-GCM(SQLite image)`, key via Argon2id.
  Plaintext never touches the disk. Saved on Ctrl+S / File > Save, on close, after indexing, autosave every 3 min
  (`App::save_catalog`: write `.fvc.tmp`, then rename). Opening a plain SQLite catalog asks for a password and re-saves it encrypted.
- `src/indexer.rs` — background thread: ffprobe duration, ffmpeg frame grabs -> `Thumbnail` rows, progress via `Msg` channel.
- `src/vlc.rs` — libvlc player, video callbacks -> egui texture. Seeks reopen media with `:start-time` (libvlc `set_time` hangs on some WebM).
- `src/theme.rs` — original palette/fonts, `section`, `tile`, `pane_title`, tabs, buttons. Use these, not ad-hoc styling.

## Conventions
- UI events: widgets push `Act` variants into `acts: Vec<Act>`; `App::apply_one` performs them after the frame
  (DB writes, reloads). Don't mutate DB from inside UI closures.
- After DB changes call the matching reload: `reload_lists` (tags/genres/actors), `reload_video_meta` (tags/cast of
  selected video), `refresh_videos` (catalog list). Texture caches: `covers`, `portraits` — remove the id when an image changes.
- Errors: return `anyhow::Result` from `apply_one`; they surface in the status bar. No panics on user data.
- Colours: `theme::LIME` (#B1FF02) = selection border (scene tiles, actor tiles, selected catalog row);
  `theme::SELECT` (#798DA4) = selection fill. Original colours live in `process.md`.
- Match the original's wording for labels/tooltips (strings come from the original BAML/exe).
- Files use **CRLF** line endings — preserve them on edit.

## egui 0.29 pitfalls (already hit)
- `ui.with_layout(right_to_left(..))` in a vertical parent takes **all remaining height** — use
  `allocate_ui_with_layout(Vec2::new(w, h), ..)` for a button row, or widgets below vanish (broke the Cast drop zone)
  and resizable windows grow every frame (broke Filter Videos; `filter_window_keeps_its_size` guards it).
- memdb can't open WAL databases: `load_memory_from_file` resets header bytes 18/19 to 1 before loading.
- `ui.dnd_drag_source` puts a drag-only widget on top and swallows clicks. For click + drag use
  `response.interact(Sense::click_and_drag())` + `response.dnd_set_drag_payload(..)`.
- Ctrl+V with an image in the clipboard sends no `Event::Paste`; only the V key release arrives. Read the image via arboard.
- Panels: give resizable panels `max_width`/`max_height` from `ctx.available_rect()` so the centre keeps `MIN_CENTER`.
- Panels widen to fit content: a row a few px too wide made the left pane grow every frame (Medium icons). Pane
  content runs inside `confined(..)` (clipped, never widens the pane); `layout_never_changes_by_itself` guards it.
- DnD/UI bugs: reproduce them with the `Harness` in `src/app/ui_tests.rs`. A double click needs >0.6 s since the
  previous click, otherwise egui counts a triple click.

## Reverse engineering the original
- Tutorial screenshots: `<original app dir>\tutorial\img\*.png`, docs `tutorial\*.htm`.
- UI strings: `strings -el <original>.exe`; SQL/schema: `strings -el VideoCatalogService.dll`.
- Original catalogs may be encrypted (System.Data.SQLite RC4) and can't be opened by plain SQLite.
