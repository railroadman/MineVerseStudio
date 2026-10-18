# Refactoring plan

Goal: split the monolithic `src/app.rs` (~2850 lines, `App` with 62 fields, `Act` with 33 variants, 53 methods)
into small, focused files without changing behaviour. The other modules (`db`, `crypt`, `indexer`, `theme`, `vlc`)
are in good shape and are only touched where noted.

Rules for every stage:
- One stage = one reviewable change. No behaviour changes mixed into a move.
- Before and after each stage: `cargo build --release` with 0 warnings, `cargo test --release` (8 tests) green.
- Manual smoke test after each stage (list in section 6).
- Preserve CRLF line endings; new files are CRLF.
- Update `CLAUDE.md` (layout section) at the end of each stage that moves code.

---

## 1. Split `app.rs` into a `ui/` folder (pure move, lowest risk)

Methods stay methods of `App`; each file has its own `impl App { ... }`. Fields stay `pub(crate)` inside the crate.

1.1. Create the module skeleton
  - `src/app/mod.rs` — `App` struct, `App::new`, `impl eframe::App` (`update`), `Act` enum, `Tab`/`Side` enums.
  - Rename `src/app.rs` -> `src/app/mod.rs`, then move code out of it step by step (1.2–1.7).

1.2. Catalog lifecycle -> `src/app/catalog_file.rs`
  - `open_catalog`, `open_catalog_dialog`, `submit_password`, `save_catalog`, `set_catalog`
  - `PasswordDlg`, `PwMode`, `AUTOSAVE`
  - `config_file`, `config_dir`, `load_recent`, `save_recent`

1.3. Data reload / selection -> `src/app/state.rs`
  - `db`, `ok`, `refresh_videos`, `reload_lists`, `select`, `reload_scenes`, `set_scenes`,
    `reload_video_meta`, `reload_scene_tags`, `video_path`

1.4. Player logic -> `src/app/player.rs`
  - `play`, `seek`, `close_player`, `set_fullscreen`, `toggle_pause`, `capture_scene`
  - `ui_player` and its drawn widgets: `Icon`, `icon_button`, `paint_glyph`, `big_button`, `seek_bar`, `speaker`

1.5. Indexing -> `src/app/add_videos.rs`
  - `add_paths`, `interval`, `start_job`, `poll_job`, `Queued`, `RunningJob`
  - `ui_add`

1.6. Panes -> `src/app/panes/` (one file per pane)
  - `catalog.rs` — `ui_catalog`, `Col`, `COLS`, Quick Search (`QuickSearch`, `QUICK_FIELDS`, `apply_quick_search`, `ui_quick_search`)
  - `scenes.rs` — `ui_scenes`, `Scene`
  - `actors.rs` — `ui_actors`
  - `details.rs` — `ui_details`
  - `keywording.rs` — `ui_keywording`, `TagTarget`
  - `actions.rs` — `ui_actions`
  - `cast.rs` — `ui_cast`

1.7. Dialogs -> `src/app/dialogs/`
  - `filter.rs` — `ui_filter_window`, `FilterTab`
  - `actor.rs` — `ui_actor_dialog`, `ActorDlg`, `set_portrait`
  - `genres.rs` — `ui_genres_dialog`, `GenresDlg`
  - `password.rs` — `ui_password_dialog` (struct stays in `catalog_file.rs`)
  - `new_catalog.rs` — `ui_new_catalog_dialog`, `NewCatalogDlg`
  - `about.rs` — `ui_about`

1.8. Chrome -> `src/app/chrome.rs`
  - `ui_menu`, `ui_status`, `ui_start_page`, `shortcuts`, `MIN_CENTER`

1.9. Shared helpers -> `src/app/widgets.rs`
  - `genre_combo`, `rating_widget`, `magnifier`, `toggle`, `stars`, `human_size`, `fmt_time`,
    `decode_tex`, `cached_tex`, `open_default`, `show_in_folder`
  - Move the `time_fmt` test along with `fmt_time`.

1.10. Verify
  - `app/mod.rs` should be < 400 lines; no file > ~350 lines.
  - Build, tests, smoke test; update `CLAUDE.md`.

---

## 2. Split `apply_one` (241-line `match`)

2.1. Group `Act` handling by topic, each in the file of its area:
  - `apply_video` (Select, Step, Play, OpenDefault, ShowInFolder, RemoveVideo, SaveVideo, Refresh)
  - `apply_tags` (AddTag, RemoveTag, KeywordScene)
  - `apply_cast` (AddCast, RemoveCast, FilterByActor)
  - `apply_actor` (NewActor, NewCastActor, NewActorFromScene, EditActor, SaveActorDlg, DeleteActor,
    PickPortrait, PastePortrait, DropPortrait)
  - `apply_scene` (DeleteScenes, CoverFromScene, SaveSceneAs, Capture)
  - `apply_genre` (AddGenre, RenameGenre, DeleteGenre, DefaultGenres)
  - `apply_job` (AddVideoDialog, StartJob)
2.2. Option: nest `Act` into sub-enums (`Act::Actor(ActorAct)`, `Act::Genre(GenreAct)`, ...) so the top-level
     `apply_one` is a 10-line dispatcher.
2.3. Verify: build, tests, smoke test.

---

## 3. Group `App` fields into sub-structures

3.1. Introduce structs (each in the file of its area):
  - `CatalogState` — `db`, `catalog` (path + key), `saved_changes`, `last_save`, `videos`, `filter`, `filter_edit`,
    `selected`, `edit`, `all_tags`, `genres`, `actors`, `video_tags`, `cast`
  - `ScenesState` — `scenes`, `scene_sel`, `scene_tags`, `zoom`, `show_time`
  - `PlayerState` — `player`, `player_video`, `player_tex`, `player_seq`, `seek_drag`, `volume`, `muted`,
    `fullscreen`, `show_player`
  - `AddState` — `queue`, `include_sub`, `interval_pick`, `pref_interval`, `shared_*`, `job`, `log`
  - `ActorsState` — `actor_sel`, `actor_first_q`, `actor_last_q`, `cast_sel`
  - `Dialogs` — `actor_dlg`, `genres_dlg`, `pw_dlg`, `new_catalog`, `quick`, `quick_fields`, `show_filter`,
    `filter_tab`, `show_about`
  - `Caches` — `covers`, `portraits`
  - Layout — `tab`, `side`, `col_w`
3.2. Move one group at a time; fix field accesses (`self.player` -> `self.play.player`, etc.).
3.3. Where a pane only needs its own state, pass `&mut XxxState` instead of `&mut self`
     (makes borrow conflicts with `db` disappear and documents what a pane touches).
3.4. Verify: build, tests, smoke test.

---

## 4. One rule for data changes and reloads

4.1. Rule: UI code never writes to the DB or opens dialogs directly — it pushes an `Act`.
  - Move direct calls into `Act`s: menu Save (`save_catalog`), Recent Catalogs (`open_catalog`),
    Genres dialog open, Change Password, New catalog, Clear filter, Quick Search apply.
4.2. Make reloads automatic:
  - Each handler returns a `Changed` bit set (`VIDEOS | LISTS | VIDEO_META | SCENES | SCENE_TAGS | COVER(id) | PORTRAIT(id)`).
  - `apply` collects the bits and runs the matching `reload_*` / cache invalidation once per frame.
  - Remove the scattered manual `reload_*` calls from handlers.
4.3. Dirty tracking for autosave from the same bits (instead of `total_changes()` only), so indexer writes
     and UI writes are treated alike.
4.4. Verify: build, tests, smoke test (especially: delete genre, delete actor, edit actor portrait, cast DnD).

---

## 5. Smaller cleanups

5.1. `vlc.rs`: add `// SAFETY:` comments to `unsafe` blocks (48), group FFI calls behind small safe wrappers.
5.2. Move magic UI numbers (tile 110x140, row heights 26/36, panel widths) into named constants in `theme.rs`.
5.3. Dialog state consistency: every dialog = `Option<XxxDlg>` (replace `show_filter` + `filter_edit`, `show_about`).
5.4. Tests for logic that is currently only manual:
  - `apply_quick_search` field mapping
  - genre delete resets video/shared/filter genre
  - `config_dir` per platform (cfg-gated)
  - save -> reopen catalog with wrong / right password at the `App` level (without UI)
5.5. Optional: headless UI tests with `egui_kittest` (or a small `RawInput` harness) for the bugs already hit:
     Cast drop zone visible, actor click + drag, Ctrl+V portrait.

---

## 6. Smoke test checklist (after every stage)

- Start: password prompt for the last catalog; wrong password -> "Wrong password"; right password opens.
- New catalog with password; File > Save; close and reopen.
- Add Videos: add folder, index, progress, scenes appear.
- Video Catalog: sort, select (green border), Ctrl+F Quick Search, Clear filter, Filter dialog incl. genre.
- Scenes: click plays from time, context menu actions, zoom slider.
- Player: play/pause, seek, fullscreen, capture frame.
- Actors: select (green border), New/Edit, Paste Image (button and Ctrl+V), drop image file, delete.
- Cast: drag actor from Actors, New in Cast adds to video, remove.
- Genres: File > Genres, "..." buttons, add/rename/delete, add defaults.
- Resize panes: scenes area never disappears.

---

## Order and effort

| Stage | Risk | Effort | Value |
|---|---|---|---|
| 1. Split into files | very low | 2–3 h | high |
| 2. Split `apply_one` | low | 1–2 h | medium |
| 3. Group `App` fields | medium | 3–4 h | high |
| 4. Act-only + auto reload | medium | 3–4 h | high (fewer future bugs) |
| 5. Cleanups / tests | low | 2–4 h | medium |

Recommended: 1 -> 2 -> 3 -> 4 -> 5. Stages 1–2 can be done in one session; 3 and 4 separately.
