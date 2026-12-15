//! Video indexing: probe duration and grab scene thumbnails with ffprobe/ffmpeg,
//! then store them in the catalog. Runs on a background thread.

use crate::db::Db;
use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mkv", "avi", "mov", "wmv", "asf", "flv", "webm", "mpg", "mpeg", "m2v", "ts", "mts", "m2ts", "vob",
    "3gp", "3g2", "ogv", "divx", "xvid", "rm", "rmvb", "f4v",
];

pub const THUMB_WIDTH: u32 = 320;

pub fn is_video(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// All video files in `dir` (optionally recursive).
pub fn collect(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .max_depth(if recursive { usize::MAX } else { 1 })
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && is_video(e.path()))
        .map(|e| e.into_path())
        .collect()
}

/// ffmpeg/ffprobe/ffplay shipped next to the app (`<exe dir>/ffmpeg/` or `<exe dir>/`); `None` -> use PATH.
fn bundled_tool(program: &str) -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| std::env::current_exe().ok()?.parent().map(Path::to_path_buf)).as_ref()?;
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    [dir.join("ffmpeg").join(&file), dir.join(&file)].into_iter().find(|p| p.is_file())
}

/// Command that does not flash a console window on Windows.
pub fn hidden_cmd(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(bundled_tool(program).unwrap_or_else(|| PathBuf::from(program)));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Like `hidden_cmd`, but runs at below-normal CPU priority (Windows) so indexing doesn't starve the PC.
pub fn low_priority_cmd(program: &str) -> Command {
    let mut c = hidden_cmd(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
    }
    c
}

/// (duration seconds, frame width, frame height) in one ffprobe call; size is (0, 0) when there is no video stream.
pub fn probe_video(path: &Path) -> Result<(f64, i64, i64)> {
    let out = low_priority_cmd("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height:format=duration"])
        .args(["-of", "json"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .context("ffprobe not found in PATH")?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let duration = v["format"]["duration"]
        .as_str()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .ok_or_else(|| anyhow!("cannot read duration: {}", String::from_utf8_lossy(&out.stderr).trim()))?;
    let dim = |k: &str| v["streams"][0][k].as_i64().unwrap_or(0);
    Ok((duration, dim("width"), dim("height")))
}

/// Grab one JPEG frame at `t` seconds, scaled to `width`.
pub fn grab_frame(path: &Path, t: f64, width: u32) -> Result<Vec<u8>> {
    let out = low_priority_cmd("ffmpeg")
        .args(["-v", "error", "-ss", &format!("{t:.3}"), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", &format!("scale={width}:-2"), "-q:v", "4"])
        .args(["-f", "image2pipe", "-vcodec", "mjpeg", "-"])
        .stdin(Stdio::null())
        .output()
        .context("ffmpeg not found in PATH")?;
    if out.stdout.is_empty() {
        bail!("no frame at {t:.1}s: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

pub fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((0, 0))
}

/// Scene times: every `interval` seconds; a single middle frame for very short clips.
pub fn scene_times(duration: f64, interval: f64) -> Vec<f64> {
    let interval = interval.max(1.0);
    if duration <= interval {
        return vec![(duration / 2.0).max(0.0)];
    }
    let mut v = Vec::new();
    let mut t = 0.0;
    while t < duration - 0.5 {
        v.push(t);
        t += interval;
    }
    v
}

/// Videos can't be removed while indexing runs (GUI and MCP `remove_video`).
pub const REMOVE_WHILE_INDEXING: &str = "Wait for indexing to finish before removing videos";

pub struct Job {
    pub files: Vec<PathBuf>,
    pub interval: f64,
    pub tags: Vec<String>,
    pub genre: Option<String>,
    pub rating: i64,
}

pub enum Msg {
    File { index: usize, total: usize, path: PathBuf },
    Frame { done: usize, total: usize },
    Added,
    Skipped(PathBuf, String),
    Finished { added: usize, cancelled: bool },
}

/// `db_uri` = `Db::uri` of the open catalog.
pub fn spawn(db_uri: String, job: Job, cancel: Arc<AtomicBool>, tx: Sender<Msg>, repaint: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let send = |m: Msg| {
            let _ = tx.send(m);
            repaint();
        };
        let db = match Db::open_uri(&db_uri) {
            Ok(db) => db,
            Err(e) => {
                send(Msg::Skipped(PathBuf::from(&db_uri), format!("cannot open catalog: {e}")));
                send(Msg::Finished { added: 0, cancelled: false });
                return;
            }
        };
        let genre = job.genre.as_deref().filter(|g| !g.trim().is_empty()).and_then(|g| db.genre_id(g).ok());
        let total = job.files.len();
        let mut added = 0;
        for (index, path) in job.files.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            send(Msg::File { index, total, path: path.clone() });
            match index_one(&db, path, &job, genre, &cancel, &send) {
                Ok(Some(_)) => {
                    added += 1;
                    send(Msg::Added);
                }
                Ok(None) => {}
                Err(e) => send(Msg::Skipped(path.clone(), e.to_string())),
            }
        }
        send(Msg::Finished { added, cancelled: cancel.load(Ordering::Relaxed) });
    });
}

fn index_one(
    db: &Db,
    path: &Path,
    job: &Job,
    genre: Option<i64>,
    cancel: &AtomicBool,
    send: &dyn Fn(Msg),
) -> Result<Option<i64>> {
    let path_str = path.to_string_lossy().to_string();
    if db.video_id_by_path(&path_str)?.is_some() {
        bail!("already in catalog");
    }
    let (duration, width, height) = probe_video(path)?;
    let times = scene_times(duration, job.interval);
    let mut frames = Vec::with_capacity(times.len());
    for (i, t) in times.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        // Unreadable single frames are skipped; the video is still cataloged.
        if let Ok(jpg) = grab_frame(path, *t, THUMB_WIDTH) {
            frames.push((*t, jpg));
        }
        send(Msg::Frame { done: i + 1, total: times.len() });
    }
    let title = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    // Cover = scene ~10% into the video (first frames are often black).
    let cover = frames.get(frames.len() / 10).map(|(_, j)| j.as_slice());

    db.conn.execute_batch("BEGIN")?;
    let res = (|| -> Result<i64> {
        let id = db.insert_video(&path_str, &title, duration, genre, job.rating, size, cover)?;
        db.set_resolution(id, width, height)?;
        for (t, jpg) in &frames {
            let (w, h) = jpeg_size(jpg);
            db.insert_thumb(id, *t, jpg, w, h)?;
        }
        for tag in &job.tags {
            db.add_video_tag(id, tag)?;
        }
        Ok(id)
    })();
    match res {
        Ok(id) => {
            db.conn.execute_batch("COMMIT")?;
            Ok(Some(id))
        }
        Err(e) => {
            let _ = db.conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(scene_times(10.0, 60.0), vec![5.0]);
        assert_eq!(scene_times(180.0, 60.0), vec![0.0, 60.0, 120.0]);
        assert_eq!(scene_times(181.0, 60.0), vec![0.0, 60.0, 120.0, 180.0]);
    }

    /// End-to-end: generate a 12s clip with ffmpeg, index it, check scenes stored.
    #[test]
    fn index_generated_clip() {
        let dir = std::env::temp_dir().join(format!("fvc_e2e_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let ok = hidden_cmd("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=12:size=640x360:rate=25"])
            .arg(&clip)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("ffmpeg unavailable, skipping");
            return;
        }
        let db_path = dir.join("cat.fvc");
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Job { files: vec![clip.clone()], interval: 5.0, tags: vec!["test".into()], genre: Some("Demo".into()), rating: 4 };
        spawn(db_path.to_string_lossy().into_owned(), job, Arc::new(AtomicBool::new(false)), tx, || {});
        let mut added = 0;
        for m in rx {
            if let Msg::Finished { added: a, .. } = m {
                added = a;
                break;
            }
        }
        assert_eq!(added, 1);
        let db = Db::open(&db_path).unwrap();
        let id = db.video_id_by_path(&clip.to_string_lossy()).unwrap().unwrap();
        let v = db.video(id).unwrap().unwrap();
        assert!((v.length - 12.0).abs() < 0.5);
        assert_eq!(v.rating, 4);
        assert_eq!((v.width, v.height), (640, 360));
        assert_eq!(v.file_size, std::fs::metadata(&clip).unwrap().len() as i64);
        assert!(v.genre.is_some());
        let thumbs = db.thumbs(id).unwrap();
        assert_eq!(thumbs.iter().map(|t| t.time).collect::<Vec<_>>(), vec![0.0, 5.0, 10.0]);
        assert_eq!(jpeg_size(&thumbs[0].image), (320, 180));
        assert!(db.video_cover(id).unwrap().is_some());
        assert_eq!(db.video_tags(id).unwrap()[0].name, "test");
    }

    #[test]
    fn ext() {
        assert!(is_video(Path::new("a/B.MKV")));
        assert!(!is_video(Path::new("a/b.txt")));
    }
}
