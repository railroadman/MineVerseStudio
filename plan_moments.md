# Plan: Moments

**Current phase:** all done; P9-P10 done 2026-10-18, waiting for the user to try them. P1-P8 done 2026-10-17; In / Out buttons and context menus added after P8.
After each phase: tick it here, add a line to `process.md` Done, stop for the user to build/test.


## Context
User wants user-editable "moment types" (Funny moment, Meme, ...) with colour + icon, intervals on videos tagged
with a type, coloured lanes under the player seek bar, fast jumping (hotkeys, click), and a separate searchable
list of all moments. Clone-only feature (not in the original), like `VideoViews` / `Actor.Gender`.
Name "Moments" chosen because an "Actions" pane already exists (original Play / Open Folder / Remove).
Big task -> phases; progress kept in repo file `plan_moments.md` (copy of this plan + checkboxes + "Current phase").
New session resumes with "continue plan_moments.md".

## Decisions (agreed in grilling)
- Interval only: `end > start`, both required.
- Types live in the catalog DB (encrypted with it, MCP-visible). New table seeded once with defaults:
  Funny moment 😂, Meme 💬, Highlight ⭐, Action 🔥, Important ❗, Favorite ❤ (distinct colours).
- Type icon: built-in glyph (egui default emoji fonts are kept in `theme.rs`) OR own PNG/JPG (resized to 32 px, PNG blob).
  Image overrides glyph. Glyph tinted with the type colour.
- Type with moments can't be deleted (error "Type 'X' is used by N moments").
- Moment fields: type, start, end, comment, preview image (JPEG of player frame at In; NULL when created via MCP/edit
  -> list shows nearest scene thumbnail instead).
- Creation: I = In (draft drawn on strip, preview grabbed), O = Out -> video pauses, popup: types numbered 1–9,
  last used preselected, comment field, Enter = OK, Esc = cancel; playback resumes after OK. Esc without popup clears draft.
- `[` / `]` = previous / next moment (by start) in the loaded video; also buttons in player.
- Player strip under seek bar, always visible (incl. fullscreen): up to 3 lanes x 5 px, greedy lane layout, overflow
  goes to last lane; current moment brighter + its icon next to time label. Click = seek to start, tooltip
  (icon, type, hh:mm:ss–hh:mm:ss, comment), right-click Edit / Delete. Controls height 64 -> ~80 px.
- Two lists: right side pane "Moments" (selected video: list, edit, delete, click = seek) and left tab "Moments"
  (whole catalog: text search over comment + video title + type name, type chips = OR, sort by video+time / type /
  created / length; double click / Enter = select video in catalog + play in embedded player from start;
  seek without +1 view when that video is already loaded).
- Catalog integration: Filter Videos tab "Moments" (videos having any of the chosen types), catalog column "Moments"
  (count, sortable).
- Types editor = "Moment Types" dialog like Genres (glyph grid, "From file...", colour picker
  `ui.color_edit_button_srgb`, ↑↓ order, Add / Rename / Delete).

## Architecture (KISS / DRY / SOLID)
- `src/db.rs`: schema + `impl Db` moment functions next to the others (same style as genres/tags). Structs
  `MomentType { id, name, color: [u8;3], glyph, has_icon, order }`, `Moment { id, video_id, type_id, start, end, comment, created }`,
  `MomentRow` (moment + video title/path for the global list).
- `src/moments.rs` (new, pure logic, no egui/DB): `validate(start, end, len)`, `lanes(&[Moment], max) -> Vec<usize>`,
  `next(&[Moment], t)`, `prev(&[Moment], t)`, `at(&[Moment], t)`, `DEFAULT_TYPES`, glyph palette. Unit-tested.
- `src/app/moments.rs` (new, `impl App`): `ui_moments_side`, `ui_moments_tab`, `ui_moment_types_dialog`,
  `ui_moment_popup`, `ui_moment_edit_dialog`, `moment_strip` (painter, `widget_info` for tests),
  single `moment_icon(ui, type, size)` used everywhere (DRY); texture cache `type_icons` (remove id on change, like `portraits`).
- `src/app.rs`: new `Act` variants only + dispatch, `Tab::Moments`, `Side::Moments`, seek-bar call site, hotkeys,
  `Col::Moments`, `SortBy::Moments`. Reuse `capture_scene` frame->JPEG code: extract `frame_jpeg(&self) -> Result<(Vec<u8>, w, h)>`
  and use it in both (no duplicate).
- State: `moments: Vec<Moment>` of loaded video (reloaded with `reload_video_meta`), `moment_types` (with `reload_lists`),
  `moment_draft: Option<(f64, Option<Vec<u8>>)>`, popup/edit dialog state.

### Schema (clone-only tables)
```sql
CREATE TABLE IF NOT EXISTS MomentType (ID integer primary key autoincrement, Name varchar(128) unique not null,
  Color integer not null, Glyph varchar(16), Icon blob, SortOrder integer not null default 0);
CREATE TABLE IF NOT EXISTS Moment (ID integer primary key autoincrement, VideoFileID integer not null,
  MomentTypeID integer not null, StartSeconds real not null, EndSeconds real not null, Comment varchar(1024),
  Image blob, Created datetime, CHECK (EndSeconds > StartSeconds));
CREATE INDEX IF NOT EXISTS MomentVideo ON Moment(VideoFileID);
```
Seed defaults only when `MomentType` table did not exist before `Db::init` (deleting all types stays deleted).
`delete_video` also deletes `Moment` rows (extend `delete_video_removes_all_related_rows`).

## Phases (each: tests first, then code; stop after phase for user build/test — no builds/commits by me unless asked)
- [x] **P0 Plan file**: `plan_moments.md` at repo root (this plan + checkboxes); TODO line in `process.md`.
- [x] **P1 Data + logic**: schema, seeding, Db fns (`moment_types`, `insert/update/delete_moment_type`, `set_type_icon`,
      `move_moment_type`, `moments_for_video`, `insert/update/delete_moment`, `search_moments(query, type_ids, sort)`,
      `src/moments.rs` (`lanes`, `at`, `next`, `prev`, `GLYPHS`; interval validation is `db::check_interval`, video moment count moved to P6). Tests in db.rs + moments.rs (validation, lanes, prev/next,
      delete-type-in-use error, cascade on delete_video, search).
- [x] **P2 Moment Types dialog + icon rendering**: menu entry + buttons, glyph grid, From file (rfd, resize 32 px PNG),
      colour, order. UI tests (`Harness`): add, rename, delete in-use refused. Done: File > Moment Types..., `src/app/moments.rs` (`MomentTypesDlg`, `moment_icon` / `paint_moment_icon`, `type_icon_png`, `App::type_icon` cache `type_icons`), test `moment_types_dialog`.
- [x] **P3 Player**: strip with lanes, click/tooltip/context menu, I/O/Esc, popup 1–9 + comment, preview capture,
      `[`/`]` + buttons, Help > Keyboard shortcuts entries. `layout_never_changes_by_itself` must stay green.
      UI tests: In/Out/popup creates moment, Esc cancels, `]` seeks (player-less path via `seek`).
      Done: `App::moments` = moments of the video **in the player** (`sync_moments` each frame, not `reload_video_meta`);
      `MomentPopup` serves New and Edit (P4 adds start/end fields to it); `frame_jpeg` shared with `capture_scene`;
      strip uses the catalog length while the player reports none; test `player_moments_mark_jump_and_strip`.
- [x] **P4 Side pane "Moments"**: list for selected video, edit dialog (type, start/end hh:mm:ss, comment), delete, click = seek.
      Done: `Side::Moments` (+ `Side::ALL`), `App::video_moments` / `moment_sel` (loaded in `reload_video_meta`),
      `ui_moments_side` (click = `Act::Play` from start, Edit / Delete buttons + context menu), Edit Moment = `MomentPopup::edit`
      with typed times (`moments::parse_time`; unchanged text keeps the exact time; errors stay in the window).
      Tests `moments_pane_lists_edits_and_deletes`, `parses_typed_times`.
- [x] **P5 Left tab "Moments"**: global list, search, type chips, sort, preview (moment image or nearest scene), open + play.
      Done: `Tab::Moments` (+ `Tab::ALL`), `MomentList` (query, rows, sel, `dirty` set by `reload_lists` / `refresh_videos` /
      moment acts), `ui_moments_tab` (double click / Enter = `Act::Select` + `Act::Play`), `Db::moment_preview` +
      texture cache `moment_previews`. Tests `moments_tab_search_types_sort_and_open`, `moment_preview_falls_back_to_nearest_scene`.
- [x] **P6 Catalog**: Filter Videos "Moments" tab (`Filter.moment_type_ids`, `is_active`), column "Moments" + sort.
      Done: `Video.moments` (`MomentCount` in `VIDEO_COLS`), `SortBy::Moments`, `FilterTab::Moments` ("Filter on Moments"),
      `Col::Moments`; moment acts call `refresh_videos`; deleting a type drops it from filters. Tests
      `videos_by_moment_types_and_count`, `catalog_filter_and_column_by_moments`.
- [x] **P7 MCP**: tools `list_moment_types`, `add_moment_type`, `update_moment_type`, `delete_moment_type` (destructive),
      `list_moments` (video_id?, query?, type_ids?), `add_moment`, `update_moment`, `delete_moment` (destructive),
      `play_moment` (GUI-only via `Backend` method), `get_moment_image` (`Db::moment_preview`, used by the Moments tab);
      `list_videos`: optional `moment_type_ids`, sort `"moments"`, `moments` count in video JSON (P6 filter / column). Same validation as Act handlers (shared via `moments::validate` + Db).
      Tests in `src/mcp/tests.rs` (success + error each); `docs/mcp.md` tool table + Act <-> tool map for every new `Act`.
      Done: validation lives in `Db` (shared by Acts and tools); `play_moment` reuses `Backend::play_video` (no new
      Backend method); `type_icon_png` / `NEW_TYPE_COLOR` / `NEW_TYPE_GLYPH` moved to `src/moments.rs` (dialog + tools);
      `update_moment_type` covers Save / Move / PickIcon / ClearIcon; GUI `after_mutation` reloads player moments and
      drops deleted types from filters. Tests `tool_moment_types`, `tool_moments`, `mcp_changes_show_in_ui` (+ add / play moment).
- [x] **P8 Wrap-up**: `process.md` Done, CLAUDE.md "Layout of the code" (new files), coverage check.
      Done: tests found `moment_preview` SQL failing (correlated ORDER BY) -> LEFT JOIN; strip test picked the
      "Moments" tab button -> filters by role.

### Visibility (grilled 2026-10-18)
Marking stays I / O (+ In / Out buttons, context menus). Moments must be easy to see while watching.
- [x] **P9 Strip icons** (2026-10-18, replaced the first P9 below: the user found marks on the seek bar too much).
      Seek bar back to 22 px without marks; lane strip = 2 lanes x 16 px, type icon (14 px, dark disc) in the middle of
      each bar, hidden when the bar is narrower than the icon; controls 80 -> 96 px. Shared `moment_tip` / `moment_edit_menu`.
      Later: lane = solid 4 px line (`LANE_LINE`) at its bottom + 16 px square icon box (`ICON_BOX`) standing on the
      line in the middle (lane 20 px, controls 96 -> 104 px); the whole lane stays the hover / click area.
- [ ] ~~First P9 Seek bar~~ (dropped): bar 22 -> 28 px, flags above the track at each moment start (type colour, current one brighter);
      flag click = seek to start (wins over the bar's seek), hover = same tooltip as the strip, right click = Edit... / Delete,
      no dragging. Coloured 3-4 px band along the bottom of the track over the progress fill, 1 px dark outline.
      Draft (after I) shown as a light band from its start to now. Lane strip stays (overlaps, New moment here...).
      `layout_never_changes_by_itself` stays green (controls height 80 px, raise if needed). UI test.
- [x] **P10 Overlay on the video** (done: `App::moment_overlay`, Window > "Show moments on video" = `show_moment_plates`,
      not saved: the app keeps no option settings, like "Video Player" / "Show Time"; test `moment_plates_on_video`): top-left dark translucent plate per moment at the position (colour bar, icon, type,
      comment cut to ~60 chars), stacked up to 3, fade in/out ~0.3 s, no interaction, also fullscreen.
      Menu checkbox "Show moments on video" (default on, saved in settings). UI test. No MCP change (display only).

## Critical files
`src/db.rs`, `src/moments.rs` (new), `src/app.rs`, `src/app/moments.rs` (new), `src/app/ui_tests.rs`, `src/theme.rs`
(icon helper colours only if needed), `src/mcp/tools.rs`, `src/mcp/headless.rs`, `src/app/mcp_backend.rs`, `src/mcp/tests.rs`,
`docs/mcp.md`, `process.md`, `plan_moments.md`. All files CRLF.

## Reuse
`capture_scene` (frame -> JPEG, `app.rs:879`), `seek` / `seek_bar` (`app.rs:820`, `3277`), `ui_genres_dialog` (`app.rs:2494`)
as dialog pattern, `theme::section` / `pane_title` / `search_combo`, `fmt_time`, `delete_video` (`db.rs:402`),
`migrate_actor_gender` pattern, `Harness` in `ui_tests.rs`, `jpeg()` test helpers.

## Verification
- Per phase: `cargo test --release` (user runs, or I run when asked): new db/moments unit tests, UI Harness tests, MCP tests.
- Manual: open catalog, play video, I ... O, pick type 2 + comment -> coloured lane appears; overlapping moment -> second lane;
  `[`/`]` jump; fullscreen shows strip; delete used type -> error in status bar; left tab search "meme" -> double click
  plays other video at start; Filter by type; column count; save/reopen encrypted catalog keeps moments and icons.
- MCP: `fvc --mcp cat.fvc` -> `tools/list` shows new tools; add/list/delete moment round trip.
