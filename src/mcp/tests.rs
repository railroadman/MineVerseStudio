//! MCP tests: protocol, registry, every tool (success and error), headless backend, stdio and HTTP transports.
//! Tools run through the same `protocol::handle` entry point a client uses.

use super::headless::Headless;
use super::http::{self, Request};
use super::protocol::handle;
use super::{stdio, tools, Backend};
use crate::crypt;
use crate::db::Db;
use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

static N: AtomicU32 = AtomicU32::new(0);

/// `name` inside a fresh, empty temp folder.
fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fvc_mcp_{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 100, 50]));
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
    buf.into_inner()
}

struct Ids {
    alpha: i64,
    beta: i64,
    actor: i64,
    scenes: Vec<i64>,
    file: PathBuf,
}

/// Alpha (existing 100-byte file, 2 scenes, keyword "nature", scene with "sunset", actor John Doe in the cast)
/// and Beta (missing file, no cover).
fn seeded() -> (Headless, Ids) {
    let db = Db::load_memory(None).unwrap();
    let file = temp("alpha.mp4");
    std::fs::write(&file, [0u8; 100]).unwrap();
    let cover = jpeg(64, 36);
    let alpha = db.insert_video(&file.to_string_lossy(), "Alpha", 60.0, None, 3, 1_000_000_000, Some(&cover)).unwrap();
    let beta = db.insert_video("c:/missing/beta.mp4", "Beta", 120.0, None, 5, 2_000_000_000, None).unwrap();
    let scenes = vec![db.insert_thumb(alpha, 0.0, &cover, 64, 36).unwrap(), db.insert_thumb(alpha, 30.0, &cover, 64, 36).unwrap()];
    db.add_video_tag(alpha, "nature").unwrap();
    db.add_thumb_tag(scenes[1], "sunset").unwrap();
    let actor = db.insert_actor("John", "Doe").unwrap();
    db.set_actor_image(actor, &jpeg(32, 40)).unwrap();
    db.add_cast(alpha, actor).unwrap();
    (Headless::from_db(db), Ids { alpha, beta, actor, scenes, file })
}

fn rpc(b: &mut dyn Backend, method: &str, params: Value) -> Value {
    handle(b, &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).unwrap()
}

/// Successful tool result; panics on JSON-RPC error or tool error.
fn call(b: &mut dyn Backend, tool: &str, args: Value) -> Value {
    let r = rpc(b, "tools/call", json!({"name": tool, "arguments": args}));
    assert!(r.get("error").is_none(), "{r}");
    assert!(r["result"]["isError"].is_null(), "tool failed: {}", r["result"]);
    r["result"].clone()
}

/// Structured content of a successful result.
fn data(b: &mut dyn Backend, tool: &str, args: Value) -> Value {
    call(b, tool, args)["structuredContent"].clone()
}

/// Text of a failed tool result (isError = true).
fn call_err(b: &mut dyn Backend, tool: &str, args: Value) -> String {
    let r = rpc(b, "tools/call", json!({"name": tool, "arguments": args}));
    assert_eq!(r["result"]["isError"], json!(true), "expected tool error, got {r}");
    r["result"]["content"][0]["text"].as_str().unwrap().to_string()
}

fn image_bytes(result: &Value) -> Vec<u8> {
    assert_eq!(result["content"][0]["type"], "image", "{result}");
    base64::engine::general_purpose::STANDARD.decode(result["content"][0]["data"].as_str().unwrap()).unwrap()
}

fn scene_count(b: &mut dyn Backend, video: i64) -> usize {
    data(b, "get_video", json!({"id": video}))["scenes"].as_array().unwrap().len()
}

fn ffmpeg_ok() -> bool {
    std::process::Command::new("ffmpeg").arg("-version").output().is_ok()
}

fn make_clip(path: &Path) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=3:size=320x240:rate=10", "-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

// ---------- protocol ----------

#[test]
fn initialize_negotiates_version() {
    let (mut h, _) = seeded();
    let r = rpc(&mut h, "initialize", json!({"protocolVersion": "2025-03-26"}));
    assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
    let r = rpc(&mut h, "initialize", json!({"protocolVersion": "1999-01-01"}));
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "fast-video-cataloger");
    assert!(r["result"]["capabilities"]["tools"].is_object());
}

#[test]
fn notification_has_no_response() {
    let (mut h, _) = seeded();
    assert!(handle(&mut h, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
}

#[test]
fn ping() {
    let (mut h, _) = seeded();
    assert_eq!(rpc(&mut h, "ping", json!({}))["result"], json!({}));
}

#[test]
fn unknown_method_is_32601() {
    let (mut h, _) = seeded();
    assert_eq!(rpc(&mut h, "resources/list", json!({}))["error"]["code"], -32601);
}

#[test]
fn invalid_request_is_32600() {
    let (mut h, _) = seeded();
    assert_eq!(handle(&mut h, &json!({"id": 1, "method": "ping"})).unwrap()["error"]["code"], -32600);
    assert_eq!(handle(&mut h, &json!([1, 2])).unwrap()["error"]["code"], -32600);
}

#[test]
fn unknown_tool_is_32602() {
    let (mut h, _) = seeded();
    let r = rpc(&mut h, "tools/call", json!({"name": "nope", "arguments": {}}));
    assert_eq!(r["error"]["code"], -32602);
    assert_eq!(r["error"]["message"], "Unknown tool: nope");
}

#[test]
fn missing_tool_name_is_32602() {
    let (mut h, _) = seeded();
    assert_eq!(rpc(&mut h, "tools/call", json!({}))["error"]["code"], -32602);
}

#[test]
fn tool_error_is_result_with_is_error() {
    let (mut h, _) = seeded();
    assert_eq!(call_err(&mut h, "get_video", json!({"id": 999})), "Video 999 not found");
}

// ---------- registry ----------

#[test]
fn tools_list_is_valid() {
    let list = tools::list();
    assert_eq!(list.len(), tools::TOOLS.len());
    let mut names = HashSet::new();
    for t in &list {
        let name = t["name"].as_str().unwrap();
        assert!(names.insert(name.to_string()), "duplicate tool {name}");
        assert!(name.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "not snake_case: {name}");
        assert!(!t["description"].as_str().unwrap_or("").is_empty(), "{name} has no description");
        let schema = &t["inputSchema"];
        assert_eq!(schema["type"], "object", "{name}");
        for r in schema["required"].as_array().cloned().unwrap_or_default() {
            assert!(schema["properties"].get(r.as_str().unwrap()).is_some(), "{name}: required {r} not in properties");
        }
        let tool = tools::find(name).unwrap();
        assert_eq!(t["annotations"]["readOnlyHint"], json!(!tool.mutates), "{name}");
        assert_eq!(t["annotations"]["destructiveHint"], json!(tool.destructive), "{name}");
    }
}

#[test]
fn every_tool_rejects_bad_arguments() {
    let (mut h, _) = seeded();
    for t in tools::TOOLS {
        let schema: Value = serde_json::from_str(t.schema).unwrap();
        let required: Vec<String> = schema["required"].as_array().cloned().unwrap_or_default().iter().map(|r| r.as_str().unwrap().to_string()).collect();
        if required.is_empty() {
            continue;
        }
        let text = call_err(&mut h, t.name, json!({}));
        assert!(required.iter().any(|r| text.contains(r.as_str())), "{}: error does not name an argument: {text}", t.name);
    }
}

// ---------- tools: catalog and videos ----------

#[test]
fn tool_catalog_info() {
    let (mut h, _) = seeded();
    let d = data(&mut h, "catalog_info", json!({}));
    assert_eq!(d["videos"], 2);
    assert_eq!(d["total_size_bytes"], 3_000_000_000i64);
    assert_eq!(d["actors"], 1);
    assert_eq!(d["indexing"], false);
    assert!(d["catalog_path"].is_null());
}

#[test]
fn tool_list_videos() {
    let (mut h, ids) = seeded();
    assert_eq!(data(&mut h, "list_videos", json!({}))["total"], 2);
    let d = data(&mut h, "list_videos", json!({"keyword": "nature"}));
    assert_eq!(d["total"], 1);
    assert_eq!(d["videos"][0]["id"], ids.alpha);
    assert_eq!(data(&mut h, "list_videos", json!({"text": "bet"}))["videos"][0]["id"], ids.beta);
    assert_eq!(data(&mut h, "list_videos", json!({"actor": "John"}))["videos"][0]["id"], ids.alpha);
    let d = data(&mut h, "list_videos", json!({"rating": 4, "rating_cmp": "above_or_equal"}));
    assert_eq!(d["videos"][0]["id"], ids.beta);
    assert_eq!(data(&mut h, "list_videos", json!({"sort": "size", "desc": true}))["videos"][0]["id"], ids.beta);
    let d = data(&mut h, "list_videos", json!({"limit": 1}));
    assert_eq!(d["total"], 2);
    assert_eq!(d["videos"].as_array().unwrap().len(), 1);
    assert_eq!(call_err(&mut h, "list_videos", json!({"sort": "bogus"})), "Unknown sort: bogus");
    assert_eq!(call_err(&mut h, "list_videos", json!({"rating": 9})), "Rating must be 0..5");
}

#[test]
fn tool_get_video() {
    let (mut h, ids) = seeded();
    let d = data(&mut h, "get_video", json!({"id": ids.alpha}));
    assert_eq!(d["title"], "Alpha");
    assert_eq!(d["length"], "00:01:00");
    assert_eq!(d["keywords"], json!(["nature"]));
    assert_eq!(d["cast"][0]["name"], "John Doe");
    assert_eq!(d["scenes"].as_array().unwrap().len(), 2);
    assert_eq!(d["scenes"][1]["keywords"], json!(["sunset"]));
    assert_eq!(call_err(&mut h, "get_video", json!({"id": 999})), "Video 999 not found");
}

#[test]
fn tool_images() {
    let (mut h, ids) = seeded();
    assert!(image_bytes(&call(&mut h, "get_video_cover", json!({"id": ids.alpha}))).starts_with(&[0xFF, 0xD8]));
    assert!(image_bytes(&call(&mut h, "get_scene_image", json!({"scene_id": ids.scenes[0]}))).starts_with(&[0xFF, 0xD8]));
    assert!(image_bytes(&call(&mut h, "get_actor_portrait", json!({"id": ids.actor}))).starts_with(&[0xFF, 0xD8]));
    assert_eq!(call_err(&mut h, "get_video_cover", json!({"id": ids.beta})), format!("Video {} has no cover", ids.beta));
    assert_eq!(call_err(&mut h, "get_scene_image", json!({"scene_id": 999})), "Scene 999 not found");
    assert_eq!(call_err(&mut h, "get_actor_portrait", json!({"id": 999})), "Actor 999 not found");
}

#[test]
fn tool_update_video() {
    let (mut h, ids) = seeded();
    let d = data(&mut h, "update_video", json!({"id": ids.alpha, "title": "Alpha 2", "rating": 4}));
    assert_eq!(d["title"], "Alpha 2");
    assert_eq!(d["rating"], 4);
    assert_eq!(Backend::db(&h).unwrap().video(ids.alpha).unwrap().unwrap().title, "Alpha 2");
    assert_eq!(call_err(&mut h, "update_video", json!({"id": ids.alpha, "genre_id": 999})), "Genre 999 not found");
    assert_eq!(call_err(&mut h, "update_video", json!({"id": ids.alpha, "rating": 7})), "Rating must be 0..5");
    assert_eq!(call_err(&mut h, "update_video", json!({"id": 999, "title": "x"})), "Video 999 not found");
}

#[test]
fn tool_remove_video() {
    let (mut h, ids) = seeded();
    assert_eq!(data(&mut h, "remove_video", json!({"id": ids.beta}))["removed"], ids.beta);
    assert!(Backend::db(&h).unwrap().video(ids.beta).unwrap().is_none());
    assert_eq!(call_err(&mut h, "remove_video", json!({"id": ids.beta})), format!("Video {} not found", ids.beta));

    // Refused while indexing runs; allowed again once it finishes.
    let tx = h.fake_job();
    assert_eq!(call_err(&mut h, "remove_video", json!({"id": ids.alpha})), crate::indexer::REMOVE_WHILE_INDEXING);
    assert!(Backend::db(&h).unwrap().video(ids.alpha).unwrap().is_some());
    tx.send(crate::indexer::Msg::Finished { added: 0, cancelled: false }).unwrap();
    assert_eq!(data(&mut h, "remove_video", json!({"id": ids.alpha}))["removed"], ids.alpha);
}

#[test]
fn tool_video_keywords() {
    let (mut h, ids) = seeded();
    let d = data(&mut h, "add_video_keyword", json!({"video_id": ids.beta, "name": "Action"}));
    assert_eq!(d["keywords"], json!(["Action"]));
    let d = data(&mut h, "remove_video_keyword", json!({"video_id": ids.beta, "name": "action"}));
    assert_eq!(d["keywords"], json!([]));
    assert_eq!(call_err(&mut h, "remove_video_keyword", json!({"video_id": ids.beta, "name": "nope"})), "Keyword 'nope' not found");
    assert_eq!(call_err(&mut h, "add_video_keyword", json!({"video_id": 999, "name": "x"})), "Video 999 not found");
}

#[test]
fn tool_scene_keywords() {
    let (mut h, ids) = seeded();
    let (s0, s1) = (ids.scenes[0], ids.scenes[1]);
    assert_eq!(data(&mut h, "add_scene_keyword", json!({"scene_ids": [s0, s1], "name": "dusk"}))["tagged"], 2);
    assert_eq!(call_err(&mut h, "add_scene_keyword", json!({"scene_ids": [], "name": "x"})), "Argument 'scene_ids' must not be empty");
    assert_eq!(call_err(&mut h, "add_scene_keyword", json!({"scene_ids": [999], "name": "x"})), "Scene 999 not found");
    assert_eq!(data(&mut h, "remove_scene_keyword", json!({"scene_ids": [s0, s1], "name": "DUSK"}))["untagged"], 2);
    assert_eq!(call_err(&mut h, "remove_scene_keyword", json!({"scene_ids": [s0], "name": "nope"})), "Keyword 'nope' not found");
}

#[test]
fn tool_add_scene_errors() {
    let (mut h, ids) = seeded();
    assert_eq!(call_err(&mut h, "add_scene", json!({"video_id": ids.alpha, "time": 100})), "time must be between 0 and 60 seconds");
    assert_eq!(call_err(&mut h, "add_scene", json!({"video_id": ids.beta, "time": 1})), "File not found: c:/missing/beta.mp4");
}

#[test]
fn tool_add_scene_grabs_frame() {
    if !ffmpeg_ok() {
        eprintln!("skipped: ffmpeg not in PATH");
        return;
    }
    let (mut h, _) = seeded();
    let clip = temp("clip.mp4");
    assert!(make_clip(&clip));
    let size = std::fs::metadata(&clip).unwrap().len() as i64;
    let vid = Backend::db(&h).unwrap().insert_video(&clip.to_string_lossy(), "Clip", 3.0, None, 0, size, None).unwrap();
    let d = data(&mut h, "add_scene", json!({"video_id": vid, "time": 1.0}));
    assert!(d["scene_id"].is_i64());
    assert_eq!(scene_count(&mut h, vid), 1);
}

#[test]
fn tool_delete_scenes_and_cover() {
    let (mut h, ids) = seeded();
    assert_eq!(data(&mut h, "delete_scenes", json!({"scene_ids": [ids.scenes[0]]}))["deleted"], 1);
    assert_eq!(scene_count(&mut h, ids.alpha), 1);
    assert_eq!(call_err(&mut h, "delete_scenes", json!({"scene_ids": [999]})), "Scene 999 not found");
    let d = data(&mut h, "set_cover_from_scene", json!({"video_id": ids.alpha, "scene_id": ids.scenes[1]}));
    assert_eq!(d["scene_id"], ids.scenes[1]);
    assert_eq!(call_err(&mut h, "set_cover_from_scene", json!({"video_id": ids.alpha, "scene_id": 999})), "Scene 999 not found");
}

#[test]
fn tool_check_catalog() {
    let (mut h, ids) = seeded();
    let d = data(&mut h, "check_catalog", json!({}));
    assert_eq!(d["missing"][0]["id"], ids.beta);
    assert_eq!(d["sizes_updated"], 1);
    assert_eq!(d["duplicates"], json!([]));
}

#[test]
fn tool_export_videos() {
    let (mut h, _) = seeded();
    let csv = temp("videos.csv");
    let d = data(&mut h, "export_videos", json!({"path": csv.to_string_lossy(), "fields": ["title", "actors"]}));
    assert_eq!((d["format"].as_str(), d["videos"].as_i64()), (Some("csv"), Some(2)));
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.contains("Title,Actors\r\nAlpha,John Doe\r\n"), "{text}");
    let json_file = temp("videos.json");
    data(&mut h, "export_videos", json!({"path": json_file.to_string_lossy(), "format": "json", "fields": ["size_bytes"]}));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&json_file).unwrap()).unwrap();
    assert_eq!(v[0], json!({"size_bytes": 1_000_000_000}));
    let xlsx = temp("videos.xlsx");
    data(&mut h, "export_videos", json!({"path": xlsx.to_string_lossy()}));
    assert_eq!(&std::fs::read(&xlsx).unwrap()[..2], b"PK");
}

#[test]
fn tool_export_videos_errors() {
    let (mut h, _) = seeded();
    let p = temp("videos.csv").to_string_lossy().to_string();
    assert_eq!(call_err(&mut h, "export_videos", json!({"path": p, "fields": ["colour"]})), "Unknown field 'colour'");
    assert_eq!(call_err(&mut h, "export_videos", json!({"path": p, "format": "doc"})), "Unknown format 'doc' (xlsx, csv or json)");
    assert!(call_err(&mut h, "export_videos", json!({"path": temp("videos").to_string_lossy()})).starts_with("Cannot tell the format"));
    assert!(call_err(&mut h, "export_videos", json!({})).contains("path"));
    assert_eq!(
        call_err(&mut h, "export_videos", json!({"path": p, "format": "json"})),
        "File name must end with .json for this format"
    );
    data(&mut h, "export_videos", json!({"path": p}));
    assert!(call_err(&mut h, "export_videos", json!({"path": p})).starts_with("File already exists"));
    data(&mut h, "export_videos", json!({"path": p, "overwrite": true, "fields": ["title"]}));
}

// ---------- tools: actors and cast ----------

#[test]
fn tool_list_and_get_actor() {
    let (mut h, ids) = seeded();
    assert_eq!(data(&mut h, "list_actors", json!({}))["actors"].as_array().unwrap().len(), 1);
    assert_eq!(data(&mut h, "list_actors", json!({"name": "doe"}))["actors"].as_array().unwrap().len(), 1);
    assert_eq!(data(&mut h, "list_actors", json!({"name": "zzz"}))["actors"].as_array().unwrap().len(), 0);
    let d = data(&mut h, "get_actor", json!({"id": ids.actor}));
    assert_eq!(d["name"], "John Doe");
    assert_eq!(d["video_count"], 1);
    assert_eq!(d["videos"][0]["id"], ids.alpha);
    assert_eq!(call_err(&mut h, "get_actor", json!({"id": 999})), "Actor 999 not found");
}

#[test]
fn tool_create_update_delete_actor() {
    let (mut h, ids) = seeded();
    let d = data(&mut h, "create_actor", json!({"first": "Jane", "last": "Roe", "gender": "female", "bio": "b", "cast_video_id": ids.beta}));
    assert_eq!(d["name"], "Jane Roe");
    assert_eq!(d["gender"], "female");
    assert_eq!(d["video_count"], 1);
    let jane = d["id"].as_i64().unwrap();

    let err = call_err(&mut h, "create_actor", json!({"first": "X", "portrait_scene_id": ids.scenes[0], "portrait_file": "a.jpg"}));
    assert_eq!(err, "Use portrait_scene_id or portrait_file, not both");
    assert_eq!(call_err(&mut h, "create_actor", json!({"first": "X", "cast_video_id": 999})), "Video 999 not found");
    assert_eq!(call_err(&mut h, "create_actor", json!({"first": "X", "gender": "robot"})), "Unknown gender: robot");

    let d = data(&mut h, "create_actor", json!({"first": "Pic", "portrait_scene_id": ids.scenes[0]}));
    assert!(image_bytes(&call(&mut h, "get_actor_portrait", json!({"id": d["id"]}))).starts_with(&[0xFF, 0xD8]));

    let d = data(&mut h, "update_actor", json!({"id": jane, "last": "Doe2"}));
    assert_eq!(d["name"], "Jane Doe2");
    assert_eq!(d["bio"], "b");

    assert_eq!(data(&mut h, "delete_actor", json!({"id": jane}))["deleted"], jane);
    assert_eq!(call_err(&mut h, "get_actor", json!({"id": jane})), format!("Actor {jane} not found"));
    assert_eq!(call_err(&mut h, "delete_actor", json!({"id": 999})), "Actor 999 not found");
}

#[test]
fn tool_cast() {
    let (mut h, ids) = seeded();
    data(&mut h, "add_cast", json!({"video_id": ids.beta, "actor_id": ids.actor}));
    assert_eq!(data(&mut h, "get_video", json!({"id": ids.beta}))["cast"].as_array().unwrap().len(), 1);
    data(&mut h, "remove_cast", json!({"video_id": ids.beta, "actor_id": ids.actor}));
    assert_eq!(data(&mut h, "get_video", json!({"id": ids.beta}))["cast"].as_array().unwrap().len(), 0);
    assert_eq!(call_err(&mut h, "add_cast", json!({"video_id": 999, "actor_id": ids.actor})), "Video 999 not found");
    assert_eq!(call_err(&mut h, "remove_cast", json!({"video_id": ids.beta, "actor_id": 999})), "Actor 999 not found");
}

// ---------- tools: genres and keywords lists ----------

#[test]
fn tool_genres() {
    let (mut h, ids) = seeded();
    assert!(data(&mut h, "list_genres", json!({}))["genres"].is_array());
    assert!(data(&mut h, "list_keywords", json!({}))["keywords"].as_array().unwrap().iter().any(|k| k["name"] == "nature"));
    let g = data(&mut h, "create_genre", json!({"name": "Thriller2"}));
    let gid = g["id"].as_i64().unwrap();
    assert_eq!(data(&mut h, "rename_genre", json!({"id": gid, "name": "Thrill"}))["name"], "Thrill");
    assert_eq!(call_err(&mut h, "rename_genre", json!({"id": 999, "name": "x"})), "Genre 999 not found");
    update_genre_of(&mut h, ids.alpha, gid);
    assert_eq!(data(&mut h, "delete_genre", json!({"id": gid}))["deleted"], gid);
    assert_eq!(call_err(&mut h, "delete_genre", json!({"id": gid})), format!("Genre {gid} not found"));
    assert!(data(&mut h, "add_default_genres", json!({}))["added"].is_u64());
}

// ---------- tools: moments ----------

#[test]
fn tool_moment_types() {
    let (mut h, _) = seeded();
    let types = data(&mut h, "list_moment_types", json!({}))["moment_types"].as_array().unwrap().clone();
    assert_eq!(types.len(), 6);
    assert_eq!(types[0]["name"], "Funny moment");

    let t = data(&mut h, "add_moment_type", json!({"name": "Plot twist"}));
    assert_eq!((t["color"].as_str(), t["glyph"].as_str(), t["has_icon"].as_bool()), (Some("#90a4ae"), Some("📌"), Some(false)));
    let id = t["id"].as_i64().unwrap();
    let png = temp("icon.png");
    image::RgbImage::new(64, 64).save(&png).unwrap();
    let t = data(&mut h, "add_moment_type", json!({"name": "Iconic", "color": "#FF0080", "glyph": "🎬", "icon_file": png}));
    assert_eq!((t["color"].as_str(), t["has_icon"].as_bool()), (Some("#ff0080"), Some(true)));
    let iconic = t["id"].as_i64().unwrap();
    assert_eq!(h.db().unwrap().moment_type_icon(iconic).unwrap().map(|p| image::load_from_memory(&p).unwrap().width()), Some(32));

    let t = data(&mut h, "update_moment_type", json!({"id": id, "name": "Twist", "color": "00ff00", "glyph": "⚡", "move": "down"}));
    assert_eq!((t["name"].as_str(), t["color"].as_str(), t["glyph"].as_str()), (Some("Twist"), Some("#00ff00"), Some("⚡")));
    let names: Vec<String> = data(&mut h, "list_moment_types", json!({}))["moment_types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(&names[6..], ["Iconic", "Twist"]);
    let t = data(&mut h, "update_moment_type", json!({"id": iconic, "remove_icon": true}));
    assert_eq!(t["has_icon"], false);
    let t = data(&mut h, "update_moment_type", json!({"id": iconic, "icon_file": png}));
    assert_eq!(t["has_icon"], true);

    for (args, err) in [
        (json!({"name": "twist"}), "Moment type 'twist' already exists"),
        (json!({"name": "x", "color": "red"}), "Argument 'color' must be #RRGGBB"),
        (json!({"name": "x", "icon_file": "c:/missing/icon.png"}), "Cannot read image c:/missing/icon.png"),
    ] {
        let e = call_err(&mut h, "add_moment_type", args);
        assert!(e.starts_with(err), "{e}");
    }
    assert_eq!(names.len(), data(&mut h, "list_moment_types", json!({}))["moment_types"].as_array().unwrap().len());
    for (args, err) in [
        (json!({"id": 999}), "Moment type 999 not found"),
        (json!({"id": id, "name": " "}), "Moment type name is empty"),
        (json!({"id": id, "move": "left"}), "Unknown move: left"),
        (json!({"id": id, "icon_file": png, "remove_icon": true}), "Use either 'icon_file' or 'remove_icon'"),
    ] {
        assert_eq!(call_err(&mut h, "update_moment_type", args), err);
    }

    let funny = types[0]["id"].as_i64().unwrap();
    let alpha = data(&mut h, "list_videos", json!({"title": "Alpha"}))["videos"][0]["id"].as_i64().unwrap();
    data(&mut h, "add_moment", json!({"video_id": alpha, "type_id": funny, "start": 1, "end": 2}));
    assert_eq!(call_err(&mut h, "delete_moment_type", json!({"id": funny})), "Type 'Funny moment' is used by 1 moments");
    assert_eq!(data(&mut h, "delete_moment_type", json!({"id": id}))["deleted"], id);
    assert_eq!(call_err(&mut h, "delete_moment_type", json!({"id": id})), format!("Moment type {id} not found"));
}

#[test]
fn tool_moments() {
    let (mut h, ids) = seeded();
    let types = h.db().unwrap().moment_types().unwrap();
    let (funny, meme) = (types[0].id, types[1].id);
    let m = data(&mut h, "add_moment", json!({"video_id": ids.alpha, "type_id": meme, "start": 30, "end": 40.5, "comment": " lol "}));
    assert_eq!((m["type"].as_str(), m["start_text"].as_str(), m["end"].as_f64(), m["comment"].as_str()), (Some("Meme"), Some("00:00:30"), Some(40.5), Some("lol")));
    let a1 = m["id"].as_i64().unwrap();
    let b1 = data(&mut h, "add_moment", json!({"video_id": ids.beta, "type_id": funny, "start": 5, "end": 10}))["id"].as_i64().unwrap();
    for (args, err) in [
        (json!({"video_id": 999, "type_id": funny, "start": 1, "end": 2}), "Video 999 not found".to_string()),
        (json!({"video_id": ids.alpha, "type_id": 999, "start": 1, "end": 2}), "Moment type 999 not found".to_string()),
        (json!({"video_id": ids.alpha, "type_id": funny, "start": 5, "end": 5}), "Moment end must be after its start".to_string()),
        (json!({"video_id": ids.alpha, "type_id": funny, "start": 1}), "Missing or invalid argument 'end' (number)".to_string()),
    ] {
        assert_eq!(call_err(&mut h, "add_moment", args), err);
    }

    let list = |h: &mut Headless, args: Value| -> Vec<i64> {
        data(h, "list_moments", args)["moments"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect()
    };
    assert_eq!(list(&mut h, json!({})), vec![a1, b1]);
    assert_eq!(list(&mut h, json!({"video_id": ids.beta})), vec![b1]);
    assert_eq!(list(&mut h, json!({"text": "lol"})), vec![a1]);
    assert_eq!(list(&mut h, json!({"type_ids": [funny]})), vec![b1]);
    assert_eq!(list(&mut h, json!({"sort": "length", "desc": true})), vec![a1, b1]);
    assert_eq!(list(&mut h, json!({"limit": 1, "offset": 1})), vec![b1]);
    let d = data(&mut h, "list_moments", json!({"video_id": ids.alpha}));
    assert_eq!((d["total"].as_u64(), d["moments"][0]["video_title"].as_str()), (Some(1), Some("Alpha")));
    assert_eq!(call_err(&mut h, "list_moments", json!({"sort": "bogus"})), "Unknown sort: bogus");
    assert_eq!(call_err(&mut h, "list_moments", json!({"video_id": 999})), "Video 999 not found");

    // Catalog: count, filter and sort by moments.
    assert_eq!(data(&mut h, "get_video", json!({"id": ids.alpha}))["moments"], 1);
    let d = data(&mut h, "list_videos", json!({"moment_type_ids": [meme]}));
    assert_eq!((d["total"].as_u64(), d["videos"][0]["id"].as_i64()), (Some(1), Some(ids.alpha)));

    let m = data(&mut h, "update_moment", json!({"id": a1, "type_id": funny, "end": 45, "comment": "edited"}));
    assert_eq!((m["type_id"].as_i64(), m["start"].as_f64(), m["end"].as_f64(), m["comment"].as_str()), (Some(funny), Some(30.0), Some(45.0), Some("edited")));
    assert_eq!(call_err(&mut h, "update_moment", json!({"id": a1, "start": 50})), "Moment end must be after its start");
    assert_eq!(call_err(&mut h, "update_moment", json!({"id": 999})), "Moment 999 not found");

    // Preview: nearest scene of Alpha (30 s); Beta has no scenes.
    let img = image_bytes(&call(&mut h, "get_moment_image", json!({"id": a1})));
    assert_eq!(img, h.db().unwrap().thumb_image(ids.scenes[1]).unwrap().unwrap());
    assert_eq!(call_err(&mut h, "get_moment_image", json!({"id": b1})), format!("Moment {b1} has no image and its video no scenes"));
    assert_eq!(call_err(&mut h, "get_moment_image", json!({"id": 999})), "Moment 999 not found");

    assert_eq!(call_err(&mut h, "play_moment", json!({"id": a1})), "This tool needs the running GUI (start fvc with --mcp-port)");
    assert_eq!(call_err(&mut h, "play_moment", json!({"id": 999})), "Moment 999 not found");
    assert_eq!(data(&mut h, "delete_moment", json!({"id": a1}))["deleted"], a1);
    assert_eq!(call_err(&mut h, "delete_moment", json!({"id": a1})), format!("Moment {a1} not found"));
}

fn update_genre_of(h: &mut Headless, video: i64, genre: i64) {
    let d = data(h, "update_video", json!({"id": video, "genre_id": genre}));
    assert_eq!(d["genre"], "Thrill");
    assert_eq!(d["genre_id"], genre);
}

// ---------- tools: indexing, saving, GUI-only ----------

#[test]
fn tool_index_files_errors() {
    let (mut h, ids) = seeded();
    assert_eq!(call_err(&mut h, "index_files", json!({"paths": []})), "Argument 'paths' must not be empty");
    assert_eq!(call_err(&mut h, "index_files", json!({"paths": ["c:/nope/x.mp4"]})), "Path not found: c:/nope/x.mp4");
    assert_eq!(call_err(&mut h, "index_files", json!({"paths": [ids.file.to_string_lossy()], "interval": 0})), "interval must be greater than 0");
    assert_eq!(call_err(&mut h, "index_files", json!({"paths": [ids.file.to_string_lossy()]})), "No new video files");
    let txt = temp("notes.txt");
    std::fs::write(&txt, "x").unwrap();
    assert_eq!(call_err(&mut h, "index_files", json!({"paths": [txt.to_string_lossy()]})), format!("Not a video file: {}", txt.display()));
}

#[test]
fn tool_index_files_and_status() {
    if !ffmpeg_ok() {
        eprintln!("skipped: ffmpeg not in PATH");
        return;
    }
    let (mut h, _) = seeded();
    let clip = temp("indexed.mp4");
    assert!(make_clip(&clip));
    let d = data(&mut h, "index_files", json!({"paths": [clip.to_string_lossy()], "interval": 1.0, "keywords": ["fresh"]}));
    assert_eq!(d["queued"], 1);
    assert_eq!(d["already_cataloged"], 0);
    let started = std::time::Instant::now();
    loop {
        let s = data(&mut h, "index_status", json!({}));
        let p = s["progress"].as_f64().unwrap();
        if s["running"] == false {
            assert!(s["log"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("1 video(s) added")));
            // A finished job reports 100 %, not 0.
            assert_eq!(p, 1.0, "{s}");
            break;
        }
        assert!((0.0..1.0).contains(&p), "{s}");
        assert!(started.elapsed() < Duration::from_secs(60), "indexing did not finish");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(data(&mut h, "catalog_info", json!({}))["videos"], 3);
    assert_eq!(data(&mut h, "index_cancel", json!({}))["cancelled"], false);
}

#[test]
fn tool_save_catalog_without_file() {
    let (mut h, _) = seeded();
    assert!(data(&mut h, "save_catalog", json!({}))["saved"].is_null());
}

#[test]
fn gui_tools_fail_headless() {
    let (mut h, ids) = seeded();
    let hint = "This tool needs the running GUI (start fvc with --mcp-port)";
    assert_eq!(call_err(&mut h, "select_video", json!({"id": ids.alpha})), hint);
    assert_eq!(call_err(&mut h, "play_video", json!({"id": ids.alpha, "time": 5})), hint);
    assert_eq!(call_err(&mut h, "stop_player", json!({})), hint);
}

// ---------- headless backend with a file ----------

fn encrypted_catalog(path: &Path, pw: &str, db: &Db) {
    let key = crypt::Key::new(pw).unwrap();
    std::fs::write(path, crypt::encrypt(&key, &db.image().unwrap()).unwrap()).unwrap();
}

#[test]
fn mutation_saves_encrypted_file() {
    let db = Db::load_memory(None).unwrap();
    let vid = db.insert_video("c:/x/old.mp4", "Old", 10.0, None, 0, 1, None).unwrap();
    let path = temp("saved.fvc");
    encrypted_catalog(&path, "pw", &db);
    let mut h = Headless::open(&path, "pw").unwrap();
    call(&mut h, "update_video", json!({"id": vid, "title": "Renamed"}));
    drop(h);
    let h2 = Headless::open(&path, "pw").unwrap();
    assert_eq!(Backend::db(&h2).unwrap().video(vid).unwrap().unwrap().title, "Renamed");
}

#[test]
fn open_wrong_password() {
    let path = temp("pw.fvc");
    encrypted_catalog(&path, "right", &Db::load_memory(None).unwrap());
    let err = Headless::open(&path, "wrong").err().unwrap().to_string();
    assert_eq!(err, "Wrong password");
}

#[test]
fn open_plain_catalog_is_refused() {
    let path = temp("plain.fvc");
    std::fs::write(&path, Db::load_memory(None).unwrap().image().unwrap()).unwrap();
    let err = Headless::open(&path, "pw").err().unwrap().to_string();
    assert_eq!(err, "Catalog is not password protected; open it in the GUI once");
}

#[test]
fn second_open_is_locked() {
    let path = temp("locked.fvc");
    encrypted_catalog(&path, "pw", &Db::load_memory(None).unwrap());
    let first = Headless::open(&path, "pw").unwrap();
    let err = Headless::open(&path, "pw").err().unwrap().to_string();
    assert!(err.contains("another MineVerse Studio process"), "{err}");
    drop(first);
    assert!(Headless::open(&path, "pw").is_ok());
}

#[test]
fn shutdown_saves() {
    let db = Db::load_memory(None).unwrap();
    let vid = db.insert_video("c:/x/a.mp4", "A", 10.0, None, 0, 1, None).unwrap();
    let path = temp("shutdown.fvc");
    encrypted_catalog(&path, "pw", &db);
    let mut h = Headless::open(&path, "pw").unwrap();
    h.shutdown().unwrap();
    drop(h);
    let h2 = Headless::open(&path, "pw").unwrap();
    assert!(Backend::db(&h2).unwrap().video(vid).unwrap().is_some());
}

// ---------- stdio ----------

#[test]
fn stdio_serves_lines() {
    let (mut h, _) = seeded();
    let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n\n\
                 {\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\nnot json\n";
    let mut out = Vec::new();
    stdio::serve(&mut h, std::io::Cursor::new(input), &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    let first: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(first["id"], 1);
    let second: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(second["error"]["code"], -32700);
}

// ---------- HTTP ----------

fn raw(port: u16, head: &str, body: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let req = format!("{head}\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn http_transport() {
    let (tx, rx) = channel::<Request>();
    let server = http::start(0, Some("tok".into()), tx, || {}).unwrap();
    let port = server.port;
    let (mut h, _) = seeded();
    std::thread::spawn(move || {
        for req in rx {
            let r = handle(&mut h, &req.msg);
            let _ = req.reply.send(r);
        }
    });
    let ping = r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
    let auth = "Authorization: Bearer tok";

    let ok = raw(port, &format!("POST /mcp HTTP/1.1\r\n{auth}"), ping);
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    assert!(ok.contains("\"id\":7"), "{ok}");

    let note = raw(port, &format!("POST /mcp HTTP/1.1\r\n{auth}"), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert!(note.starts_with("HTTP/1.1 202"), "{note}");

    assert!(raw(port, &format!("POST /x HTTP/1.1\r\n{auth}"), ping).starts_with("HTTP/1.1 404"));
    assert!(raw(port, &format!("GET /mcp HTTP/1.1\r\n{auth}"), "").starts_with("HTTP/1.1 405"));
    assert!(raw(port, "POST /mcp HTTP/1.1\r\nOrigin: http://evil.com\r\nAuthorization: Bearer tok", ping).starts_with("HTTP/1.1 403"));
    assert!(raw(port, "POST /mcp HTTP/1.1", ping).starts_with("HTTP/1.1 401"));
    assert!(raw(port, &format!("POST /mcp HTTP/1.1\r\nOrigin: http://localhost:5173\r\n{auth}"), ping).starts_with("HTTP/1.1 200"));
}
