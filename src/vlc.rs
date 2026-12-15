//! Embedded video player backed by libvlc 3.x (loaded at runtime from a VLC install).
//! VLC decodes video into our memory buffer (video callbacks); frames are handed to egui as textures.
//! Audio is played by VLC itself.

use anyhow::{anyhow, Context, Result};
use eframe::egui::{self, Color32, ColorImage};
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, OnceLock};

/// Decoded frames are scaled down to at most this width.
const MAX_WIDTH: u32 = 1280;

type LockCb = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type UnlockCb = unsafe extern "C" fn(*mut c_void, *mut c_void, *const *mut c_void);
type DisplayCb = unsafe extern "C" fn(*mut c_void, *mut c_void);
type SetupCb = unsafe extern "C" fn(*mut *mut c_void, *mut c_char, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_uint;
type CleanupCb = unsafe extern "C" fn(*mut c_void);

struct Api {
    new: unsafe extern "C" fn(c_int, *const *const c_char) -> *mut c_void,
    media_new_path: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    media_add_option: unsafe extern "C" fn(*mut c_void, *const c_char),
    media_release: unsafe extern "C" fn(*mut c_void),
    mp_new_from_media: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    mp_release: unsafe extern "C" fn(*mut c_void),
    mp_play: unsafe extern "C" fn(*mut c_void) -> c_int,
    mp_set_pause: unsafe extern "C" fn(*mut c_void, c_int),
    mp_stop: unsafe extern "C" fn(*mut c_void),
    mp_get_time: unsafe extern "C" fn(*mut c_void) -> i64,
    mp_get_length: unsafe extern "C" fn(*mut c_void) -> i64,
    mp_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    video_set_callbacks: unsafe extern "C" fn(*mut c_void, LockCb, UnlockCb, DisplayCb, *mut c_void),
    video_set_format_callbacks: unsafe extern "C" fn(*mut c_void, SetupCb, CleanupCb),
    audio_set_volume: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    audio_set_mute: unsafe extern "C" fn(*mut c_void, c_int),
}

struct Vlc {
    api: Api,
    inst: *mut c_void,
    _lib: libloading::Library,
}

// libvlc instances are thread-safe; the struct lives for the whole process.
unsafe impl Send for Vlc {}
unsafe impl Sync for Vlc {}

static VLC: OnceLock<std::result::Result<Vlc, String>> = OnceLock::new();

#[cfg(windows)]
const LIB_NAMES: &[&str] = &["libvlc.dll"];
#[cfg(target_os = "macos")]
const LIB_NAMES: &[&str] = &["libvlc.dylib"];
#[cfg(not(any(windows, target_os = "macos")))]
const LIB_NAMES: &[&str] = &["libvlc.so.5", "libvlc.so"];

/// libvlc location: `FVC_VLC_DIR`, `<exe dir>/vlc`, then the platform's usual VLC install.
/// Returns (library, its directory).
fn vlc_lib() -> Option<(PathBuf, PathBuf)> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("FVC_VLC_DIR") {
        c.push(d.into());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            c.push(d.join("vlc"));
        }
    }
    #[cfg(windows)]
    {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            c.push(PathBuf::from(pf).join("VideoLAN").join("VLC"));
        }
        c.push(PathBuf::from(r"C:\Program Files\VideoLAN\VLC"));
    }
    #[cfg(target_os = "macos")]
    c.push(PathBuf::from("/Applications/VLC.app/Contents/MacOS"));
    #[cfg(not(any(windows, target_os = "macos")))]
    for d in ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/usr/lib64", "/usr/lib", "/usr/local/lib"] {
        c.push(PathBuf::from(d));
    }
    for d in c {
        for sub in ["", "lib"] {
            for name in LIB_NAMES {
                let lib = d.join(sub).join(name);
                if lib.exists() {
                    return Some((lib, d));
                }
            }
        }
    }
    None
}

fn load() -> Result<Vlc> {
    let (path, dir) = vlc_lib().ok_or_else(|| anyhow!("VLC (64-bit) not found; install VLC or set FVC_VLC_DIR"))?;
    // Bundled / Windows / macOS installs keep plugins next to the library; a system libvlc on Linux finds its own.
    if dir.join("plugins").is_dir() {
        std::env::set_var("VLC_PLUGIN_PATH", dir.join("plugins"));
    }
    #[cfg(windows)]
    let lib: libloading::Library = unsafe {
        libloading::os::windows::Library::load_with_flags(&path, libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH)
    }
    .with_context(|| format!("cannot load {}", path.display()))?
    .into();
    #[cfg(not(windows))]
    let lib = unsafe { libloading::Library::new(&path) }?;

    macro_rules! sym {
        ($name:literal) => {
            *unsafe { lib.get(concat!($name, "\0").as_bytes()) }.with_context(|| format!("missing {}", $name))?
        };
    }
    let api = Api {
        new: sym!("libvlc_new"),
        media_new_path: sym!("libvlc_media_new_path"),
        media_add_option: sym!("libvlc_media_add_option"),
        media_release: sym!("libvlc_media_release"),
        mp_new_from_media: sym!("libvlc_media_player_new_from_media"),
        mp_release: sym!("libvlc_media_player_release"),
        mp_play: sym!("libvlc_media_player_play"),
        mp_set_pause: sym!("libvlc_media_player_set_pause"),
        mp_stop: sym!("libvlc_media_player_stop"),
        mp_get_time: sym!("libvlc_media_player_get_time"),
        mp_get_length: sym!("libvlc_media_player_get_length"),
        mp_get_state: sym!("libvlc_media_player_get_state"),
        video_set_callbacks: sym!("libvlc_video_set_callbacks"),
        video_set_format_callbacks: sym!("libvlc_video_set_format_callbacks"),
        audio_set_volume: sym!("libvlc_audio_set_volume"),
        audio_set_mute: sym!("libvlc_audio_set_mute"),
    };
    let args: Vec<CString> = ["--quiet", "--no-video-title-show", "--no-osd", "--no-snapshot-preview"]
        .iter()
        .map(|s| CString::new(*s).unwrap())
        .collect();
    let argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    let inst = unsafe { (api.new)(argv.len() as c_int, argv.as_ptr()) };
    if inst.is_null() {
        return Err(anyhow!("libvlc_new failed (plugins in {}?)", dir.join("plugins").display()));
    }
    Ok(Vlc { api, inst, _lib: lib })
}

fn vlc() -> Result<&'static Vlc> {
    VLC.get_or_init(|| load().map_err(|e| format!("{e:#}"))).as_ref().map_err(|e| anyhow!("{e}"))
}

/// State shared with VLC's video output thread.
struct Shared {
    ctx: egui::Context,
    /// Written only by the VLC vout thread (setup/lock/display run sequentially there).
    back: UnsafeCell<Vec<u8>>,
    dims: UnsafeCell<(usize, usize)>,
    /// Display size from ffprobe (VLC's setup size can include decoder padding).
    probed: Option<(u32, u32)>,
    latest: Mutex<Option<Arc<ColorImage>>>,
    seq: AtomicU64,
}

unsafe impl Sync for Shared {}

unsafe extern "C" fn cb_setup(
    opaque: *mut *mut c_void,
    chroma: *mut c_char,
    width: *mut c_uint,
    height: *mut c_uint,
    pitches: *mut c_uint,
    lines: *mut c_uint,
) -> c_uint {
    let s = &*(*opaque as *const Shared);
    let (mut w, mut h) = s.probed.unwrap_or((*width, *height));
    if w == 0 || h == 0 {
        return 0;
    }
    if w > MAX_WIDTH {
        h = (h as u64 * MAX_WIDTH as u64 / w as u64) as u32;
        w = MAX_WIDTH;
    }
    w = (w & !7).max(8);
    h = (h & !1).max(2);
    std::ptr::copy_nonoverlapping(b"RV32".as_ptr() as *const c_char, chroma, 4);
    *width = w;
    *height = h;
    *pitches = w * 4;
    *lines = h;
    *s.back.get() = vec![0u8; (w * h * 4) as usize];
    *s.dims.get() = (w as usize, h as usize);
    1
}

unsafe extern "C" fn cb_cleanup(_opaque: *mut c_void) {}

unsafe extern "C" fn cb_lock(opaque: *mut c_void, planes: *mut *mut c_void) -> *mut c_void {
    let s = &*(opaque as *const Shared);
    *planes = (*s.back.get()).as_mut_ptr() as *mut c_void;
    std::ptr::null_mut()
}

unsafe extern "C" fn cb_unlock(_opaque: *mut c_void, _picture: *mut c_void, _planes: *const *mut c_void) {}

unsafe extern "C" fn cb_display(opaque: *mut c_void, _picture: *mut c_void) {
    let s = &*(opaque as *const Shared);
    let (w, h) = *s.dims.get();
    let back = &*s.back.get();
    // RV32 is B,G,R,X in memory.
    let pixels: Vec<Color32> = back.chunks_exact(4).map(|c| Color32::from_rgb(c[2], c[1], c[0])).collect();
    if pixels.len() != w * h {
        return;
    }
    *s.latest.lock().unwrap() = Some(Arc::new(ColorImage { size: [w, h], pixels }));
    s.seq.fetch_add(1, Ordering::Release);
    s.ctx.request_repaint();
}

/// Display size of the first video stream (sample aspect ratio applied). Cached per path:
/// every seek reopens the player, and ffprobe on the UI thread is slow.
fn probe_display_size(path: &Path) -> Option<(u32, u32)> {
    static CACHE: OnceLock<Mutex<std::collections::HashMap<PathBuf, (u32, u32)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(s) = cache.lock().unwrap().get(path) {
        return Some(*s);
    }
    let size = probe_display_size_uncached(path)?;
    cache.lock().unwrap().insert(path.to_path_buf(), size);
    Some(size)
}

fn probe_display_size_uncached(path: &Path) -> Option<(u32, u32)> {
    let out = crate::indexer::hidden_cmd("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,sample_aspect_ratio"])
        .args(["-of", "default=nw=1"])
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(&format!("{k}=")).map(str::trim));
    let w: f64 = field("width")?.parse().ok()?;
    let h: u32 = field("height")?.parse().ok()?;
    let sar = field("sample_aspect_ratio")
        .and_then(|s| s.split_once(':'))
        .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(1.0);
    Some(((w * sar).round() as u32, h))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Opening,
    Playing,
    Paused,
    Stopped,
    Ended,
    Error,
}

pub struct Player {
    mp: *mut c_void,
    /// Freed by the stop thread in `drop`, after VLC's threads are joined.
    shared: ManuallyDrop<Box<Shared>>,
}

/// VLC media player handle moved to the stop thread.
struct SendPtr(*mut c_void);
unsafe impl Send for SendPtr {}

impl Player {
    /// Open `path` and start playing from `start` seconds.
    pub fn open(path: &Path, start: f64, ctx: egui::Context) -> Result<Self> {
        let v = vlc()?;
        let cpath = CString::new(path.to_string_lossy().as_bytes())?;
        let media = unsafe { (v.api.media_new_path)(v.inst, cpath.as_ptr()) };
        if media.is_null() {
            return Err(anyhow!("cannot open media {}", path.display()));
        }
        // Smaller input buffer: faster first frame after each reopen (seek).
        let opt = CString::new(":file-caching=100")?;
        unsafe { (v.api.media_add_option)(media, opt.as_ptr()) };
        if start > 0.0 {
            let opt = CString::new(format!(":start-time={start:.3}"))?;
            unsafe { (v.api.media_add_option)(media, opt.as_ptr()) };
        }
        let mp = unsafe { (v.api.mp_new_from_media)(media) };
        unsafe { (v.api.media_release)(media) };
        if mp.is_null() {
            return Err(anyhow!("cannot create media player"));
        }
        let shared = Box::new(Shared {
            ctx,
            back: UnsafeCell::new(Vec::new()),
            dims: UnsafeCell::new((0, 0)),
            probed: probe_display_size(path),
            latest: Mutex::new(None),
            seq: AtomicU64::new(0),
        });
        let opaque = &*shared as *const Shared as *mut c_void;
        unsafe {
            (v.api.video_set_callbacks)(mp, cb_lock, cb_unlock, cb_display, opaque);
            (v.api.video_set_format_callbacks)(mp, cb_setup, cb_cleanup);
            (v.api.mp_play)(mp);
        }
        Ok(Self { mp, shared: ManuallyDrop::new(shared) })
    }

    /// Latest decoded frame if newer than `seen`.
    pub fn frame_since(&self, seen: u64) -> Option<(u64, Arc<ColorImage>)> {
        let seq = self.shared.seq.load(Ordering::Acquire);
        if seq == seen {
            return None;
        }
        self.shared.latest.lock().unwrap().clone().map(|f| (seq, f))
    }

    pub fn last_frame(&self) -> Option<Arc<ColorImage>> {
        self.shared.latest.lock().unwrap().clone()
    }

    fn api(&self) -> &'static Api {
        &vlc().expect("vlc loaded").api
    }

    pub fn state(&self) -> State {
        match unsafe { (self.api().mp_get_state)(self.mp) } {
            0..=2 => State::Opening,
            3 => State::Playing,
            4 => State::Paused,
            5 => State::Stopped,
            6 => State::Ended,
            _ => State::Error,
        }
    }

    pub fn set_pause(&self, pause: bool) {
        unsafe { (self.api().mp_set_pause)(self.mp, pause as c_int) }
    }

    /// Current position in seconds.
    pub fn time(&self) -> f64 {
        (unsafe { (self.api().mp_get_time)(self.mp) }).max(0) as f64 / 1000.0
    }

    pub fn length(&self) -> f64 {
        (unsafe { (self.api().mp_get_length)(self.mp) }).max(0) as f64 / 1000.0
    }

    pub fn set_volume(&self, vol: i32) {
        unsafe { (self.api().audio_set_volume)(self.mp, vol as c_int) };
    }

    pub fn set_mute(&self, mute: bool) {
        unsafe { (self.api().audio_set_mute)(self.mp, mute as c_int) }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // stop() joins VLC's threads (so no callback can touch `shared` afterwards) but can block
        // for a long time or forever on a wedged input; run it off the UI thread, silenced first.
        unsafe { (self.api().audio_set_mute)(self.mp, 1) };
        let mp = SendPtr(self.mp);
        let shared = unsafe { ManuallyDrop::take(&mut self.shared) };
        std::thread::spawn(move || {
            let mp = mp;
            let api = &vlc().expect("vlc loaded").api;
            unsafe {
                (api.mp_stop)(mp.0);
                (api.mp_release)(mp.0);
            }
            drop(shared);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs VLC installed; skipped otherwise.
    #[test]
    fn decodes_frames() {
        if vlc().is_err() {
            eprintln!("VLC not available, skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("fvc_vlc_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let ok = crate::indexer::hidden_cmd("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=10:size=640x360:rate=25"])
            .arg(&clip)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        let p = Player::open(&clip, 3.0, egui::Context::default()).unwrap();
        let start = std::time::Instant::now();
        while p.frame_since(0).is_none() && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (_, f) = p.frame_since(0).expect("no frame decoded");
        assert_eq!(f.size, [640, 360]);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(p.time() >= 3.0, "start-time not applied: {}", p.time());
        assert!((p.length() - 10.0).abs() < 0.5);
        p.set_pause(true);
    }
}
