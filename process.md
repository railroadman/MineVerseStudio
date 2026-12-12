# MineVerse Studio – Rust clone: progress

Target: clean-room functional clone of the original application executable
(original = WPF/.NET, SQLite via System.Data.SQLite, DirectShow + LAV Filters for decoding).
Clone stack: Rust + eframe/egui 0.29, rusqlite 0.32 (bundled SQLite), ffmpeg/ffprobe/ffplay CLI, rfd dialogs.

Build: `cargo build --release` -> `target\release\fvc.exe [catalog.fvc]`
Tests: `cargo test --release` (5 tests, incl. end-to-end ffmpeg indexing)
Runtime requirement: `ffmpeg`, `ffprobe` in PATH; VLC 3.x 64-bit installed (embedded player).
VLC lookup: `FVC_VLC_DIR` env, `<exe dir>\vlc`, `%ProgramFiles%\VideoLAN\VLC`. Without VLC -> fallback to `ffplay`.

## Reverse engineering findings
- Original UI (from `tutorial\*.htm` + screenshots): panes Video Catalog / Add Videos / Actors,
  Video Scenes grid (thumb + hh:mm:ss), Video Player (play, fullscreen, capture frame),
  Video Details, Keywording (video + scene tags), Cast, Filter dialog (AND filter), Archive media.
- Add Videos workflow: 1) drop files/folder (+subfolders) 2) thumb interval 3) shared properties 4) index.
- DB schema extracted from `VideoCatalogService.dll` strings: VideoFile, Genre, Thumbnail (+Width/Height),
  Tags, TaggedVideos, TaggedThumbnails, Actor, Cast, ActorTags, TaggedActors, CompanionImage,
  ActorCompanionImage, CoverImages, Archive, ArchivedVideo, Settings.
- Original connection string: `Password={1};Compress=True` -> original catalogs may be encrypted (RC4,
  System.Data.SQLite legacy). Plain SQLite cannot open those.
- Exact CREATE TABLE statements found as UTF-16 user strings in `VideoCatalogService.dll`; clone schema now matches.
  Scene time = `Thumbnail.FrameTimeMS` (real, ms) + `FrameNo` (UNIQUE per video). Clone sets FrameNo = round(ms).
  Older clone catalogs (`TimeSeconds`) are migrated on open.
- Default genres (seeded on new catalog, ID order): Not set, Action, Adventure, ... Western, xxx.
- UI from original exe resources BAML (extracted to scratchpad, strings only):
  default AvalonDock layout = left pane group 400px (Video Catalog / Video Wall / Scene Search / Add Videos / Actors /
  Attract* / File Organizer, tabs at bottom), document pane "Video" (scenes), bottom pane 300px (Video Player,
  Companion Images), right auto-hide side (Video Details, Documentation, Keywording, Actions, Cast).
  Colours: window #535353, inner panel #464646, rows #3c3c3c/#2c2c2c, selection #798da4, header #908e8e,
  scene highlight #ccb1ff02, time label bg #a0ffffff text #626262 Arial.
  Filter dialog: Content (Title/Description/Link OR, File path; AND Genre; AND Rating Below/Equal/Above),
  Keywords (Any/All), Cast, Archive. Shortcuts: Ctrl+N/O/Q, Ctrl+Shift+A, Ctrl+PgUp/PgDn, Alt+Enter, Esc, Del.

## Done
- [x] Project skeleton, Cargo.toml, release build
- [x] Catalog DB (`src/db.rs`) with original-compatible table/column names, WAL
- [x] New / Open catalog (.fvc), last catalog remembered (`%APPDATA%\MineVerseStudio`), CLI arg
- [x] Add Videos pane: File/Folder pickers, drag'n drop, include subfolders, interval, shared tags/genre/rating
- [x] Background indexer (`src/indexer.rs`): ffprobe duration, ffmpeg frame grab every N s (320px JPEG),
      cover image, progress, cancel, skip already cataloged
- [x] Video Catalog list: cover, title, length, rating, size; search (title/path/description/tag/actor); sort
- [x] Filter dialog: text, min rating, genre, keywords (AND), actors (AND)
- [x] Video Scenes grid: size slider, scene-keyword search, click = play from time (ffplay)
- [x] Scene context menu: play, keywords, set cover, new actor from scene, use as portrait, remove
- [x] Add scene manually at hh:mm:ss
- [x] Video Details: title, genre (+new), rating, link, description, save, play, default player, show in folder, remove
- [x] Keywording: video tags add/remove, quick-add from all keywords; scene tags dialog
- [x] Actors pane: list/search, create, edit (name, link, bio), portrait from file/scene, delete, filter by actor
- [x] Cast: add/remove actors for a video
- [x] Dark theme
- [x] Unit tests + e2e indexing test
- [x] Embedded video player (`src/vlc.rs`): libvlc 3 loaded at runtime (libloading), video callbacks -> egui texture,
      audio by VLC. Player pane above scenes (resizable), Play/Pause, Stop, seek bar, time, volume, mute,
      Fullscreen (double-click video / F / Esc), Space play-pause, Left/Right -/+10 s,
      Capture = current frame saved as new scene, scene click seeks in loaded video, View > Video player toggle
- [x] Player test: decode frames, start-time, seek (`vlc::tests::decodes_frames`)
- [x] Searchable dropdowns: `theme::search_combo` (type to filter, Enter picks the first match) for Genre (Details, Filter, Shared),
      Sort by, catalog view and rating comparison pickers
- [x] Player seek bar: click / drag / rewind / forward glide from the current position to the target; the bar no longer
      jumps to 0 while the reopened video is still opening
- [x] Help > Keyboard shortcuts: read-only list of current shortcuts (not rebindable yet)

- [x] UI restyled to original (`src/theme.rs`): Arial, original palette, pane title bars, bottom tab strip,
      right auto-hide side tabs, ⊖/⊕ section expanders, GridView catalog (ID/Title/Length/Preview/Path/Rating/
      Added/Size/Link, sortable headers), rounded scene tiles with time label + lime selection, zoom slider +
      Show Time in status bar, drawn player transport (rewind/play/stop/forward, green seek bar, capture,
      fullscreen, vertical volume), Filter Videos dialog with tabs, Keywording pane (Tag Video / scenes / Both,
      suggestions), Actions pane, Cast pane with drag & drop from Actors, Edit/Add Actor dialog,
      "Create new project" dialog, start page, File/Window/Help menus, Recent Catalogs
- [x] Release build clean (0 warnings), 6 tests pass after UI rewrite

- [x] Player fix: libvlc `set_time` wedges on some WebM (YouTube) files when the media was opened at 0
      (time freezes, `stop()` never returns -> UI froze, app could not close). Every seek (scene click, seek bar,
      -/+10 s, arrows) now reopens the media with `:start-time` (~150 ms); `Player::drop` mutes and runs
      stop/release on a background thread. Reproduced with E:\Video Blender webm: open@0 + seek -> hang 5/5,
      reopen x12 -> OK 3/3.

- [x] Password-protected catalogs: whole file AES-256-GCM + Argon2id, catalog kept in memory, password prompt on
      open (incl. start-up), File > Save / Change Password, save on close / after indexing / autosave
- [x] Start page = catalog chooser (recent list, Open / Browse / New); nothing opens automatically
- [x] File > Find Duplicates and Missing Files (`maintenance.rs`): missing files, duplicates = same size + same
      length (rounded to a second), refreshes stored file sizes; remove ticked videos from the catalog
- [x] View count (clone-only table `VideoViews`: VideoFileID, Views, LastViewed): +1 each time playback of a video
      starts (embedded player from catalog / scene / Play button, or external Play); seeks and scene clicks inside the
      already loaded video don't count. Catalog column "Views" (sortable), Video Details "Views: N (last ...)"
- [x] Actor tiles (Actors pane, Cast): lime balloon with the number of cataloged videos of the actor (tooltip too);
      no portrait -> drawn man / woman / neutral silhouette by the clone-only `Actor.Gender` column (0/NULL not set,
      1 male, 2 female; migration `migrate_actor_gender`), set in Add/Edit Actor
- [x] Video Catalog view combo: Details (list) / Small / Medium / Large icons (original `gridView` / `iconView`
      icon_small/medium/large). Tiles = cover, elided title, length; click / double-click / context menu as rows;
      "Sort by" combo + direction button. Stored per catalog in Settings "CatalogView"
- [x] Status bar footer: number of videos and total size of the catalog in GB (`Db::totals`)
- [x] Tests: 32 (db, crypt, maintenance, indexer, vlc, headless UI in `src/app/ui_tests.rs`); line coverage
      87% (`cargo llvm-cov --release --summary-only`). Fixed on the way: Filter Videos window grew every frame;
      plain WAL catalogs failed to open ("unable to open database file", memdb can't do WAL)

- [x] MCP server (`src/mcp/`, design in `plan_mcp.md`, tools in `docs/mcp.md`): stdio `fvc --mcp <catalog>` (headless,
      `FVC_PASSWORD`) and HTTP `fvc <catalog> --mcp-port N` inside the GUI (`FVC_MCP_TOKEN` optional). 36 tools over the
      catalog functions (data, indexing, actors, genres, GUI select / play). Catalog lock `<catalog>.fvc.lock`.
      Tests added in `src/mcp/tests.rs`, `src/lock.rs`, `src/app/ui_tests.rs` (2026-10-16: `cargo test --release` 78/78 pass, 37 MCP).
- [x] Catalog multi-select (list and tiles): Ctrl+click toggles, Shift+click selects a range, Ctrl+A selects all.
      `App::multi` = all selected, `selected` = the one shown in the panes. Remove (context menu, Actions, Delete key)
      acts on the whole selection, asks "Remove N videos" when N > 1; Delete goes to scenes if a scene was clicked last.
      Actors "Add to Cast (N videos)" / drop on Cast adds the actor to every selected video. MCP unchanged (per-video tools).
- [x] Saving vacuums the catalog when >10% of its pages are free (`Db::image`): removed videos' scenes no longer
      bloat the `.fvc` or stay in it. Add Videos interval: 60 / 120 / 300 seconds (default 60) or Custom (seconds,
      kept as `ThumbInterval`). Test `delete_video_removes_all_related_rows`.
- [x] Videos can't be removed while indexing runs (GUI status "Wait for indexing to finish before removing videos",
      MCP `remove_video` error with the same text).
- [x] Moments P1-P3 (`plan_moments.md`): `MomentType` / `Moment` tables + Db fns, `src/moments.rs` (lanes, prev/next),
      File > Moment Types... dialog; player strip under the seek bar (3 lanes, current moment brighter + icon by the time,
      click = seek, tooltip, right click Edit... / Delete), I / O marks a moment -> New Moment window (1-9 type, comment,
      Enter / Esc), `[` / `]` and ⏮ ⏭ buttons jump between moments. Test `player_moments_mark_jump_and_strip`.
- [x] Moments P4: side pane "Moments" (selected video's moments, click = play from the start, Edit / Delete),
      Edit Moment window with typed start / end. Test `moments_pane_lists_edits_and_deletes`.
- [x] Moments P5: left tab "Moments" (all moments: search over comment / video / type, type chips = any of them,
      sort by video+time / type / created / length, preview = moment frame or nearest scene; double click / Enter
      selects the video and plays from the start). Test `moments_tab_search_types_sort_and_open`.
- [x] Moments P6: Filter Videos "Filter on Moments" (videos with a moment of any chosen type), catalog column
      "Moments" (count, sortable). Tests `videos_by_moment_types_and_count`, `catalog_filter_and_column_by_moments`.
- [x] Moments P7 (MCP): `list_moment_types`, `add_moment_type`, `update_moment_type`, `delete_moment_type`, `list_moments`,
      `get_moment_image`, `add_moment`, `update_moment`, `delete_moment`, `play_moment` (GUI); `list_videos` gained
      `moment_type_ids`, sort `moments` and a `moments` count. Tests `tool_moment_types`, `tool_moments`.
- [x] Moments P8: wrap-up. `Db::moment_preview` uses a LEFT JOIN (the correlated ORDER BY failed with
      "no such column: m.StartSeconds"); 102 tests green, coverage 88.8% lines.
- [x] Moments discoverability: player In / Out buttons next to ⏮ ⏭; right click on the video = Start / End / Cancel
      moment + Moment Types...; right click on an empty place of the strip = New moment here... (typed times,
      10 s long); New Moment window has Types... (its keys don't reach the window). Test `moment_menus_and_buttons`.
- [x] Moments P9: the moment strip has 2 lanes x 16 px with the type icon in the middle of each moment (hidden
      when the moment is narrower than the icon); player controls 96 px. Flags / bands on the position bar were
      tried and dropped (too busy).
- [x] Moments P10: plates of the playing moments in the top-left corner of the video (colour bar, icon, type, comment
      cut to 60 chars; up to 3, fade 0.3 s, also fullscreen), Window > Show moments on video. Test `moment_plates_on_video`.
- [x] Actors pane: Ctrl+click selects several actors (`App::actor_multi`); dragging one of them to Cast or its
      "Add N Actors to Cast" menu item adds all of them. Test `ctrl_click_actors_go_to_cast_together`.
- [x] File > Export Video List...: all videos to .xlsx / .csv / .json, user picks fields (title, actors, tags, path, length, quality, size); `src/export.rs`, MCP `export_videos`. Quality = resolution stored in `VideoFile.Width/Height` at indexing (blank for videos indexed earlier)
- [x] External player: Window > Play in external player (saved in `<config dir>/MineVerseStudio/settings.json`)
      sends catalog double click, Play from here and moments to the system default player; a plain scene click then
      only selects. Player toolbar button "Play video file in external video player" opens the player's video at the
      current position and pauses the embedded one. Known default players (VLC, mpv, MPC-HC/BE, PotPlayer, found via
      `AssocQueryStringW`) start at the position, others from the start. Tests `external_player_option`,
      `player_toolbar_plays_externally_at_position`, `external_player_start_args`, `settings_round_trip`.
- [x] Start page: catalogs leave the recent list via right click > Remove from list or the Remove button (the file
      stays). Test `start_page_removes_recent_catalogs`.

## TODO (next iterations)
- [ ] Remove the TEMPORARY File > "Export Unencrypted Copy..." (`App::export_plain`, test `export_unencrypted_copy`):
      it writes the catalog as plain SQLite for inspection.
- [ ] Panes not cloned yet: Video Wall, Scene Search (+ Scene search results), File Organizer, Attract*, Companion
      Images, Documentation; Archive menu; Preferences dialog; actor keywording / companion images in Edit Actor
- [ ] Rewind/forward press-and-hold (now click = -/+10 s); playback speed combo
- [ ] Add Videos shared Link / Description / Video Cast; Skip button; failed list
- [ ] Player: frame step, playback speed, playlist/next video, remember last position, subtitles/audio track menu
- [ ] Bundle VLC runtime (libvlc.dll, libvlccore.dll, plugins) next to fvc.exe for distribution
- [ ] Actor tags (ActorTags/TaggedActors) UI
- [ ] Companion images / cover images (CompanionImage, CoverImages)
- [ ] Archive media (Archive, ArchivedVideo): offline drives, missing-file detection, relocate root folder
- [ ] Re-index / regenerate thumbnails for a video; batch edit selected videos (multi-select)
- [ ] Relocate moved files; SHA256 (content) duplicates
- [ ] Import original catalogs (needs decrypt key / unencrypted DB sample to verify Thumbnail columns)
- [ ] Parallel indexing (N worker threads); single ffmpeg pass for short intervals
- [ ] Export (HTML/CSV), statistics
- [ ] Docking/layout persistence (original uses AvalonDock), settings dialog (ffmpeg path, thumb width)
- [ ] MCP follow-ups: resources (covers as resources), progress notifications, SSE stream (GET /mcp currently 405),
      coverage tests for db / indexer / maintenance / crypt (plan 11.3, not done yet)
- [ ] Scripting/extension API (original has `extension` hooks)
- [ ] App icon, installer
