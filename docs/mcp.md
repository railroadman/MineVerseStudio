# MCP server

MineVerse Studio exposes its catalog functions as MCP tools (protocol 2025-06-18, falls back to 2025-03-26 / 2024-11-05).

Two ways to run it:

| Command | Transport | Window | Password |
|---|---|---|---|
| `fvc.exe --mcp C:\cat\my.fvc` | stdio (stdin/stdout) | no | env `FVC_PASSWORD` |
| `fvc.exe C:\cat\my.fvc --mcp-port 7801` | HTTP `http://127.0.0.1:7801/mcp` | yes (GUI keeps running) | from the GUI |

The catalog is locked while open (`<catalog>.fvc.lock`): the GUI and `--mcp` cannot open the same catalog at once.

## Connect

Claude Code, stdio:

```
claude mcp add fvc --env FVC_PASSWORD=secret -- C:\path\fvc.exe --mcp C:\cat\my.fvc
```

Claude Code, HTTP (GUI must be running):

```
claude mcp add --transport http fvc http://127.0.0.1:7801/mcp
```

With a token (`FVC_MCP_TOKEN` set before starting the GUI):

```
claude mcp add --transport http fvc http://127.0.0.1:7801/mcp --header "Authorization: Bearer <token>"
```

Claude Desktop (`claude_desktop_config.json`):

```json
{"mcpServers": {"fvc": {"command": "C:\\path\\fvc.exe", "args": ["--mcp", "C:\\cat\\my.fvc"], "env": {"FVC_PASSWORD": "secret"}}}}
```

Security: HTTP listens on 127.0.0.1 only; requests with an `Origin` other than local are refused (403);
`FVC_MCP_TOKEN` (optional) requires `Authorization: Bearer`. Tools read local paths (`index_files`, `portrait_file`).

## Tools

Tool names and argument names are public API: they are only extended, never renamed.
"Write" = changes the catalog (saved automatically). "GUI" = needs `--mcp-port`.

| Tool | Write | Purpose |
|---|---|---|
| `catalog_info` | | totals, counts, indexing state |
| `list_videos` | | find videos (text, fields, genre, rating, keywords, cast, moment types, sort incl. `moments`, limit/offset); each video has its `moments` count |
| `get_video` | | video with keywords, cast, scenes |
| `get_video_cover` | | cover image |
| `get_scene_image` | | scene image |
| `list_keywords`, `list_genres`, `list_actors` | | lists |
| `get_actor`, `get_actor_portrait` | | actor with videos; portrait image |
| `update_video` | write | title, description, link, genre (0 = none), rating |
| `remove_video` | write, destructive | remove from catalog (file kept); refused while indexing runs |
| `add_video_keyword`, `remove_video_keyword` | write | video keywords |
| `add_scene_keyword`, `remove_scene_keyword` | write | scene keywords |
| `add_scene` | write | capture a frame at a second (needs ffmpeg) |
| `delete_scenes` | write, destructive | delete scenes |
| `set_cover_from_scene` | write | scene becomes the video cover |
| `create_actor`, `update_actor` | write | fields, gender, portrait from scene or local file |
| `delete_actor` | write, destructive | delete actor |
| `add_cast`, `remove_cast` | write | cast of a video |
| `create_genre`, `rename_genre`, `delete_genre` | write | genres (`delete_genre` destructive) |
| `add_default_genres` | write | default genres |
| `list_moment_types` | | moment types in list order (colour `#rrggbb`, glyph, has own icon image) |
| `add_moment_type`, `update_moment_type` | write | name, colour, glyph, icon image from a local file / `remove_icon`, `move` up / down |
| `delete_moment_type` | write, destructive | refused while moments use the type |
| `list_moments` | | find moments (video, text over comment / video title / type, type ids, sort, limit/offset) |
| `get_moment_image` | | moment preview: player frame at its start, else the nearest scene |
| `add_moment`, `update_moment` | write | typed interval of a video (seconds, `end > start`), comment |
| `delete_moment` | write, destructive | delete a moment |
| `play_moment` | GUI | play the moment's video from its start |
| `check_catalog` | write | missing files, duplicates (same size, length and sampled content: 1 MB from the start, middle and end), refresh file sizes |
| `export_videos` | destructive | write all videos to a local `.xlsx` / `.csv` / `.json` file: `path`, optional `format` (default from extension) and `fields` (title, actors, tags, path, length_seconds, quality, size_bytes; default all); extension must match the format; an existing file is refused unless `overwrite: true` |
| `index_files` | | start background indexing of files / folders |
| `index_status`, `index_cancel` | | indexing progress (0-1, share of files; after the job: 1 when done, the reached value when cancelled) / cancel |
| `save_catalog` | | save now |
| `select_video` | GUI | select a video in the window |
| `play_video`, `stop_player` | GUI | play from a time / stop in the window |

## Act <-> tool map

Every `Act` in `src/app.rs` is either served by a tool or listed as UI-only.

| Act | Tool / reason |
|---|---|
| `Select` | `select_video` (GUI) |
| `Play`, `Step` | `play_video` (GUI); `Step` is UI navigation only; Moments pane / tab play = `play_moment` (GUI) |
| `Capture` | `add_scene` |
| `StartJob` | `index_files` |
| `CheckCatalog` | `check_catalog` |
| `ExportVideos` | `export_videos` (the file dialog is replaced by `path`) |
| `SelectClick` | UI-only: Ctrl / Shift multi-selection in the catalog |
| `RemoveVideo` | `remove_video` |
| `RemoveVideos` | `remove_video`, called once per video (the GUI asks for confirmation when more than one); both refused while indexing runs |
| `SaveVideo` | `update_video` |
| `AddTag`, `RemoveTag` (video) | `add_video_keyword`, `remove_video_keyword` |
| `AddTag`, `RemoveTag` (scenes) | `add_scene_keyword`, `remove_scene_keyword` |
| `DeleteScenes` | `delete_scenes` |
| `CoverFromScene` | `set_cover_from_scene` |
| `AddCast`, `RemoveCast` | `add_cast`, `remove_cast` (`AddCast` covers every selected video: call `add_cast` per video) |
| `NewActor`, `NewCastActor`, `NewActorFromScene`, `SaveActorDlg` | `create_actor` |
| `EditActor`, `PickPortrait`, `DropPortrait`, `PastePortrait` | `update_actor` (`portrait_file` replaces the file pick / drop / paste) |
| `DeleteActor` | `delete_actor` |
| `AddGenre`, `RenameGenre`, `DeleteGenre`, `DefaultGenres` | `create_genre`, `rename_genre`, `delete_genre`, `add_default_genres` |
| `AddMomentType` | `add_moment_type` |
| `SaveMomentType`, `MoveMomentType`, `PickMomentTypeIcon`, `ClearMomentTypeIcon` | `update_moment_type` (`move`; `icon_file` replaces the file pick; `remove_icon`) |
| `DeleteMomentType` | `delete_moment_type` |
| `SaveMoment` | `add_moment` (id 0) / `update_moment`; MCP moments have no player-frame preview (`get_moment_image` falls back to the nearest scene) |
| `DeleteMoment` | `delete_moment` |
| `SaveSceneAs` | `get_scene_image` (returns the image instead of a save dialog) |
| `FilterByActor` | `list_videos` with `actor_ids` |
| `Refresh` | UI-only: the catalog is re-read after every tool |
| `KeywordScene` | UI-only: switches the Keywording pane |
| `SetCatalogView` | UI-only: window layout preference |
| `AddVideoDialog` | UI-only: opens a file dialog (use `index_files`) |
| `OpenDefault`, `ShowInFolder` | UI-only: open OS windows on this machine, not exposed on purpose |
