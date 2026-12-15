//! MCP tools: one `Tool` row per function. The table is both the registry (`tools/list`) and the
//! dispatcher (`tools/call`), so the two cannot drift apart. Tools reach the app only through `Backend`.

use super::Backend;
use crate::app::{fmt_time, portrait_jpeg};
use crate::db::{Actor, Db, Filter, Gender, Moment, MomentQuery, MomentSort, MomentType, RatingCmp, SortBy, Tag, Video};
use crate::export::{self, Field, Format};
use crate::indexer::{self, Job, THUMB_WIDTH};
use crate::maintenance;
use crate::moments::{type_icon_png, NEW_TYPE_COLOR, NEW_TYPE_GLYPH};
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Result of a tool before it is rendered as MCP content.
pub enum Out {
    Json(Value),
    /// JPEG bytes and the JSON text shown next to the image.
    Image(Vec<u8>, Value),
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema of the arguments (always an object schema).
    pub schema: &'static str,
    /// Changes the catalog: `Backend::after_mutation` runs after success.
    pub mutates: bool,
    /// Deletes data (MCP annotation destructiveHint).
    pub destructive: bool,
    pub run: fn(&mut dyn Backend, &Value) -> Result<Out>,
}

const NONE: &str = r#"{"type":"object","properties":{}}"#;
const VIDEO_ID: &str = r#"{"type":"object","properties":{"id":{"type":"integer","description":"Video id"}},"required":["id"]}"#;
const ACTOR_ID: &str = r#"{"type":"object","properties":{"id":{"type":"integer","description":"Actor id"}},"required":["id"]}"#;
const GENRE_ID: &str = r#"{"type":"object","properties":{"id":{"type":"integer","description":"Genre id"}},"required":["id"]}"#;
const SCENE_ID: &str = r#"{"type":"object","properties":{"scene_id":{"type":"integer","description":"Scene id"}},"required":["scene_id"]}"#;
const MOMENT_TYPE_ID: &str = r#"{"type":"object","properties":{"id":{"type":"integer","description":"Moment type id"}},"required":["id"]}"#;
const MOMENT_ID: &str = r#"{"type":"object","properties":{"id":{"type":"integer","description":"Moment id"}},"required":["id"]}"#;

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "catalog_info",
        description: "Catalog totals (videos, size), counts of genres, actors and keywords, and indexing state.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_catalog_info,
    },
    Tool {
        name: "list_videos",
        description: "Find videos. Content fields are OR-ed, genre / rating / keywords / cast are AND-ed (like Filter Videos).",
        schema: r#"{"type":"object","properties":{
            "text":{"type":"string","description":"Matches title, path, description, link, keyword or cast member name"},
            "title":{"type":"string"},"description":{"type":"string"},"link":{"type":"string"},"path":{"type":"string"},
            "keyword":{"type":"string","description":"Keyword name contains this text"},
            "actor":{"type":"string","description":"Cast member name contains this text"},
            "genre_id":{"type":"integer"},
            "rating":{"type":"integer","minimum":0,"maximum":5},
            "rating_cmp":{"type":"string","enum":["above_or_equal","below_or_equal","equal"]},
            "tag_ids":{"type":"array","items":{"type":"integer"}},
            "tags_all":{"type":"boolean","description":"true = video must have all keywords"},
            "actor_ids":{"type":"array","items":{"type":"integer"}},
            "moment_type_ids":{"type":"array","items":{"type":"integer"},"description":"Videos with a moment of any of these types"},
            "sort":{"type":"string","enum":["id","title","length","path","rating","added","size","link","views","moments"]},
            "desc":{"type":"boolean"},
            "limit":{"type":"integer","minimum":1,"maximum":1000},
            "offset":{"type":"integer","minimum":0}}}"#,
        mutates: false,
        destructive: false,
        run: t_list_videos,
    },
    Tool {
        name: "get_video",
        description: "Details of one video with its keywords, cast and scenes.",
        schema: VIDEO_ID,
        mutates: false,
        destructive: false,
        run: t_get_video,
    },
    Tool {
        name: "get_video_cover",
        description: "Cover image of a video.",
        schema: VIDEO_ID,
        mutates: false,
        destructive: false,
        run: t_get_video_cover,
    },
    Tool {
        name: "get_scene_image",
        description: "Image of one scene (thumbnail).",
        schema: SCENE_ID,
        mutates: false,
        destructive: false,
        run: t_get_scene_image,
    },
    Tool {
        name: "list_keywords",
        description: "All keywords (tags) in the catalog.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_list_keywords,
    },
    Tool {
        name: "list_genres",
        description: "All genres.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_list_genres,
    },
    Tool {
        name: "list_actors",
        description: "Actors, optionally those whose name contains the text.",
        schema: r#"{"type":"object","properties":{"name":{"type":"string"}}}"#,
        mutates: false,
        destructive: false,
        run: t_list_actors,
    },
    Tool {
        name: "get_actor",
        description: "One actor with the videos they appear in.",
        schema: ACTOR_ID,
        mutates: false,
        destructive: false,
        run: t_get_actor,
    },
    Tool {
        name: "get_actor_portrait",
        description: "Portrait image of an actor.",
        schema: ACTOR_ID,
        mutates: false,
        destructive: false,
        run: t_get_actor_portrait,
    },
    Tool {
        name: "update_video",
        description: "Change title, description, link, genre (0 = none) or rating (0-5) of a video. Only given fields change.",
        schema: r#"{"type":"object","properties":{
            "id":{"type":"integer"},"title":{"type":"string"},"description":{"type":"string"},"link":{"type":"string"},
            "genre_id":{"type":"integer","description":"0 = no genre"},
            "rating":{"type":"integer","minimum":0,"maximum":5}},"required":["id"]}"#,
        mutates: true,
        destructive: false,
        run: t_update_video,
    },
    Tool {
        name: "remove_video",
        description: "Remove the video from the catalog. The file is kept on disk.",
        schema: VIDEO_ID,
        mutates: true,
        destructive: true,
        run: t_remove_video,
    },
    Tool {
        name: "add_video_keyword",
        description: "Add a keyword to a video.",
        schema: r#"{"type":"object","properties":{"video_id":{"type":"integer"},"name":{"type":"string"}},"required":["video_id","name"]}"#,
        mutates: true,
        destructive: false,
        run: t_add_video_keyword,
    },
    Tool {
        name: "remove_video_keyword",
        description: "Remove a keyword from a video.",
        schema: r#"{"type":"object","properties":{"video_id":{"type":"integer"},"name":{"type":"string"}},"required":["video_id","name"]}"#,
        mutates: true,
        destructive: false,
        run: t_remove_video_keyword,
    },
    Tool {
        name: "add_scene_keyword",
        description: "Add a keyword to scenes.",
        schema: r#"{"type":"object","properties":{"scene_ids":{"type":"array","items":{"type":"integer"}},"name":{"type":"string"}},"required":["scene_ids","name"]}"#,
        mutates: true,
        destructive: false,
        run: t_add_scene_keyword,
    },
    Tool {
        name: "remove_scene_keyword",
        description: "Remove a keyword from scenes.",
        schema: r#"{"type":"object","properties":{"scene_ids":{"type":"array","items":{"type":"integer"}},"name":{"type":"string"}},"required":["scene_ids","name"]}"#,
        mutates: true,
        destructive: false,
        run: t_remove_scene_keyword,
    },
    Tool {
        name: "add_scene",
        description: "Grab a frame of the video at the given second and store it as a new scene (Capture).",
        schema: r#"{"type":"object","properties":{"video_id":{"type":"integer"},"time":{"type":"number","minimum":0,"description":"Seconds"}},"required":["video_id","time"]}"#,
        mutates: true,
        destructive: false,
        run: t_add_scene,
    },
    Tool {
        name: "delete_scenes",
        description: "Delete scenes (thumbnails) of a video.",
        schema: r#"{"type":"object","properties":{"scene_ids":{"type":"array","items":{"type":"integer"}}},"required":["scene_ids"]}"#,
        mutates: true,
        destructive: true,
        run: t_delete_scenes,
    },
    Tool {
        name: "set_cover_from_scene",
        description: "Use a scene as the cover of its video.",
        schema: r#"{"type":"object","properties":{"video_id":{"type":"integer"},"scene_id":{"type":"integer"}},"required":["video_id","scene_id"]}"#,
        mutates: true,
        destructive: false,
        run: t_set_cover_from_scene,
    },
    Tool {
        name: "create_actor",
        description: "Create an actor. Portrait: from a scene or from a local image file. cast_video_id adds them to that video's cast.",
        schema: r#"{"type":"object","properties":{
            "first":{"type":"string"},"last":{"type":"string"},"bio":{"type":"string"},"link":{"type":"string"},
            "gender":{"type":"string","enum":["not_set","male","female"]},
            "portrait_scene_id":{"type":"integer"},"portrait_file":{"type":"string","description":"Local jpg/png path"},
            "cast_video_id":{"type":"integer"}},"required":["first"]}"#,
        mutates: true,
        destructive: false,
        run: t_create_actor,
    },
    Tool {
        name: "update_actor",
        description: "Change fields or portrait of an actor. Only given fields change.",
        schema: r#"{"type":"object","properties":{
            "id":{"type":"integer"},"first":{"type":"string"},"last":{"type":"string"},"bio":{"type":"string"},
            "link":{"type":"string"},"gender":{"type":"string","enum":["not_set","male","female"]},
            "portrait_scene_id":{"type":"integer"},"portrait_file":{"type":"string"}},"required":["id"]}"#,
        mutates: true,
        destructive: false,
        run: t_update_actor,
    },
    Tool {
        name: "delete_actor",
        description: "Delete an actor and their cast entries.",
        schema: ACTOR_ID,
        mutates: true,
        destructive: true,
        run: t_delete_actor,
    },
    Tool {
        name: "add_cast",
        description: "Add an actor to the cast of a video.",
        schema: r#"{"type":"object","properties":{"video_id":{"type":"integer"},"actor_id":{"type":"integer"}},"required":["video_id","actor_id"]}"#,
        mutates: true,
        destructive: false,
        run: t_add_cast,
    },
    Tool {
        name: "remove_cast",
        description: "Remove an actor from the cast of a video.",
        schema: r#"{"type":"object","properties":{"video_id":{"type":"integer"},"actor_id":{"type":"integer"}},"required":["video_id","actor_id"]}"#,
        mutates: true,
        destructive: false,
        run: t_remove_cast,
    },
    Tool {
        name: "create_genre",
        description: "Create a genre (returns the existing one if the name is taken).",
        schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}"#,
        mutates: true,
        destructive: false,
        run: t_create_genre,
    },
    Tool {
        name: "rename_genre",
        description: "Rename a genre.",
        schema: r#"{"type":"object","properties":{"id":{"type":"integer"},"name":{"type":"string"}},"required":["id","name"]}"#,
        mutates: true,
        destructive: false,
        run: t_rename_genre,
    },
    Tool {
        name: "delete_genre",
        description: "Delete a genre. Videos of this genre lose it.",
        schema: GENRE_ID,
        mutates: true,
        destructive: true,
        run: t_delete_genre,
    },
    Tool {
        name: "add_default_genres",
        description: "Add the default genres the original program creates (missing ones only).",
        schema: NONE,
        mutates: true,
        destructive: false,
        run: t_add_default_genres,
    },
    Tool {
        name: "list_moment_types",
        description: "Moment types (kinds of marked intervals, e.g. \"Funny moment\") in list order; the first nine are keys 1-9 in the GUI.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_list_moment_types,
    },
    Tool {
        name: "add_moment_type",
        description: "Add a moment type at the end of the list.",
        schema: r##"{"type":"object","properties":{
            "name":{"type":"string"},
            "color":{"type":"string","description":"#RRGGBB (default #90a4ae)"},
            "glyph":{"type":"string","description":"One emoji / symbol shown as the icon (default 📌)"},
            "icon_file":{"type":"string","description":"Local PNG / JPG used as the icon instead of the glyph"}},"required":["name"]}"##,
        mutates: true,
        destructive: false,
        run: t_add_moment_type,
    },
    Tool {
        name: "update_moment_type",
        description: "Change name, colour, glyph, icon image or list position of a moment type.",
        schema: r##"{"type":"object","properties":{
            "id":{"type":"integer"},
            "name":{"type":"string"},
            "color":{"type":"string","description":"#RRGGBB"},
            "glyph":{"type":"string"},
            "icon_file":{"type":"string","description":"Local PNG / JPG used as the icon instead of the glyph"},
            "remove_icon":{"type":"boolean","description":"Drop the icon image, show the glyph again"},
            "move":{"type":"string","enum":["up","down"],"description":"One place earlier / later in the list"}},"required":["id"]}"##,
        mutates: true,
        destructive: false,
        run: t_update_moment_type,
    },
    Tool {
        name: "delete_moment_type",
        description: "Delete a moment type. Refused while moments use it.",
        schema: MOMENT_TYPE_ID,
        mutates: true,
        destructive: true,
        run: t_delete_moment_type,
    },
    Tool {
        name: "list_moments",
        description: "Find moments (typed intervals of videos). Text matches comment, video title or type name; types are OR-ed.",
        schema: r#"{"type":"object","properties":{
            "video_id":{"type":"integer","description":"Only moments of this video"},
            "text":{"type":"string"},
            "type_ids":{"type":"array","items":{"type":"integer"}},
            "sort":{"type":"string","enum":["video","type","created","length"],"description":"Default: video title, then start"},
            "desc":{"type":"boolean"},
            "limit":{"type":"integer","minimum":1,"maximum":1000},
            "offset":{"type":"integer","minimum":0}}}"#,
        mutates: false,
        destructive: false,
        run: t_list_moments,
    },
    Tool {
        name: "get_moment_image",
        description: "Preview of a moment: the player frame at its start, else the nearest scene of its video.",
        schema: MOMENT_ID,
        mutates: false,
        destructive: false,
        run: t_get_moment_image,
    },
    Tool {
        name: "add_moment",
        description: "Mark an interval of a video with a moment type.",
        schema: r#"{"type":"object","properties":{
            "video_id":{"type":"integer"},
            "type_id":{"type":"integer"},
            "start":{"type":"number","minimum":0,"description":"Seconds"},
            "end":{"type":"number","description":"Seconds, after start"},
            "comment":{"type":"string"}},"required":["video_id","type_id","start","end"]}"#,
        mutates: true,
        destructive: false,
        run: t_add_moment,
    },
    Tool {
        name: "update_moment",
        description: "Change type, interval or comment of a moment.",
        schema: r#"{"type":"object","properties":{
            "id":{"type":"integer"},
            "type_id":{"type":"integer"},
            "start":{"type":"number","minimum":0},
            "end":{"type":"number"},
            "comment":{"type":"string"}},"required":["id"]}"#,
        mutates: true,
        destructive: false,
        run: t_update_moment,
    },
    Tool {
        name: "delete_moment",
        description: "Delete a moment.",
        schema: MOMENT_ID,
        mutates: true,
        destructive: true,
        run: t_delete_moment,
    },
    Tool {
        name: "play_moment",
        description: "Play the moment's video from the moment's start in the GUI player (needs --mcp-port).",
        schema: MOMENT_ID,
        mutates: false,
        destructive: false,
        run: t_play_moment,
    },
    Tool {
        name: "check_catalog",
        description: "Find missing files and duplicates (same size, length and sampled content). Refreshes stored file sizes.",
        schema: NONE,
        mutates: true,
        destructive: false,
        run: t_check_catalog,
    },
    Tool {
        name: "export_videos",
        description: "Write every video of the catalog to a local .xlsx, .csv or .json file (File > Export Video List). \
                      Fields: title, actors, tags, path, length_seconds, quality (resolution, empty for videos indexed before it was stored), size_bytes.",
        schema: r#"{"type":"object","properties":{
            "path":{"type":"string","description":"Output file; its extension must match the format. An existing file is refused unless overwrite is true"},
            "overwrite":{"type":"boolean","description":"Replace an existing file (default false)"},
            "format":{"type":"string","enum":["xlsx","csv","json"],"description":"Default: from the file extension"},
            "fields":{"type":"array","items":{"type":"string","enum":["title","actors","tags","path","length_seconds","quality","size_bytes"]},
                      "description":"Columns to include (default: all)"}},"required":["path"]}"#,
        mutates: false,
        destructive: true,
        run: t_export_videos,
    },
    Tool {
        name: "index_files",
        description: "Start indexing video files or folders in the background (Add Videos). Already cataloged files are skipped.",
        schema: r#"{"type":"object","properties":{
            "paths":{"type":"array","items":{"type":"string"},"description":"Files or folders"},
            "recursive":{"type":"boolean","description":"Include subfolders (default true)"},
            "interval":{"type":"number","description":"Seconds between scenes (default: catalog setting, 60)"},
            "keywords":{"type":"array","items":{"type":"string"}},
            "genre":{"type":"string"},
            "rating":{"type":"integer","minimum":0,"maximum":5}},"required":["paths"]}"#,
        mutates: false,
        destructive: false,
        run: t_index_files,
    },
    Tool {
        name: "index_status",
        description: "Progress and log of the running indexing job.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_index_status,
    },
    Tool {
        name: "index_cancel",
        description: "Cancel the running indexing job. Videos already added stay.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_index_cancel,
    },
    Tool {
        name: "save_catalog",
        description: "Save the catalog now.",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_save_catalog,
    },
    Tool {
        name: "select_video",
        description: "Select a video in the open GUI (needs --mcp-port).",
        schema: VIDEO_ID,
        mutates: false,
        destructive: false,
        run: t_select_video,
    },
    Tool {
        name: "play_video",
        description: "Play a video from a time in the GUI player (needs --mcp-port).",
        schema: r#"{"type":"object","properties":{"id":{"type":"integer"},"time":{"type":"number","minimum":0,"description":"Seconds"}},"required":["id"]}"#,
        mutates: false,
        destructive: false,
        run: t_play_video,
    },
    Tool {
        name: "stop_player",
        description: "Stop playback in the GUI player (needs --mcp-port).",
        schema: NONE,
        mutates: false,
        destructive: false,
        run: t_stop_player,
    },
];

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

/// Entries of `tools/list`.
pub fn list() -> Vec<Value> {
    TOOLS
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": serde_json::from_str::<Value>(t.schema).unwrap_or(Value::Null),
                "annotations": {"readOnlyHint": !t.mutates, "destructiveHint": t.destructive},
            })
        })
        .collect()
}

/// Runs a tool and renders its result as MCP `tools/call` content. Err = tool failure (shown with isError).
pub fn call(b: &mut dyn Backend, name: &str, args: &Value) -> Result<Value> {
    let tool = find(name).ok_or_else(|| anyhow!("Unknown tool: {name}"))?;
    let out = (tool.run)(b, args)?;
    if tool.mutates {
        b.after_mutation()?;
    }
    Ok(render(out))
}

fn render(out: Out) -> Value {
    match out {
        Out::Json(v) => {
            let text = serde_json::to_string_pretty(&v).unwrap_or_default();
            let structured = if v.is_object() { v } else { json!({"items": v}) };
            json!({"content": [{"type": "text", "text": text}], "structuredContent": structured})
        }
        Out::Image(jpeg, v) => json!({"content": [
            {"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(jpeg), "mimeType": "image/jpeg"},
            {"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()},
        ]}),
    }
}

// ---------- argument helpers ----------

fn req_i64(a: &Value, k: &str) -> Result<i64> {
    a.get(k).and_then(Value::as_i64).ok_or_else(|| anyhow!("Missing or invalid argument '{k}' (integer)"))
}

fn opt_i64(a: &Value, k: &str) -> Result<Option<i64>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or_else(|| anyhow!("Argument '{k}' must be an integer")),
    }
}

fn req_f64(a: &Value, k: &str) -> Result<f64> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| anyhow!("Missing or invalid argument '{k}' (number)"))
}

fn opt_f64(a: &Value, k: &str) -> Result<Option<f64>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| anyhow!("Argument '{k}' must be a number")),
    }
}

fn opt_bool(a: &Value, k: &str) -> Result<Option<bool>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| anyhow!("Argument '{k}' must be true or false")),
    }
}

/// Trimmed string; absent = None.
fn opt_str(a: &Value, k: &str) -> Result<Option<String>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
        Some(_) => bail!("Argument '{k}' must be a string"),
    }
}

fn req_str(a: &Value, k: &str) -> Result<String> {
    match opt_str(a, k)? {
        Some(s) if !s.is_empty() => Ok(s),
        Some(_) => bail!("Argument '{k}' must not be empty"),
        None => bail!("Missing argument '{k}'"),
    }
}

fn i64_list(a: &Value, k: &str) -> Result<Vec<i64>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(xs)) => xs
            .iter()
            .map(|x| x.as_i64().ok_or_else(|| anyhow!("Argument '{k}' must be a list of integers")))
            .collect(),
        Some(_) => bail!("Argument '{k}' must be a list of integers"),
    }
}

fn str_list(a: &Value, k: &str) -> Result<Vec<String>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(xs)) => xs
            .iter()
            .map(|x| x.as_str().map(|s| s.trim().to_string()).ok_or_else(|| anyhow!("Argument '{k}' must be a list of strings")))
            .collect(),
        Some(_) => bail!("Argument '{k}' must be a list of strings"),
    }
}

fn rating_arg(v: i64) -> Result<i64> {
    if (0..=5).contains(&v) {
        Ok(v)
    } else {
        bail!("Rating must be 0..5")
    }
}

/// "#RRGGBB" (or without '#').
fn color_arg(a: &Value) -> Result<Option<[u8; 3]>> {
    let Some(s) = opt_str(a, "color")? else { return Ok(None) };
    let hex = s.strip_prefix('#').unwrap_or(&s);
    let bad = || anyhow!("Argument 'color' must be #RRGGBB");
    if hex.len() != 6 || !hex.is_ascii() {
        return Err(bad());
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| bad());
    Ok(Some([part(0)?, part(2)?, part(4)?]))
}

/// `icon_file` read and shrunk like the dialog's "From file...".
fn icon_arg(a: &Value) -> Result<Option<Vec<u8>>> {
    let Some(p) = opt_str(a, "icon_file")? else { return Ok(None) };
    let img = image::open(&p).map_err(|e| anyhow!("Cannot read image {p}: {e}"))?;
    Ok(Some(type_icon_png(img)?))
}

fn non_empty_ids(ids: Vec<i64>, k: &str) -> Result<Vec<i64>> {
    if ids.is_empty() {
        bail!("Argument '{k}' must not be empty");
    }
    Ok(ids)
}

// ---------- lookups (not found = error) ----------

fn video_or_err(db: &Db, id: i64) -> Result<Video> {
    db.video(id)?.ok_or_else(|| anyhow!("Video {id} not found"))
}

fn actor_or_err(db: &Db, id: i64) -> Result<Actor> {
    db.actors()?.into_iter().find(|a| a.id == id).ok_or_else(|| anyhow!("Actor {id} not found"))
}

fn genre_or_err(db: &Db, id: i64) -> Result<Tag> {
    db.genres()?.into_iter().find(|g| g.id == id).ok_or_else(|| anyhow!("Genre {id} not found"))
}

fn scene_or_err(db: &Db, id: i64) -> Result<()> {
    db.thumb_image(id)?.map(|_| ()).ok_or_else(|| anyhow!("Scene {id} not found"))
}

fn moment_type_or_err(db: &Db, id: i64) -> Result<MomentType> {
    db.moment_type(id)?.ok_or_else(|| anyhow!("Moment type {id} not found"))
}

fn moment_or_err(db: &Db, id: i64) -> Result<Moment> {
    db.moment(id)?.ok_or_else(|| anyhow!("Moment {id} not found"))
}

fn tag_by_name(db: &Db, name: &str) -> Result<Tag> {
    db.all_tags()?
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| anyhow!("Keyword '{name}' not found"))
}

// ---------- JSON shapes ----------

fn video_json(v: &Video, genres: &[Tag]) -> Value {
    json!({
        "id": v.id,
        "title": v.title,
        "path": v.path,
        "length_seconds": v.length,
        "length": fmt_time(v.length),
        "description": v.description,
        "rating": v.rating,
        "genre_id": v.genre,
        "genre": v.genre.and_then(|g| genres.iter().find(|t| t.id == g)).map(|t| t.name.clone()),
        "link": v.link,
        "added": v.index_time,
        "file_size": v.file_size,
        "views": v.views,
        "last_viewed": v.last_viewed,
        "moments": v.moments,
    })
}

fn color_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn moment_type_json(t: &MomentType) -> Value {
    json!({"id": t.id, "name": t.name, "color": color_hex(t.color), "glyph": t.glyph, "has_icon": t.has_icon, "order": t.order})
}

fn moment_json(m: &Moment, types: &[MomentType]) -> Value {
    json!({
        "id": m.id,
        "video_id": m.video_id,
        "type_id": m.type_id,
        "type": types.iter().find(|t| t.id == m.type_id).map(|t| t.name.clone()),
        "start": m.start,
        "end": m.end,
        "start_text": fmt_time(m.start),
        "end_text": fmt_time(m.end),
        "comment": m.comment,
        "has_image": m.has_image,
        "created": m.created,
    })
}

/// Short form for lists of videos (duplicates, missing files).
fn brief(v: &Video) -> Value {
    json!({"id": v.id, "title": v.title, "path": v.path, "file_size": v.file_size, "length_seconds": v.length})
}

fn gender_str(g: Gender) -> &'static str {
    match g {
        Gender::NotSet => "not_set",
        Gender::Male => "male",
        Gender::Female => "female",
    }
}

fn actor_json(a: &Actor) -> Value {
    json!({
        "id": a.id,
        "first": a.first,
        "last": a.last,
        "name": a.name(),
        "gender": gender_str(a.gender),
        "bio": a.bio,
        "link": a.link,
        "video_count": a.videos,
    })
}

fn tag_json(t: &Tag) -> Value {
    json!({"id": t.id, "name": t.name})
}

fn names(tags: Vec<Tag>) -> Vec<String> {
    tags.into_iter().map(|t| t.name).collect()
}

// ---------- videos ----------

fn t_catalog_info(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let db = b.db()?;
    let (videos, bytes) = db.totals()?;
    let info = json!({
        "videos": videos,
        "total_size_bytes": bytes,
        "genres": db.genres()?.len(),
        "actors": db.actors()?.len(),
        "keywords": db.all_tags()?.len(),
        "catalog_path": b.catalog_path().map(|p| p.display().to_string()),
        "indexing": b.index_status().running,
    });
    Ok(Out::Json(info))
}

fn t_list_videos(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let db = b.db()?;
    let mut f = Filter::default();
    if let Some(x) = opt_str(a, "title")? {
        f.title = x;
    }
    if let Some(x) = opt_str(a, "description")? {
        f.description = x;
    }
    if let Some(x) = opt_str(a, "link")? {
        f.link = x;
    }
    if let Some(x) = opt_str(a, "path")? {
        f.path = x;
    }
    if let Some(x) = opt_str(a, "keyword")? {
        f.keyword = x;
    }
    if let Some(x) = opt_str(a, "actor")? {
        f.actor = x;
    }
    if let Some(t) = opt_str(a, "text")? {
        f.title = t.clone();
        f.path = t.clone();
        f.description = t.clone();
        f.link = t.clone();
        f.keyword = t.clone();
        f.actor = t;
    }
    f.genre = opt_i64(a, "genre_id")?;
    f.rating = rating_arg(opt_i64(a, "rating")?.unwrap_or(0))?;
    f.rating_cmp = match opt_str(a, "rating_cmp")?.as_deref() {
        None | Some("above_or_equal") => RatingCmp::AboveOrEqual,
        Some("below_or_equal") => RatingCmp::BelowOrEqual,
        Some("equal") => RatingCmp::Equal,
        Some(o) => bail!("Unknown rating_cmp: {o}"),
    };
    f.tag_ids = i64_list(a, "tag_ids")?;
    f.tags_all = opt_bool(a, "tags_all")?.unwrap_or(false);
    f.actor_ids = i64_list(a, "actor_ids")?;
    f.moment_type_ids = i64_list(a, "moment_type_ids")?;
    f.sort = match opt_str(a, "sort")?.as_deref() {
        None | Some("title") => SortBy::Title,
        Some("id") => SortBy::Id,
        Some("length") => SortBy::Length,
        Some("path") => SortBy::Path,
        Some("rating") => SortBy::Rating,
        Some("added") => SortBy::Added,
        Some("size") => SortBy::Size,
        Some("link") => SortBy::Link,
        Some("views") => SortBy::Views,
        Some("moments") => SortBy::Moments,
        Some(o) => bail!("Unknown sort: {o}"),
    };
    f.desc = opt_bool(a, "desc")?.unwrap_or(false);
    let limit = opt_i64(a, "limit")?.unwrap_or(100).clamp(1, 1000) as usize;
    let offset = opt_i64(a, "offset")?.unwrap_or(0).max(0) as usize;

    let genres = db.genres()?;
    let all = db.list_videos(&f)?;
    let videos: Vec<Value> = all.iter().skip(offset).take(limit).map(|v| video_json(v, &genres)).collect();
    Ok(Out::Json(json!({"total": all.len(), "offset": offset, "videos": videos})))
}

fn t_get_video(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    let v = video_or_err(db, id)?;
    let genres = db.genres()?;
    let mut scene_keywords: HashMap<i64, Vec<String>> = HashMap::new();
    for (tid, name) in db.scene_tags_for_video(id)? {
        scene_keywords.entry(tid).or_default().push(name);
    }
    let scenes: Vec<Value> = db
        .thumbs(id)?
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "time": t.time,
                "time_text": fmt_time(t.time),
                "keywords": scene_keywords.get(&t.id).cloned().unwrap_or_default(),
            })
        })
        .collect();
    let cast: Vec<Value> = db.cast(id)?.iter().map(actor_json).collect();
    let mut out = video_json(&v, &genres);
    out["keywords"] = json!(names(db.video_tags(id)?));
    out["cast"] = json!(cast);
    out["scenes"] = json!(scenes);
    Ok(Out::Json(out))
}

fn t_get_video_cover(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    video_or_err(db, id)?;
    let img = db.video_cover(id)?.ok_or_else(|| anyhow!("Video {id} has no cover"))?;
    Ok(Out::Image(img, json!({"video_id": id})))
}

fn t_get_scene_image(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "scene_id")?;
    let img = b.db()?.thumb_image(id)?.ok_or_else(|| anyhow!("Scene {id} not found"))?;
    Ok(Out::Image(img, json!({"scene_id": id})))
}

fn t_update_video(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    let mut v = video_or_err(db, id)?;
    if let Some(x) = opt_str(a, "title")? {
        v.title = x;
    }
    if let Some(x) = opt_str(a, "description")? {
        v.description = x;
    }
    if let Some(x) = opt_str(a, "link")? {
        v.link = x;
    }
    if let Some(g) = opt_i64(a, "genre_id")? {
        v.genre = if g == 0 {
            None
        } else {
            genre_or_err(db, g)?;
            Some(g)
        };
    }
    if let Some(r) = opt_i64(a, "rating")? {
        v.rating = rating_arg(r)?;
    }
    db.update_video(&v)?;
    let genres = db.genres()?;
    Ok(Out::Json(video_json(&v, &genres)))
}

fn t_remove_video(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    if b.index_status().running {
        bail!("{}", indexer::REMOVE_WHILE_INDEXING);
    }
    let db = b.db()?;
    video_or_err(db, id)?;
    db.delete_video(id)?;
    Ok(Out::Json(json!({"removed": id, "note": "file kept on disk"})))
}

fn t_add_video_keyword(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let vid = req_i64(a, "video_id")?;
    let name = req_str(a, "name")?;
    let db = b.db()?;
    video_or_err(db, vid)?;
    db.add_video_tag(vid, &name)?;
    Ok(Out::Json(json!({"video_id": vid, "keywords": names(db.video_tags(vid)?)})))
}

fn t_remove_video_keyword(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let vid = req_i64(a, "video_id")?;
    let name = req_str(a, "name")?;
    let db = b.db()?;
    video_or_err(db, vid)?;
    let tag = tag_by_name(db, &name)?;
    db.remove_video_tag(vid, tag.id)?;
    Ok(Out::Json(json!({"video_id": vid, "keywords": names(db.video_tags(vid)?)})))
}

fn t_add_scene_keyword(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let ids = non_empty_ids(i64_list(a, "scene_ids")?, "scene_ids")?;
    let name = req_str(a, "name")?;
    let db = b.db()?;
    for id in &ids {
        scene_or_err(db, *id)?;
    }
    for id in &ids {
        db.add_thumb_tag(*id, &name)?;
    }
    Ok(Out::Json(json!({"tagged": ids.len(), "keyword": name})))
}

fn t_remove_scene_keyword(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let ids = non_empty_ids(i64_list(a, "scene_ids")?, "scene_ids")?;
    let name = req_str(a, "name")?;
    let db = b.db()?;
    let tag = tag_by_name(db, &name)?;
    for id in &ids {
        scene_or_err(db, *id)?;
    }
    for id in &ids {
        db.remove_thumb_tag(*id, tag.id)?;
    }
    Ok(Out::Json(json!({"untagged": ids.len(), "keyword": name})))
}

fn t_add_scene(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let vid = req_i64(a, "video_id")?;
    let t = req_f64(a, "time")?;
    let db = b.db()?;
    let v = video_or_err(db, vid)?;
    if t < 0.0 || (v.length > 0.0 && t > v.length) {
        bail!("time must be between 0 and {} seconds", v.length);
    }
    if !Path::new(&v.path).is_file() {
        bail!("File not found: {}", v.path);
    }
    let jpg = indexer::grab_frame(Path::new(&v.path), t, THUMB_WIDTH)?;
    let (w, h) = indexer::jpeg_size(&jpg);
    let id = db.insert_thumb(vid, t, &jpg, w, h)?;
    Ok(Out::Json(json!({"scene_id": id, "time": t, "time_text": fmt_time(t)})))
}

fn t_delete_scenes(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let ids = non_empty_ids(i64_list(a, "scene_ids")?, "scene_ids")?;
    let db = b.db()?;
    for id in &ids {
        scene_or_err(db, *id)?;
    }
    for id in &ids {
        db.delete_thumb(*id)?;
    }
    Ok(Out::Json(json!({"deleted": ids.len()})))
}

fn t_set_cover_from_scene(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let vid = req_i64(a, "video_id")?;
    let sid = req_i64(a, "scene_id")?;
    let db = b.db()?;
    video_or_err(db, vid)?;
    scene_or_err(db, sid)?;
    db.set_cover_from_thumb(vid, sid)?;
    Ok(Out::Json(json!({"video_id": vid, "scene_id": sid})))
}

fn t_check_catalog(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let check = maintenance::check(b.db()?)?;
    Ok(Out::Json(json!({
        "missing": check.missing.iter().map(brief).collect::<Vec<_>>(),
        "duplicates": check.duplicates.iter().map(|g| g.iter().map(brief).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "sizes_updated": check.sizes_updated,
    })))
}

fn t_export_videos(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let path = PathBuf::from(req_str(a, "path")?);
    let format = match opt_str(a, "format")? {
        Some(f) => Format::parse(&f).ok_or_else(|| anyhow!("Unknown format '{f}' (xlsx, csv or json)"))?,
        None => path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Format::parse)
            .ok_or_else(|| anyhow!("Cannot tell the format from the file name: pass 'format' (xlsx, csv or json)"))?,
    };
    if Format::parse(path.extension().and_then(|e| e.to_str()).unwrap_or("")) != Some(format) {
        bail!("File name must end with .{} for this format", format.ext());
    }
    if path.exists() && !opt_bool(a, "overwrite")?.unwrap_or(false) {
        bail!("File already exists: {} (pass overwrite: true to replace it)", path.display());
    }
    let names = str_list(a, "fields")?;
    let fields = if names.is_empty() {
        Field::ALL.to_vec()
    } else {
        names.iter().map(|n| Field::parse(n).ok_or_else(|| anyhow!("Unknown field '{n}'"))).collect::<Result<Vec<_>>>()?
    };
    let videos = export::export(b.db()?, &fields, format, &path)?;
    Ok(Out::Json(json!({"path": path.to_string_lossy(), "format": format.ext(), "videos": videos})))
}

// ---------- keywords, genres ----------

fn t_list_keywords(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let tags: Vec<Value> = b.db()?.all_tags()?.iter().map(tag_json).collect();
    Ok(Out::Json(json!({"keywords": tags})))
}

fn t_list_genres(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let tags: Vec<Value> = b.db()?.genres()?.iter().map(tag_json).collect();
    Ok(Out::Json(json!({"genres": tags})))
}

fn t_create_genre(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let name = req_str(a, "name")?;
    let id = b.db()?.genre_id(&name)?;
    Ok(Out::Json(json!({"id": id, "name": name})))
}

fn t_rename_genre(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let name = req_str(a, "name")?;
    let db = b.db()?;
    genre_or_err(db, id)?;
    db.rename_genre(id, &name)?;
    Ok(Out::Json(json!({"id": id, "name": name})))
}

fn t_delete_genre(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    genre_or_err(db, id)?;
    db.delete_genre(id)?;
    Ok(Out::Json(json!({"deleted": id})))
}

fn t_add_default_genres(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let added = b.db()?.add_default_genres()?;
    Ok(Out::Json(json!({"added": added})))
}

// ---------- moments ----------

fn t_list_moment_types(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let types: Vec<Value> = b.db()?.moment_types()?.iter().map(moment_type_json).collect();
    Ok(Out::Json(json!({"moment_types": types})))
}

fn t_add_moment_type(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let name = req_str(a, "name")?;
    let color = color_arg(a)?.unwrap_or(NEW_TYPE_COLOR);
    let glyph = opt_str(a, "glyph")?.unwrap_or_else(|| NEW_TYPE_GLYPH.into());
    // Read the image first: a bad file adds nothing.
    let icon = icon_arg(a)?;
    let db = b.db()?;
    let id = db.insert_moment_type(&name, color, &glyph)?;
    if let Some(png) = icon {
        db.set_moment_type_icon(id, Some(&png))?;
    }
    Ok(Out::Json(moment_type_json(&moment_type_or_err(db, id)?)))
}

fn t_update_moment_type(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let color = color_arg(a)?;
    let icon = icon_arg(a)?;
    let remove_icon = opt_bool(a, "remove_icon")?.unwrap_or(false);
    if icon.is_some() && remove_icon {
        bail!("Use either 'icon_file' or 'remove_icon'");
    }
    let up = match opt_str(a, "move")?.as_deref() {
        None => None,
        Some("up") => Some(true),
        Some("down") => Some(false),
        Some(o) => bail!("Unknown move: {o}"),
    };
    let db = b.db()?;
    let mut t = moment_type_or_err(db, id)?;
    if let Some(name) = opt_str(a, "name")? {
        t.name = name;
    }
    if let Some(c) = color {
        t.color = c;
    }
    if let Some(g) = opt_str(a, "glyph")? {
        t.glyph = g;
    }
    db.update_moment_type(&t)?;
    if icon.is_some() || remove_icon {
        db.set_moment_type_icon(id, icon.as_deref())?;
    }
    if let Some(up) = up {
        db.move_moment_type(id, up)?;
    }
    Ok(Out::Json(moment_type_json(&moment_type_or_err(db, id)?)))
}

fn t_delete_moment_type(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    b.db()?.delete_moment_type(id)?;
    Ok(Out::Json(json!({"deleted": id})))
}

fn t_list_moments(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let video = opt_i64(a, "video_id")?;
    let q = MomentQuery {
        text: opt_str(a, "text")?.unwrap_or_default(),
        type_ids: i64_list(a, "type_ids")?,
        sort: match opt_str(a, "sort")?.as_deref() {
            None | Some("video") => MomentSort::Video,
            Some("type") => MomentSort::Type,
            Some("created") => MomentSort::Created,
            Some("length") => MomentSort::Length,
            Some(o) => bail!("Unknown sort: {o}"),
        },
        desc: opt_bool(a, "desc")?.unwrap_or(false),
    };
    let limit = opt_i64(a, "limit")?.unwrap_or(100).clamp(1, 1000) as usize;
    let offset = opt_i64(a, "offset")?.unwrap_or(0).max(0) as usize;
    let db = b.db()?;
    if let Some(v) = video {
        video_or_err(db, v)?;
    }
    let types = db.moment_types()?;
    let rows: Vec<_> = db.search_moments(&q)?.into_iter().filter(|r| video.map_or(true, |v| r.moment.video_id == v)).collect();
    let moments: Vec<Value> = rows
        .iter()
        .skip(offset)
        .take(limit)
        .map(|r| {
            let mut m = moment_json(&r.moment, &types);
            m["video_title"] = json!(r.video_title);
            m
        })
        .collect();
    Ok(Out::Json(json!({"total": rows.len(), "offset": offset, "moments": moments})))
}

fn t_get_moment_image(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    moment_or_err(db, id)?;
    let img = db.moment_preview(id)?.ok_or_else(|| anyhow!("Moment {id} has no image and its video no scenes"))?;
    Ok(Out::Image(img, json!({"moment_id": id})))
}

fn t_add_moment(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let (video, ty) = (req_i64(a, "video_id")?, req_i64(a, "type_id")?);
    let (start, end) = (req_f64(a, "start")?, req_f64(a, "end")?);
    let comment = opt_str(a, "comment")?.unwrap_or_default();
    let db = b.db()?;
    let id = db.insert_moment(video, ty, start, end, &comment, None)?;
    Ok(Out::Json(moment_json(&moment_or_err(db, id)?, &db.moment_types()?)))
}

fn t_update_moment(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    let mut m = moment_or_err(db, id)?;
    if let Some(t) = opt_i64(a, "type_id")? {
        m.type_id = t;
    }
    if let Some(s) = opt_f64(a, "start")? {
        m.start = s;
    }
    if let Some(e) = opt_f64(a, "end")? {
        m.end = e;
    }
    if let Some(c) = opt_str(a, "comment")? {
        m.comment = c;
    }
    db.update_moment(&m)?;
    Ok(Out::Json(moment_json(&moment_or_err(db, id)?, &db.moment_types()?)))
}

fn t_delete_moment(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    b.db()?.delete_moment(id)?;
    Ok(Out::Json(json!({"deleted": id})))
}

fn t_play_moment(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let m = moment_or_err(b.db()?, id)?;
    b.play_video(m.video_id, m.start)?;
    Ok(Out::Json(json!({"playing": m.video_id, "moment": id, "time": m.start})))
}

// ---------- actors ----------

fn t_list_actors(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let needle = opt_str(a, "name")?.unwrap_or_default().to_lowercase();
    let actors: Vec<Value> = b
        .db()?
        .actors()?
        .iter()
        .filter(|x| x.name().to_lowercase().contains(&needle))
        .map(actor_json)
        .collect();
    Ok(Out::Json(json!({"actors": actors})))
}

fn t_get_actor(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    let actor = actor_or_err(db, id)?;
    let filter = Filter { actor_ids: vec![id], ..Default::default() };
    let videos: Vec<Value> = db.list_videos(&filter)?.iter().map(|v| json!({"id": v.id, "title": v.title})).collect();
    let mut out = actor_json(&actor);
    out["videos"] = json!(videos);
    Ok(Out::Json(out))
}

fn t_get_actor_portrait(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    actor_or_err(db, id)?;
    let img = db.actor_image(id)?.ok_or_else(|| anyhow!("Actor {id} has no portrait"))?;
    Ok(Out::Image(img, json!({"actor_id": id})))
}

/// Portrait from `portrait_scene_id` (scene JPEG) or `portrait_file` (local image). Both = error.
fn portrait_arg(db: &Db, a: &Value) -> Result<Option<Vec<u8>>> {
    match (opt_i64(a, "portrait_scene_id")?, opt_str(a, "portrait_file")?) {
        (Some(_), Some(_)) => bail!("Use portrait_scene_id or portrait_file, not both"),
        (Some(s), None) => Ok(Some(db.thumb_image(s)?.ok_or_else(|| anyhow!("Scene {s} not found"))?)),
        (None, Some(p)) => {
            let img = image::open(&p).map_err(|e| anyhow!("Cannot read image {p}: {e}"))?;
            Ok(Some(portrait_jpeg(img)?))
        }
        (None, None) => Ok(None),
    }
}

/// Actor fields from arguments; an absent argument leaves the field as it is.
struct ActorArgs {
    first: Option<String>,
    last: Option<String>,
    bio: Option<String>,
    link: Option<String>,
    gender: Option<Gender>,
    portrait: Option<Vec<u8>>,
}

fn actor_args(db: &Db, a: &Value) -> Result<ActorArgs> {
    let gender = match opt_str(a, "gender")?.as_deref() {
        None => None,
        Some("not_set") => Some(Gender::NotSet),
        Some("male") => Some(Gender::Male),
        Some("female") => Some(Gender::Female),
        Some(o) => bail!("Unknown gender: {o}"),
    };
    Ok(ActorArgs {
        first: opt_str(a, "first")?,
        last: opt_str(a, "last")?,
        bio: opt_str(a, "bio")?,
        link: opt_str(a, "link")?,
        gender,
        portrait: portrait_arg(db, a)?,
    })
}

fn apply_actor(act: &mut Actor, args: &ActorArgs) {
    if let Some(x) = &args.first {
        act.first = x.clone();
    }
    if let Some(x) = &args.last {
        act.last = x.clone();
    }
    if let Some(x) = &args.bio {
        act.bio = x.clone();
    }
    if let Some(x) = &args.link {
        act.link = x.clone();
    }
    if let Some(g) = args.gender {
        act.gender = g;
    }
}

fn t_create_actor(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let first = req_str(a, "first")?;
    let db = b.db()?;
    let args = actor_args(db, a)?;
    let cast_to = opt_i64(a, "cast_video_id")?;
    if let Some(vid) = cast_to {
        video_or_err(db, vid)?;
    }
    let id = db.insert_actor(&first, args.last.as_deref().unwrap_or(""))?;
    let mut act = actor_or_err(db, id)?;
    apply_actor(&mut act, &args);
    db.update_actor(&act)?;
    if let Some(img) = &args.portrait {
        db.set_actor_image(id, img)?;
    }
    if let Some(vid) = cast_to {
        db.add_cast(vid, id)?;
    }
    Ok(Out::Json(actor_json(&actor_or_err(db, id)?)))
}

fn t_update_actor(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    let mut act = actor_or_err(db, id)?;
    let args = actor_args(db, a)?;
    apply_actor(&mut act, &args);
    db.update_actor(&act)?;
    if let Some(img) = &args.portrait {
        db.set_actor_image(id, img)?;
    }
    Ok(Out::Json(actor_json(&actor_or_err(db, id)?)))
}

fn t_delete_actor(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let db = b.db()?;
    actor_or_err(db, id)?;
    db.delete_actor(id)?;
    Ok(Out::Json(json!({"deleted": id})))
}

fn t_add_cast(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let vid = req_i64(a, "video_id")?;
    let aid = req_i64(a, "actor_id")?;
    let db = b.db()?;
    video_or_err(db, vid)?;
    actor_or_err(db, aid)?;
    db.add_cast(vid, aid)?;
    Ok(Out::Json(json!({"video_id": vid, "actor_id": aid})))
}

fn t_remove_cast(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let vid = req_i64(a, "video_id")?;
    let aid = req_i64(a, "actor_id")?;
    let db = b.db()?;
    video_or_err(db, vid)?;
    actor_or_err(db, aid)?;
    db.remove_cast(vid, aid)?;
    Ok(Out::Json(json!({"video_id": vid, "actor_id": aid})))
}

// ---------- indexing and playback ----------

fn t_index_files(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let paths = str_list(a, "paths")?;
    if paths.is_empty() {
        bail!("Argument 'paths' must not be empty");
    }
    let recursive = opt_bool(a, "recursive")?.unwrap_or(true);
    let rating = rating_arg(opt_i64(a, "rating")?.unwrap_or(0))?;
    let genre = opt_str(a, "genre")?.filter(|g| !g.is_empty());
    let tags = str_list(a, "keywords")?;
    let db = b.db()?;
    let interval = match opt_f64(a, "interval")? {
        Some(x) => x,
        None => db.setting("ThumbInterval").and_then(|s| s.parse().ok()).unwrap_or(60.0),
    };
    if interval <= 0.0 {
        bail!("interval must be greater than 0");
    }

    let mut files: Vec<PathBuf> = Vec::new();
    for p in &paths {
        let path = PathBuf::from(p);
        if path.is_dir() {
            files.extend(indexer::collect(&path, recursive));
        } else if path.is_file() {
            if !indexer::is_video(&path) {
                bail!("Not a video file: {p}");
            }
            files.push(path);
        } else {
            bail!("Path not found: {p}");
        }
    }
    let mut seen = HashSet::new();
    files.retain(|f| seen.insert(f.clone()));

    let mut already_cataloged = 0;
    let mut todo = Vec::new();
    for f in files {
        if db.video_id_by_path(&f.to_string_lossy())?.is_some() {
            already_cataloged += 1;
        } else {
            todo.push(f);
        }
    }
    if todo.is_empty() {
        bail!("No new video files");
    }
    let queued = todo.len();
    b.index_start(Job { files: todo, interval, tags, genre, rating })?;
    Ok(Out::Json(json!({"queued": queued, "already_cataloged": already_cataloged})))
}

fn t_index_status(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    let s = b.index_status();
    Ok(Out::Json(json!({"running": s.running, "current": s.current, "progress": s.progress, "log": s.log})))
}

fn t_index_cancel(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    Ok(Out::Json(json!({"cancelled": b.index_cancel()})))
}

fn t_save_catalog(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    b.save()?;
    Ok(Out::Json(json!({"saved": b.catalog_path().map(|p| p.display().to_string())})))
}

fn t_select_video(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    video_or_err(b.db()?, id)?;
    b.select_video(id)?;
    Ok(Out::Json(json!({"selected": id})))
}

fn t_play_video(b: &mut dyn Backend, a: &Value) -> Result<Out> {
    let id = req_i64(a, "id")?;
    let time = opt_f64(a, "time")?.unwrap_or(0.0).max(0.0);
    video_or_err(b.db()?, id)?;
    b.play_video(id, time)?;
    Ok(Out::Json(json!({"playing": id, "time": time})))
}

fn t_stop_player(b: &mut dyn Backend, _: &Value) -> Result<Out> {
    b.stop_player()?;
    Ok(Out::Json(json!({"stopped": true})))
}
