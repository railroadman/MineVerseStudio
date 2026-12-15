//! egui front-end laid out like the original default AvalonDock layout (mainwindow.baml):
//! menu bar; left pane group (Video Catalog / Add Videos / Actors, tabs at the bottom);
//! centre document "Video Scenes"; Video Player docked at the bottom; auto-hidden panes on the
//! right edge (Video Details / Keywording / Actions / Cast); zoom slider + status at the bottom.

use crate::crypt;
use crate::export;
use crate::db::{Actor, Db, Filter, Gender, Moment, MomentType, RatingCmp, SortBy, Tag, Video};
use crate::indexer::{self, hidden_cmd, Job, Msg};
use crate::maintenance::{self, CatalogCheck};
use crate::mcp;
use crate::theme::{self, DARK, LIME, PANEL, PLAYER_BG, ROW_A, ROW_B, SELECT, TEXT, TEXT_GRAY, WINDOW};
use crate::vlc;
use anyhow::{anyhow, Result};
use eframe::egui::{
    self, Align2, Color32, FontId, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Response, RichText, Sense, Stroke,
    TextureHandle, Ui, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy, Debug)]
enum Tab {
    Catalog,
    Add,
    Actors,
    Moments,
}

impl Tab {
    const ALL: [(Tab, &'static str); 4] =
        [(Tab::Catalog, "Video Catalog"), (Tab::Add, "Add Videos"), (Tab::Actors, "Actors"), (Tab::Moments, "Moments")];
}

/// Video Catalog columns.
#[derive(PartialEq, Clone, Copy)]
enum Col {
    Id,
    Preview,
    Title,
    Length,
    Rating,
    Views,
    Moments,
    Size,
    Added,
    Path,
    Link,
}

/// (column, header, default width, sort key). Preview second and short columns first, so the
/// default 400 px pane shows as much as possible; widths can be changed by dragging the header.
const COLS: [(Col, &str, f32, Option<SortBy>); 11] = [
    (Col::Id, "ID", 34.0, Some(SortBy::Id)),
    (Col::Preview, "Preview", 66.0, None),
    (Col::Title, "Title", 200.0, Some(SortBy::Title)),
    (Col::Length, "Length", 60.0, Some(SortBy::Length)),
    (Col::Rating, "Rating", 70.0, Some(SortBy::Rating)),
    (Col::Views, "Views", 46.0, Some(SortBy::Views)),
    (Col::Moments, "Moments", 62.0, Some(SortBy::Moments)),
    (Col::Size, "Size", 64.0, Some(SortBy::Size)),
    (Col::Added, "Added", 116.0, Some(SortBy::Added)),
    (Col::Path, "Path", 260.0, Some(SortBy::Path)),
    (Col::Link, "Link", 140.0, Some(SortBy::Link)),
];

/// Video Catalog display: the original's `gridView` (details) or `iconView` with small / medium / large icons.
#[derive(PartialEq, Clone, Copy, Debug)]
enum CatalogView {
    Details,
    Small,
    Medium,
    Large,
}

impl CatalogView {
    const ALL: [(CatalogView, &'static str); 4] = [
        (CatalogView::Details, "Details"),
        (CatalogView::Small, "Small icons"),
        (CatalogView::Medium, "Medium icons"),
        (CatalogView::Large, "Large icons"),
    ];

    fn tile_width(self) -> f32 {
        match self {
            CatalogView::Small => 120.0,
            CatalogView::Medium => 180.0,
            CatalogView::Details | CatalogView::Large => 260.0,
        }
    }

    /// Value of the catalog setting "CatalogView".
    fn key(self) -> &'static str {
        match self {
            CatalogView::Details => "details",
            CatalogView::Small => "small",
            CatalogView::Medium => "medium",
            CatalogView::Large => "large",
        }
    }

    fn from_key(k: &str) -> CatalogView {
        [CatalogView::Small, CatalogView::Medium, CatalogView::Large].into_iter().find(|v| v.key() == k).unwrap_or(CatalogView::Details)
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum Side {
    Details,
    Keywording,
    Actions,
    Cast,
    Moments,
}

impl Side {
    const ALL: [(Side, &'static str); 5] = [
        (Side::Details, "Video Details"),
        (Side::Keywording, "Keywording"),
        (Side::Actions, "Actions"),
        (Side::Cast, "Cast"),
        (Side::Moments, "Moments"),
    ];
}

#[derive(PartialEq, Clone, Copy)]
enum FilterTab {
    Content,
    Keywords,
    Cast,
    Moments,
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum TagTarget {
    Video,
    Scenes,
    Both,
}

struct Scene {
    id: i64,
    time: f64,
    tex: TextureHandle,
    aspect: f32,
}

struct Queued {
    path: PathBuf,
    cataloged: bool,
}

struct RunningJob {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    file_progress: f32,
    frame_progress: f32,
    current: String,
}

/// Edit Actor / Add Actor dialog.
#[derive(Default)]
struct ActorDlg {
    id: Option<i64>,
    first: String,
    last: String,
    bio: String,
    link: String,
    gender: Gender,
    image: Option<Vec<u8>>,
    tex: Option<TextureHandle>,
    image_changed: bool,
    /// New actor is added to this video's cast on OK.
    cast_video: Option<i64>,
}

/// Ctrl+F popup over the Video Catalog. `fields` = Title, Path, Description, Link, Keywords, Actors.
struct QuickSearch {
    text: String,
    focus: bool,
}

const QUICK_FIELDS: [&str; 6] = ["Title", "Path", "Description", "Link", "Keywords", "Actors"];

/// Password prompt. Catalog files are always stored encrypted (see `crypt`).
struct PasswordDlg {
    mode: PwMode,
    pw: String,
    pw2: String,
    error: String,
    focus: bool,
}

enum PwMode {
    /// Encrypted catalog file + its content.
    Unlock(PathBuf, Vec<u8>),
    /// Plain SQLite catalog: set a password, the file is replaced by an encrypted one.
    Protect(PathBuf),
    New(PathBuf),
    Change,
}

impl PasswordDlg {
    fn new(mode: PwMode) -> Self {
        PasswordDlg { mode, pw: String::new(), pw2: String::new(), error: String::new(), focus: true }
    }
}

/// Unsaved changes are written this often.
const AUTOSAVE: Duration = Duration::from_secs(180);

/// Genres editor dialog.
#[derive(Default)]
struct GenresDlg {
    sel: Option<i64>,
    rename: String,
    new: String,
}

/// File > Export Video List: chosen format and fields.
struct ExportDlg {
    format: export::Format,
    fields: HashSet<export::Field>,
}

/// Result of File > Find Duplicates and Missing Files; `sel` = videos ticked for removal.
struct CheckDlg {
    check: CatalogCheck,
    sel: HashSet<i64>,
}

/// "Create new project" dialog.
struct NewCatalogDlg {
    path: Option<PathBuf>,
}

/// UI events collected during a frame and applied afterwards (keeps borrows simple).
enum Act {
    Refresh,
    Select(i64),
    /// Catalog click: (video, Ctrl, Shift).
    SelectClick(i64, bool, bool),
    Step(i32),
    Play(i64, f64),
    /// Play (video, from seconds) in the system default player.
    OpenDefault(i64, f64),
    ShowInFolder(i64),
    RemoveVideo(i64),
    /// Remove several videos; more than one asks first.
    RemoveVideos(Vec<i64>),
    SaveVideo,
    AddTag(String),
    RemoveTag(String),
    AddCast(i64),
    RemoveCast(i64),
    DeleteScenes(Vec<i64>),
    CoverFromScene(i64),
    NewActorFromScene(i64),
    KeywordScene(i64),
    SaveSceneAs(i64),
    NewActor,
    NewCastActor,
    EditActor(i64),
    SaveActorDlg,
    PickPortrait,
    /// true = report when the clipboard has no image (button), false = silent (Ctrl+V).
    PastePortrait(bool),
    DropPortrait(PathBuf),
    DeleteActor(i64),
    AddGenre(String),
    RenameGenre(i64, String),
    DeleteGenre(i64),
    DefaultGenres,
    AddMomentType(String),
    /// Saves name, colour and glyph.
    SaveMomentType(MomentType),
    DeleteMomentType(i64),
    /// (type, up)
    MoveMomentType(i64, bool),
    PickMomentTypeIcon(i64),
    ClearMomentTypeIcon(i64),
    /// New (`id` 0) or edited moment; the image is the preview of a new one.
    SaveMoment(Moment, Option<Vec<u8>>),
    DeleteMoment(i64),
    CheckCatalog,
    SetCatalogView(CatalogView),
    FilterByActor(i64),
    AddVideoDialog,
    StartJob,
    Capture,
    /// Write every video with the chosen fields to a file.
    ExportVideos(Vec<export::Field>, export::Format, PathBuf),
}

pub struct App {
    ctx: egui::Context,
    db: Option<Db>,
    status: String,
    recent: Vec<PathBuf>,
    tab: Tab,
    side: Option<Side>,
    // catalog
    videos: Vec<Video>,
    filter: Filter,
    filter_edit: Filter,
    filter_tab: FilterTab,
    show_filter: bool,
    col_w: [f32; COLS.len()],
    catalog_view: CatalogView,
    selected: Option<i64>,
    /// All selected videos (Ctrl / Shift click), `selected` included; `selected` is the one shown in the panes.
    multi: Vec<i64>,
    /// Start of a Shift+click range.
    sel_anchor: Option<i64>,
    /// Delete key target: true = selected videos (last click in the catalog), false = selected scenes.
    del_catalog: bool,
    /// "Remove N videos" confirmation.
    remove_dlg: Option<Vec<i64>>,
    edit: Option<Video>,
    covers: HashMap<i64, Option<TextureHandle>>,
    // scenes
    scenes: Vec<Scene>,
    scene_tags: HashMap<i64, Vec<String>>,
    scene_sel: Vec<i64>,
    zoom: f32,
    show_time: bool,
    // details / keywording / cast
    video_tags: Vec<Tag>,
    cast: Vec<Actor>,
    cast_sel: Option<i64>,
    /// Moments of the selected video (Moments pane).
    video_moments: Vec<Moment>,
    moment_sel: Option<i64>,
    all_tags: Vec<Tag>,
    genres: Vec<Tag>,
    moment_types: Vec<MomentType>,
    /// Own icon images of moment types (glyph types have none).
    type_icons: HashMap<i64, Option<TextureHandle>>,
    tag_target: TagTarget,
    tag_input: String,
    // actors
    actors: Vec<Actor>,
    actor_sel: Option<i64>,
    /// Actors selected in the Actors pane (Ctrl+click adds more); dragged / added to Cast together.
    actor_multi: Vec<i64>,
    portraits: HashMap<i64, Option<TextureHandle>>,
    actor_first_q: String,
    actor_last_q: String,
    actor_dlg: Option<ActorDlg>,
    // add videos
    queue: Vec<Queued>,
    /// Selected row of the Add Videos list.
    queue_sel: Option<usize>,
    include_sub: bool,
    /// 0 = "From preferences", otherwise seconds.
    interval_pick: u32,
    pref_interval: f64,
    shared_tags: Vec<String>,
    shared_tag_input: String,
    shared_genre: Option<i64>,
    shared_rating: i64,
    job: Option<RunningJob>,
    /// Progress of the last finished job (MCP `index_status`): 1.0 when done, the reached value when cancelled.
    last_progress: f32,
    log: Vec<String>,
    // embedded player
    player: Option<vlc::Player>,
    player_video: Option<i64>,
    player_tex: Option<TextureHandle>,
    player_seq: u64,
    seek_drag: Option<f64>,
    /// Seek target shown while the reopened video is still opening.
    seek_pending: Option<f64>,
    /// When `seek_pending` was set; it is dropped after 3 s even if the player never reports the target.
    seek_started: Instant,
    /// Glide of the position bar from the old position to a seek target: (from, to, started).
    seek_anim: Option<(f64, f64, Instant)>,
    volume: i32,
    muted: bool,
    fullscreen: bool,
    show_player: bool,
    /// Moments of the video in the player (`moments_video`) and that video's catalog length.
    moments: Vec<Moment>,
    moments_video: Option<i64>,
    moments_len: f64,
    /// Start (I) of a moment being marked and the player frame there.
    moment_draft: Option<(f64, Option<Vec<u8>>)>,
    moment_popup: Option<MomentPopup>,
    /// Type preselected in the next New Moment popup.
    last_moment_type: Option<i64>,
    /// Moment right-clicked on the player strip.
    strip_menu: Option<i64>,
    /// Time right-clicked on the player strip (New moment here...).
    strip_at: f64,
    /// Plates of the playing moments over the video (Window > Show moments on video).
    show_moment_plates: bool,
    /// Play videos in the system default player (Window > Play in external player, saved in settings.json).
    external_player: bool,
    /// (path, start) of the last external launch; tests record it instead of starting a player.
    #[cfg(test)]
    last_external: Option<(String, f64)>,
    /// Catalog-wide Moments tab.
    moment_list: MomentList,
    /// Previews of the Moments tab rows (moment image or nearest scene).
    moment_previews: HashMap<i64, Option<TextureHandle>>,
    // dialogs
    new_catalog: Option<NewCatalogDlg>,
    genres_dlg: Option<GenresDlg>,
    export_dlg: Option<ExportDlg>,
    moment_types_dlg: Option<MomentTypesDlg>,
    check_dlg: Option<CheckDlg>,
    /// (videos, bytes) of the whole catalog, shown in the status bar.
    totals: (i64, i64),
    /// Open catalog file and the key it is saved with.
    catalog: Option<(PathBuf, crypt::Key)>,
    /// `total_changes()` of the catalog connection at the last save.
    saved_changes: u64,
    last_save: Instant,
    pw_dlg: Option<PasswordDlg>,
    close_failed: bool,
    /// Selected row of the start page's catalog list.
    start_sel: usize,
    quick: Option<QuickSearch>,
    quick_fields: [bool; 6],
    show_about: bool,
    show_shortcuts: bool,
    /// Exclusive lock of the open catalog file (see `lock.rs`).
    lock: Option<std::fs::File>,
    /// MCP requests from the HTTP thread (`--mcp-port`) and the running server.
    mcp_rx: Option<Receiver<mcp::http::Request>>,
    mcp_server: Option<mcp::http::HttpServer>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, catalog: Option<PathBuf>, mcp_port: Option<u16>) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut app = Self::with_ctx(cc.egui_ctx.clone(), catalog);
        if let Some(p) = mcp_port {
            let r = app.start_mcp(p);
            app.ok(r);
        }
        app
    }

    /// Serves MCP over HTTP on 127.0.0.1:`port` (0 = any free port). Returns the port in use.
    pub fn start_mcp(&mut self, port: u16) -> Result<u16> {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        let token = std::env::var("FVC_MCP_TOKEN").ok().filter(|t| !t.is_empty());
        let server = mcp::http::start(port, token, tx, move || ctx.request_repaint())?;
        let port = server.port;
        self.mcp_rx = Some(rx);
        self.mcp_server = Some(server);
        self.status = format!("MCP server on http://127.0.0.1:{port}/mcp");
        Ok(port)
    }

    /// Runs the MCP requests that arrived since the last frame, on the UI thread.
    fn poll_mcp(&mut self) {
        let Some(rx) = self.mcp_rx.take() else { return };
        while let Ok(req) = rx.try_recv() {
            let r = mcp::protocol::handle(self, &req.msg);
            let _ = req.reply.send(r);
        }
        self.mcp_rx = Some(rx);
    }

    fn with_ctx(ctx: egui::Context, catalog: Option<PathBuf>) -> Self {
        let recent = load_recent();
        let mut app = Self {
            ctx,
            db: None,
            status: "Ready".into(),
            recent,
            tab: Tab::Catalog,
            side: Some(Side::Details),
            videos: Vec::new(),
            filter: Filter::default(),
            filter_edit: Filter::default(),
            filter_tab: FilterTab::Content,
            show_filter: false,
            col_w: COLS.map(|c| c.2),
            catalog_view: CatalogView::Details,
            selected: None,
            multi: Vec::new(),
            sel_anchor: None,
            del_catalog: false,
            remove_dlg: None,
            edit: None,
            covers: HashMap::new(),
            scenes: Vec::new(),
            scene_tags: HashMap::new(),
            scene_sel: Vec::new(),
            zoom: 1.0,
            show_time: true,
            video_tags: Vec::new(),
            cast: Vec::new(),
            cast_sel: None,
            video_moments: Vec::new(),
            moment_sel: None,
            all_tags: Vec::new(),
            genres: Vec::new(),
            moment_types: Vec::new(),
            type_icons: HashMap::new(),
            tag_target: TagTarget::Video,
            tag_input: String::new(),
            actors: Vec::new(),
            actor_sel: None,
            actor_multi: Vec::new(),
            portraits: HashMap::new(),
            actor_first_q: String::new(),
            actor_last_q: String::new(),
            actor_dlg: None,
            queue: Vec::new(),
            queue_sel: None,
            include_sub: true,
            interval_pick: 60,
            pref_interval: 60.0,
            shared_tags: Vec::new(),
            shared_tag_input: String::new(),
            shared_genre: None,
            shared_rating: 0,
            job: None,
            last_progress: 0.0,
            log: Vec::new(),
            player: None,
            player_video: None,
            player_tex: None,
            player_seq: 0,
            seek_drag: None,
            seek_pending: None,
            seek_started: Instant::now(),
            seek_anim: None,
            volume: 100,
            muted: false,
            fullscreen: false,
            show_player: true,
            moments: Vec::new(),
            moments_video: None,
            moments_len: 0.0,
            moment_draft: None,
            moment_popup: None,
            last_moment_type: None,
            strip_menu: None,
            strip_at: 0.0,
            show_moment_plates: true,
            external_player: load_settings(),
            #[cfg(test)]
            last_external: None,
            moment_list: MomentList::default(),
            moment_previews: HashMap::new(),
            new_catalog: None,
            genres_dlg: None,
            export_dlg: None,
            moment_types_dlg: None,
            check_dlg: None,
            totals: (0, 0),
            catalog: None,
            saved_changes: 0,
            last_save: Instant::now(),
            pw_dlg: None,
            close_failed: false,
            start_sel: 0,
            quick: None,
            quick_fields: [true, true, false, false, true, true],
            show_about: false,
            show_shortcuts: false,
            lock: None,
            mcp_rx: None,
            mcp_server: None,
        };
        // Nothing is opened automatically: the start page always asks which catalog to use.
        if let Some(p) = catalog {
            app.recent.retain(|r| *r != p);
            app.recent.insert(0, p);
        }
        app
    }

    fn db(&self) -> &Db {
        self.db.as_ref().expect("catalog open")
    }

    // ---------- catalog lifecycle ----------

    /// Asks for the password of an encrypted catalog (or a new one for a plain catalog).
    fn open_catalog(&mut self, path: &Path) {
        if self.job.is_some() {
            self.status = "Wait for indexing to finish before switching catalogs".into();
            return;
        }
        match std::fs::read(path) {
            Ok(data) if crypt::is_encrypted(&data) => self.pw_dlg = Some(PasswordDlg::new(PwMode::Unlock(path.to_path_buf(), data))),
            Ok(_) => self.pw_dlg = Some(PasswordDlg::new(PwMode::Protect(path.to_path_buf()))),
            Err(e) => self.status = format!("Failed to open catalog : {e}"),
        }
    }

    /// Handles OK in the password dialog. Err = message shown in the dialog.
    fn submit_password(&mut self, mode: &PwMode, pw: &str, pw2: &str) -> Result<()> {
        let confirm = || -> Result<crypt::Key> {
            if pw.is_empty() {
                return Err(anyhow!("Enter a password"));
            }
            if pw != pw2 {
                return Err(anyhow!("Passwords do not match"));
            }
            crypt::Key::new(pw)
        };
        match mode {
            PwMode::Unlock(path, data) => {
                let (key, image) = crypt::decrypt(pw, data)?;
                self.set_catalog(Db::load_memory(Some(&image))?, path.clone(), key)?;
            }
            PwMode::Protect(path) => {
                let key = confirm()?;
                self.set_catalog(Db::load_memory_from_file(path)?, path.clone(), key)?;
                self.save_catalog()?;
                // Now encrypted: the plain WAL side files are stale.
                for ext in ["fvc-wal", "fvc-shm"] {
                    let _ = std::fs::remove_file(path.with_extension(ext));
                }
            }
            PwMode::New(path) => {
                let key = confirm()?;
                self.set_catalog(Db::load_memory(None)?, path.clone(), key)?;
                self.save_catalog()?;
            }
            PwMode::Change => {
                let key = confirm()?;
                if let Some(c) = &mut self.catalog {
                    c.1 = key;
                }
                self.save_catalog()?;
                self.status = "Password changed".into();
            }
        }
        Ok(())
    }

    /// Writes the catalog encrypted: temp file, then replace.
    fn save_catalog(&mut self) -> Result<()> {
        let (Some(db), Some((path, key))) = (&self.db, &self.catalog) else { return Ok(()) };
        let data = crypt::encrypt(key, &db.image()?)?;
        let tmp = path.with_extension("fvc.tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, path)?;
        self.saved_changes = db.conn.total_changes();
        self.last_save = Instant::now();
        self.status = format!("Saved {}", path.display());
        Ok(())
    }

    /// TEMPORARY (debugging): writes the catalog as a plain, unencrypted SQLite file to inspect it.
    fn export_plain(&mut self, path: &Path) -> Result<()> {
        if self.catalog.as_ref().is_some_and(|(p, _)| p == path) {
            return Err(anyhow!("Choose another file: this one is the encrypted catalog"));
        }
        std::fs::write(path, self.db().image()?)?;
        self.status = format!("Unencrypted copy saved to {}", path.display());
        Ok(())
    }

    /// Makes `db` the open catalog (saving the previous one first).
    fn set_catalog(&mut self, db: Db, path: PathBuf, key: crypt::Key) -> Result<()> {
        // Lock the new file first: if another process has it, nothing changes.
        let lock = if self.catalog.as_ref().is_some_and(|c| c.0 == path) { None } else { Some(crate::lock::lock(&path)?) };
        self.save_catalog().map_err(|e| anyhow!("Saving the current catalog failed: {e}"))?;
        if let Some(l) = lock {
            self.lock = Some(l);
        }
        self.close_player();
        self.pref_interval = db.setting("ThumbInterval").and_then(|s| s.parse().ok()).unwrap_or(60.0);
        self.catalog_view = CatalogView::from_key(&db.setting("CatalogView").unwrap_or_default());
        self.db = Some(db);
        self.selected = None;
        self.multi.clear();
        self.sel_anchor = None;
        self.edit = None;
        self.scenes.clear();
        self.scene_sel.clear();
        self.covers.clear();
        self.portraits.clear();
        self.type_icons.clear();
        self.moment_previews.clear();
        self.moment_list.sel = None;
        self.queue.clear();
        self.actor_dlg = None;
        self.moment_types_dlg = None;
        self.moment_popup = None;
        self.check_dlg = None;
        self.filter = Filter::default();
        self.filter_edit = Filter::default();
        self.reload_lists();
        self.refresh_videos();
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(8);
        save_recent(&self.recent);
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "MineVerse Studio - {}",
            path.display()
        )));
        self.status = format!("Opened {}", path.display());
        self.saved_changes = self.db().conn.total_changes();
        self.last_save = Instant::now();
        self.catalog = Some((path, key));
        Ok(())
    }

    fn open_catalog_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new()
            .set_title("Open video catalog")
            .add_filter("Video catalog", &["fvc"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            self.open_catalog(&p);
        }
    }

    fn refresh_videos(&mut self) {
        let r = self.db().list_videos(&self.filter);
        if let Some(v) = self.ok(r) {
            self.videos = v;
        }
        let videos = &self.videos;
        self.multi.retain(|id| videos.iter().any(|v| v.id == *id));
        // Removed / renamed videos change the Moments list too.
        self.moment_list.dirty = true;
        let t = self.db().totals();
        self.totals = self.ok(t).unwrap_or_default();
    }

    fn reload_lists(&mut self) {
        let (t, g, a, m) = {
            let db = self.db();
            (db.all_tags(), db.genres(), db.actors(), db.moment_types())
        };
        self.all_tags = self.ok(t).unwrap_or_default();
        self.genres = self.ok(g).unwrap_or_default();
        self.actors = self.ok(a).unwrap_or_default();
        self.moment_types = self.ok(m).unwrap_or_default();
        self.moment_list.dirty = true;
    }

    fn ok<T>(&mut self, r: Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.status = format!("Error: {e}");
                None
            }
        }
    }

    /// Selects only this video.
    fn select(&mut self, id: i64) {
        self.multi = vec![id];
        self.sel_anchor = Some(id);
        self.show(id);
    }

    /// Catalog click: plain = only this video, Ctrl = toggle it, Shift = range from the anchor.
    fn select_click(&mut self, id: i64, ctrl: bool, shift: bool) {
        self.del_catalog = true;
        let pos = |a: i64| self.videos.iter().position(|v| v.id == a);
        if shift {
            if let (Some(a), Some(b)) = (self.sel_anchor.and_then(pos), pos(id)) {
                let (a, b) = (a.min(b), a.max(b));
                self.multi = self.videos[a..=b].iter().map(|v| v.id).collect();
                return self.show(id);
            }
        }
        if !ctrl {
            return self.select(id);
        }
        toggle(&mut self.multi, id);
        self.sel_anchor = Some(id);
        match if self.multi.contains(&id) { Some(id) } else { self.multi.last().copied() } {
            Some(p) => self.show(p),
            None => self.clear_selection(),
        }
    }

    fn clear_selection(&mut self) {
        self.selected = None;
        self.multi.clear();
        self.edit = None;
        self.scenes.clear();
        self.scene_sel.clear();
    }

    /// Shows a video in Details / Scenes / Cast without changing the multi-selection.
    fn show(&mut self, id: i64) {
        let (video, thumbs) = {
            let db = self.db();
            (db.video(id), db.thumbs(id))
        };
        self.selected = Some(id);
        self.scene_sel.clear();
        self.cast_sel = None;
        self.moment_sel = None;
        self.edit = self.ok(video).flatten();
        self.set_scenes(thumbs);
        self.reload_video_meta();
        self.reload_scene_tags();
    }

    fn reload_scenes(&mut self) {
        let Some(id) = self.selected else { return };
        let thumbs = self.db().thumbs(id);
        self.set_scenes(thumbs);
        self.reload_scene_tags();
    }

    fn set_scenes(&mut self, thumbs: Result<Vec<crate::db::Thumb>>) {
        let thumbs = self.ok(thumbs).unwrap_or_default();
        self.scenes = thumbs
            .into_iter()
            .filter_map(|t| {
                let tex = decode_tex(&self.ctx, &format!("scene{}", t.id), &t.image)?;
                let [w, h] = tex.size();
                Some(Scene { id: t.id, time: t.time, aspect: h as f32 / w.max(1) as f32, tex })
            })
            .collect();
    }

    fn reload_video_meta(&mut self) {
        let Some(id) = self.selected else { return };
        let (tags, cast, moments) = {
            let db = self.db();
            (db.video_tags(id), db.cast(id), db.moments_for_video(id))
        };
        self.video_tags = self.ok(tags).unwrap_or_default();
        self.cast = self.ok(cast).unwrap_or_default();
        self.video_moments = self.ok(moments).unwrap_or_default();
    }

    fn reload_scene_tags(&mut self) {
        let Some(id) = self.selected else { return };
        let r = self.db().scene_tags_for_video(id);
        let mut map: HashMap<i64, Vec<String>> = HashMap::new();
        for (tid, name) in self.ok(r).unwrap_or_default() {
            map.entry(tid).or_default().push(name);
        }
        self.scene_tags = map;
    }

    fn video_path(&self, id: i64) -> Option<String> {
        self.videos
            .iter()
            .find(|v| v.id == id)
            .map(|v| v.path.clone())
            .or_else(|| self.db().video(id).ok().flatten().map(|v| v.path))
    }

    fn play(&mut self, id: i64, t: f64) {
        let Some(path) = self.video_path(id) else { return };
        if !Path::new(&path).exists() {
            self.status = format!("File not found: {path}");
            return;
        }
        let title = Path::new(&path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        // Always reopen at `t` instead of seeking: libvlc set_time wedges on some WebM files
        // (time freezes and stop() never returns). Reopen with :start-time takes ~150 ms.
        let same = self.player_video == Some(id);
        if !same {
            // Seeks reopen the loaded video and are not new views.
            self.count_view(id);
        }
        self.player = None;
        self.player_video = None;
        self.player_seq = 0;
        self.seek_drag = None;
        self.seek_pending = None;
        if !same {
            self.player_tex = None;
            self.moment_draft = None;
            if self.fullscreen {
                self.set_fullscreen(false);
            }
        }
        match vlc::Player::open(Path::new(&path), t, self.ctx.clone()) {
            Ok(p) => {
                p.set_volume(self.volume);
                p.set_mute(self.muted);
                self.player = Some(p);
                self.player_video = Some(id);
                self.seek_pending = same.then_some(t);
        self.seek_started = Instant::now();
                self.show_player = true;
                self.status = format!("Playing {title} from {}", fmt_time(t));
                return;
            }
            Err(e) => self.status = format!("Embedded player unavailable ({e}); using ffplay"),
        }
        let r = hidden_cmd("ffplay")
            .args(["-autoexit", "-ss", &format!("{t:.2}"), "-window_title", &title])
            .arg(&path)
            .spawn();
        if r.is_err() {
            open_default(&path);
        }
    }

    /// Plays `id` from `t` in the system default player; pauses the embedded player if it shows `id`.
    fn play_external(&mut self, id: i64, t: f64) {
        let Some(path) = self.video_path(id) else { return };
        if !Path::new(&path).exists() {
            self.status = format!("File not found: {path}");
            return;
        }
        if self.player_video == Some(id) {
            if let Some(p) = &self.player {
                p.set_pause(true);
            }
        }
        self.count_view(id);
        #[cfg(test)]
        {
            self.last_external = Some((path, t));
        }
        #[cfg(not(test))]
        open_external(&path, t);
    }

    /// One more view of `id` (playback started, in the embedded player or externally).
    fn count_view(&mut self, id: i64) {
        let r = self.db().add_view(id);
        let Some((views, last)) = self.ok(r) else { return };
        for v in self.videos.iter_mut().chain(self.edit.as_mut().filter(|e| e.id == id)).filter(|v| v.id == id) {
            v.views = views;
            v.last_viewed = last.clone();
        }
    }

    /// Playback position, or the seek target while the reopened video is still opening.
    fn current_time(&self) -> f64 {
        self.seek_pending.or_else(|| self.player.as_ref().map(|p| p.time())).unwrap_or(0.0)
    }

    /// Continue the loaded video from `t` seconds. The position bar glides from where it was
    /// (or from where a drag left it) to `t`.
    fn seek(&mut self, t: f64) {
        let from = self.seek_drag.take().unwrap_or_else(|| self.current_time());
        let Some(id) = self.player_video else { return };
        self.seek_anim = Some((from, t.max(0.0), Instant::now()));
        self.play(id, t.max(0.0));
    }

    /// Position of the glide started by `seek`: eases from the old position to the target.
    fn seek_glide_pos(&mut self) -> Option<f64> {
        const SEEK_GLIDE: f64 = 0.12; // seconds
        let (from, to, at) = self.seek_anim?;
        let k = (at.elapsed().as_secs_f64() / SEEK_GLIDE).min(1.0);
        if k >= 1.0 {
            self.seek_anim = None;
            return None;
        }
        self.ctx.request_repaint();
        Some(from + (to - from) * k * k * (3.0 - 2.0 * k))
    }

    fn close_player(&mut self) {
        self.seek_anim = None;
        self.player = None;
        self.player_video = None;
        self.player_tex = None;
        self.player_seq = 0;
        self.seek_drag = None;
        self.seek_pending = None;
        self.moment_draft = None;
        if self.fullscreen {
            self.set_fullscreen(false);
        }
    }

    fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on && self.player.is_some();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn toggle_pause(&mut self) {
        match &self.player {
            None => {
                if let Some(id) = self.selected {
                    self.play(id, 0.0);
                }
            }
            Some(p) => match p.state() {
                vlc::State::Ended | vlc::State::Stopped | vlc::State::Error => {
                    if let Some(id) = self.player_video {
                        self.close_player();
                        self.play(id, 0.0);
                    }
                }
                vlc::State::Playing => p.set_pause(true),
                _ => p.set_pause(false),
            },
        }
    }

    /// Store the frame currently shown in the player as a new scene thumbnail.
    fn capture_scene(&mut self) -> Result<()> {
        let (Some(p), Some(id)) = (&self.player, self.player_video) else { return Ok(()) };
        let t = p.time();
        let (jpg, tw, th) = self.frame_jpeg()?;
        self.db().insert_thumb(id, t, &jpg, tw, th)?;
        if self.selected == Some(id) {
            self.reload_scenes();
        }
        self.status = format!("Captured scene at {}", fmt_time(t));
        Ok(())
    }

    /// The frame shown in the player as a scene-sized JPEG: (bytes, width, height).
    fn frame_jpeg(&self) -> Result<(Vec<u8>, u32, u32)> {
        let frame = self.player.as_ref().and_then(|p| p.last_frame()).ok_or_else(|| anyhow!("no video frame yet"))?;
        let [w, h] = frame.size;
        let rgb: Vec<u8> = frame.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
        let img = image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or_else(|| anyhow!("bad frame"))?;
        let tw = indexer::THUMB_WIDTH;
        let th = ((h as u32 * tw) / w.max(1) as u32).max(2);
        let small = image::imageops::resize(&img, tw, th, image::imageops::FilterType::Triangle);
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(small).write_to(&mut buf, image::ImageFormat::Jpeg)?;
        Ok((buf.into_inner(), tw, th))
    }

    // ---------- add videos ----------

    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        let mut files = Vec::new();
        for p in paths {
            if p.is_dir() {
                files.extend(indexer::collect(&p, self.include_sub));
            } else if indexer::is_video(&p) {
                files.push(p);
            }
        }
        let cataloged: Vec<bool> =
            files.iter().map(|f| self.db().video_id_by_path(&f.to_string_lossy()).ok().flatten().is_some()).collect();
        if !cataloged.is_empty() && cataloged.iter().all(|c| *c) {
            self.status = "All files are already indexed".into();
        }
        for (f, cataloged) in files.into_iter().zip(cataloged) {
            if self.queue.iter().any(|q| q.path == f) {
                continue;
            }
            self.queue.push(Queued { path: f, cataloged });
        }
    }

    fn interval(&self) -> f64 {
        if self.interval_pick == 0 {
            self.pref_interval
        } else {
            self.interval_pick as f64
        }
    }

    fn start_job(&mut self) {
        let files: Vec<PathBuf> = self.queue.iter().filter(|q| !q.cataloged).map(|q| q.path.clone()).collect();
        if files.is_empty() || self.job.is_some() {
            return;
        }
        let _ = self.db().set_setting("ThumbInterval", &self.pref_interval.to_string());
        let interval = self.interval();
        let genre = self.shared_genre.and_then(|g| self.genres.iter().find(|x| x.id == g)).map(|g| g.name.clone());
        self.spawn_job(Job { interval, tags: self.shared_tags.clone(), genre, rating: self.shared_rating, files });
        self.queue.clear();
    }

    /// Starts indexing on the background thread; progress arrives through `poll_job`.
    fn spawn_job(&mut self, job: Job) {
        self.log.push(format!("Indexing {} file(s), one scene every {}s", job.files.len(), job.interval));
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = self.ctx.clone();
        indexer::spawn(self.db().uri.clone(), job, cancel.clone(), tx, move || ctx.request_repaint());
        self.job = Some(RunningJob { rx, cancel, file_progress: 0.0, frame_progress: 0.0, current: String::new() });
        self.last_progress = 0.0;
    }

    fn poll_job(&mut self) {
        let Some(job) = &mut self.job else { return };
        let mut finished = false;
        let mut added = false;
        while let Ok(m) = job.rx.try_recv() {
            match m {
                Msg::File { index, total, path } => {
                    job.file_progress = index as f32 / total.max(1) as f32;
                    job.frame_progress = 0.0;
                    job.current = format!("{}/{}  {}", index + 1, total, path.display());
                }
                Msg::Frame { done, total } => job.frame_progress = done as f32 / total.max(1) as f32,
                Msg::Added => {
                    added = true;
                    self.log.push(format!("Added {}", job.current));
                }
                Msg::Skipped(p, why) => self.log.push(format!("Skipped {}: {why}", p.display())),
                Msg::Finished { added, cancelled } => {
                    finished = true;
                    self.last_progress = if cancelled { job.file_progress } else { 1.0 };
                    let s = format!("Indexing {}: {added} video(s) added", if cancelled { "cancelled" } else { "done" });
                    self.log.push(s.clone());
                    self.status = s;
                }
            }
        }
        if finished {
            self.job = None;
            let r = self.save_catalog();
            self.ok(r);
        }
        if added || finished {
            self.reload_lists();
            self.refresh_videos();
        }
    }

    // ---------- actions ----------

    fn apply(&mut self, acts: Vec<Act>) {
        for a in acts {
            if let Err(e) = self.apply_one(a) {
                self.status = format!("Error: {e}");
            }
        }
    }

    fn apply_one(&mut self, act: Act) -> Result<()> {
        match act {
            Act::Refresh => self.refresh_videos(),
            Act::Select(id) => self.select(id),
            Act::SelectClick(id, ctrl, shift) => self.select_click(id, ctrl, shift),
            Act::Step(d) => {
                let i = self.selected.and_then(|s| self.videos.iter().position(|v| v.id == s));
                let n = self.videos.len() as i64;
                if n > 0 {
                    let j = i.map(|i| (i as i64 + d as i64).clamp(0, n - 1)).unwrap_or(0) as usize;
                    let id = self.videos[j].id;
                    self.select(id);
                }
            }
            Act::Play(id, t) if self.external_player => self.play_external(id, t),
            Act::Play(id, t) => self.play(id, t),
            Act::OpenDefault(id, t) => self.play_external(id, t),
            Act::ShowInFolder(id) => {
                if let Some(p) = self.video_path(id) {
                    show_in_folder(&p);
                }
            }
            Act::RemoveVideo(_) | Act::RemoveVideos(_) if self.job.is_some() => {
                self.status = indexer::REMOVE_WHILE_INDEXING.into();
            }
            Act::RemoveVideo(id) => {
                if self.player_video == Some(id) {
                    self.close_player();
                }
                self.db().delete_video(id)?;
                self.covers.remove(&id);
                if self.selected == Some(id) {
                    self.clear_selection();
                }
                self.refresh_videos();
                self.reload_lists();
                self.status = "Video removed from catalog (file kept on disk)".into();
            }
            Act::RemoveVideos(ids) => match ids.as_slice() {
                [] => {}
                [id] => return self.apply_one(Act::RemoveVideo(*id)),
                _ => self.remove_dlg = Some(ids),
            },
            Act::SaveVideo => {
                if let Some(v) = self.edit.clone() {
                    self.db().update_video(&v)?;
                    if let Some(x) = self.videos.iter_mut().find(|x| x.id == v.id) {
                        *x = v;
                    }
                }
            }
            Act::AddTag(name) => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    return Ok(());
                }
                if matches!(self.tag_target, TagTarget::Video | TagTarget::Both) {
                    if let Some(id) = self.selected {
                        self.db().add_video_tag(id, &name)?;
                    }
                }
                if matches!(self.tag_target, TagTarget::Scenes | TagTarget::Both) {
                    for t in &self.scene_sel {
                        self.db().add_thumb_tag(*t, &name)?;
                    }
                }
                self.reload_video_meta();
                self.reload_scene_tags();
                self.reload_lists();
            }
            Act::RemoveTag(name) => {
                let Some(tag) = self.all_tags.iter().find(|t| t.name.eq_ignore_ascii_case(&name)).map(|t| t.id) else {
                    return Ok(());
                };
                if matches!(self.tag_target, TagTarget::Video | TagTarget::Both) {
                    if let Some(id) = self.selected {
                        self.db().remove_video_tag(id, tag)?;
                    }
                }
                if matches!(self.tag_target, TagTarget::Scenes | TagTarget::Both) {
                    for t in &self.scene_sel {
                        self.db().remove_thumb_tag(*t, tag)?;
                    }
                }
                self.reload_video_meta();
                self.reload_scene_tags();
            }
            Act::AddCast(actor) => {
                // Every selected video (Cast has ON CONFLICT REPLACE, so repeats are harmless).
                for id in self.multi.clone() {
                    self.db().add_cast(id, actor)?;
                }
                self.reload_video_meta();
                self.reload_lists(); // actors' video counts
            }
            Act::RemoveCast(actor) => {
                if let Some(id) = self.selected {
                    self.db().remove_cast(id, actor)?;
                    self.cast_sel = None;
                    self.reload_video_meta();
                    self.reload_lists();
                }
            }
            Act::DeleteScenes(ids) => {
                for tid in &ids {
                    self.db().delete_thumb(*tid)?;
                }
                self.scenes.retain(|s| !ids.contains(&s.id));
                self.scene_sel.clear();
            }
            Act::CoverFromScene(tid) => {
                if let Some(id) = self.selected {
                    self.db().set_cover_from_thumb(id, tid)?;
                    self.covers.remove(&id);
                }
            }
            Act::NewActorFromScene(tid) => {
                let img = self.db().thumb_image(tid)?.ok_or_else(|| anyhow!("scene not found"))?;
                let tex = decode_tex(&self.ctx, "actor_dlg", &img);
                self.actor_dlg = Some(ActorDlg { image: Some(img), tex, image_changed: true, cast_video: self.selected, ..Default::default() });
            }
            Act::KeywordScene(tid) => {
                if !self.scene_sel.contains(&tid) {
                    self.scene_sel = vec![tid];
                }
                self.tag_target = TagTarget::Scenes;
                self.side = Some(Side::Keywording);
            }
            Act::SaveSceneAs(tid) => {
                let img = self.db().thumb_image(tid)?.ok_or_else(|| anyhow!("scene not found"))?;
                if let Some(p) = rfd::FileDialog::new().add_filter("JPEG image", &["jpg"]).set_file_name("scene.jpg").save_file() {
                    std::fs::write(p, img)?;
                }
            }
            Act::NewActor => self.actor_dlg = Some(ActorDlg::default()),
            Act::NewCastActor => self.actor_dlg = Some(ActorDlg { cast_video: self.selected, ..Default::default() }),
            Act::EditActor(id) => {
                let a = self.actors.iter().find(|a| a.id == id).cloned().ok_or_else(|| anyhow!("actor not found"))?;
                let image = self.db().actor_image(id)?;
                let tex = image.as_deref().and_then(|b| decode_tex(&self.ctx, "actor_dlg", b));
                self.actor_dlg = Some(ActorDlg {
                    id: Some(id),
                    first: a.first,
                    last: a.last,
                    bio: a.bio,
                    link: a.link,
                    gender: a.gender,
                    image,
                    tex,
                    image_changed: false,
                    cast_video: None,
                });
            }
            Act::SaveActorDlg => {
                if let Some(d) = self.actor_dlg.take() {
                    let id = match d.id {
                        Some(id) => id,
                        None => self.db().insert_actor(&d.first, &d.last)?,
                    };
                    let a = Actor { id, first: d.first, last: d.last, bio: d.bio, link: d.link, gender: d.gender, videos: 0 };
                    self.db().update_actor(&a)?;
                    if let (true, Some(img)) = (d.image_changed, &d.image) {
                        self.db().set_actor_image(id, img)?;
                    }
                    if let (None, Some(v)) = (d.id, d.cast_video) {
                        self.db().add_cast(v, id)?;
                    }
                    self.portraits.remove(&id);
                    self.reload_lists();
                    self.reload_video_meta();
                    self.status = format!("Saved actor {}", a.name());
                }
            }
            Act::PickPortrait => {
                if let Some(p) = rfd::FileDialog::new().add_filter("Images", &["jpg", "jpeg", "png"]).pick_file() {
                    self.set_portrait(image::open(&p)?)?;
                }
            }
            Act::DropPortrait(p) => self.set_portrait(image::open(&p)?)?,
            Act::PastePortrait(report) => {
                let Ok(img) = arboard::Clipboard::new().and_then(|mut c| c.get_image()) else {
                    if report {
                        self.status = "Clipboard does not contain an image".into();
                    }
                    return Ok(());
                };
                let rgba = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
                    .ok_or_else(|| anyhow!("bad clipboard image"))?;
                self.set_portrait(image::DynamicImage::ImageRgba8(rgba))?;
            }
            Act::DeleteActor(id) => {
                self.db().delete_actor(id)?;
                if self.actor_sel == Some(id) {
                    self.actor_sel = None;
                }
                self.actor_multi.retain(|a| *a != id);
                self.filter.actor_ids.retain(|a| *a != id);
                self.filter_edit.actor_ids.retain(|a| *a != id);
                self.portraits.remove(&id);
                self.reload_lists();
                self.reload_video_meta();
            }
            Act::FilterByActor(id) => {
                self.filter = self.filter.cleared();
                self.filter.actor_ids = vec![id];
                self.filter_edit = self.filter.clone();
                self.tab = Tab::Catalog;
                self.refresh_videos();
            }
            Act::AddVideoDialog => {
                self.tab = Tab::Add;
                if let Some(f) = rfd::FileDialog::new().add_filter("Video", indexer::VIDEO_EXTS).pick_files() {
                    self.add_paths(f);
                }
            }
            Act::AddGenre(name) => {
                self.db().genre_id(&name)?;
                self.reload_lists();
            }
            Act::RenameGenre(id, name) => {
                self.db().rename_genre(id, &name)?;
                self.reload_lists();
            }
            Act::DeleteGenre(id) => {
                self.db().delete_genre(id)?;
                if let Some(v) = self.edit.as_mut().filter(|v| v.genre == Some(id)) {
                    v.genre = None;
                }
                if self.shared_genre == Some(id) {
                    self.shared_genre = None;
                }
                if self.filter.genre == Some(id) {
                    self.filter.genre = None;
                }
                self.filter_edit.genre = self.filter_edit.genre.filter(|g| *g != id);
                self.reload_lists();
                self.refresh_videos();
            }
            Act::DefaultGenres => {
                let n = self.db().add_default_genres()?;
                self.reload_lists();
                self.status = format!("Added {n} default genres");
            }
            act @ (Act::AddMomentType(_)
            | Act::SaveMomentType(_)
            | Act::DeleteMomentType(_)
            | Act::MoveMomentType(..)
            | Act::PickMomentTypeIcon(_)
            | Act::ClearMomentTypeIcon(_)) => self.apply_moment_type(act)?,
            act @ (Act::SaveMoment(..) | Act::DeleteMoment(_)) => self.apply_moment(act)?,
            Act::CheckCatalog => {
                let check = maintenance::check(self.db())?;
                self.status = format!(
                    "{} missing file(s), {} group(s) of duplicates, {} file size(s) updated",
                    check.missing.len(),
                    check.duplicates.len(),
                    check.sizes_updated
                );
                self.check_dlg = Some(CheckDlg { check, sel: HashSet::new() });
                self.refresh_videos();
            }
            Act::SetCatalogView(v) => {
                self.catalog_view = v;
                self.db().set_setting("CatalogView", v.key())?;
            }
            Act::StartJob => self.start_job(),
            Act::Capture => self.capture_scene()?,
            Act::ExportVideos(fields, format, path) => {
                let n = export::export(self.db(), &fields, format, &path)?;
                self.status = format!("Exported {n} video(s) to {}", path.display());
            }
        }
        Ok(())
    }

    /// Scales the image to portrait size and puts it into the open actor dialog.
    fn set_portrait(&mut self, img: image::DynamicImage) -> Result<()> {
        let bytes = portrait_jpeg(img)?;
        let tex = decode_tex(&self.ctx, "actor_dlg", &bytes);
        if let Some(d) = &mut self.actor_dlg {
            d.tex = tex;
            d.image = Some(bytes);
            d.image_changed = true;
        }
        Ok(())
    }

    // ---------- left pane group ----------

    /// One line per active filter criterion, shown in the filter combo instead of "[Custom filter]".
    fn filter_lines(&self) -> Vec<String> {
        let f = &self.filter;
        let mut out = Vec::new();
        let texts = [
            ("Title", &f.title),
            ("Path", &f.path),
            ("Description", &f.description),
            ("Link", &f.link),
            ("Keyword contains", &f.keyword),
            ("Actor contains", &f.actor),
        ];
        for (label, s) in texts {
            if !s.trim().is_empty() {
                out.push(format!("{label}: {}", s.trim()));
            }
        }
        if let Some(name) = f.genre.and_then(|g| self.genres.iter().find(|x| x.id == g)) {
            out.push(format!("Genre: {}", name.name));
        }
        if f.rating > 0 {
            let op = match f.rating_cmp {
                RatingCmp::BelowOrEqual => "<=",
                RatingCmp::Equal => "=",
                RatingCmp::AboveOrEqual => ">=",
            };
            out.push(format!("Rating {op} {}", f.rating));
        }
        if !f.tag_ids.is_empty() {
            let names: Vec<&str> = f.tag_ids.iter().filter_map(|id| self.all_tags.iter().find(|t| t.id == *id)).map(|t| t.name.as_str()).collect();
            let mode = if f.tags_all { "all" } else { "any" };
            out.push(format!("Keywords ({mode}): {}", names.join(", ")));
        }
        if !f.actor_ids.is_empty() {
            let names: Vec<String> = f.actor_ids.iter().filter_map(|id| self.actors.iter().find(|a| a.id == *id)).map(|a| a.name()).collect();
            out.push(format!("Cast: {}", names.join(", ")));
        }
        out
    }

    fn ui_catalog(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal(|ui| {
            let active = self.filter.is_active();
            let lines = if active { self.filter_lines() } else { Vec::new() };
            let label = if active { lines.join("; ") } else { "[No filter]".to_string() };
            let combo = egui::ComboBox::from_id_salt("filter_combo")
                .width(ui.available_width() - 84.0 - 108.0)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(!active, "[No filter]").clicked() {
                        self.filter = self.filter.cleared();
                        self.filter_edit = self.filter.clone();
                        acts.push(Act::Refresh);
                    }
                    for line in &lines {
                        ui.label(line.as_str());
                    }
                });
            if active {
                combo.response.on_hover_text(lines.join("\n"));
            }
            if icon_button(ui, Icon::Funnel, 24.0, true).on_hover_text("Filter videos").clicked() {
                self.filter_edit = self.filter.clone();
                self.show_filter = true;
            }
            if ui.add_enabled(self.filter.is_active(), egui::Button::new("Clear")).on_hover_text("Clear filter").clicked() {
                self.filter = self.filter.cleared();
                self.filter_edit = self.filter.clone();
                if let Some(q) = &mut self.quick {
                    q.text.clear();
                }
                acts.push(Act::Refresh);
            }
            let mut view = self.catalog_view;
            let resp = theme::search_combo(ui, "catalog_view", 96.0, &mut view, &CatalogView::ALL, "")
                .on_hover_text("Show the catalog as a list or as tiles");
            if resp.changed() {
                acts.push(Act::SetCatalogView(view));
            }
        });
        ui.add_space(2.0);
        if self.catalog_view != CatalogView::Details {
            self.ui_catalog_tiles(ui, acts);
            return;
        }

        let total: f32 = self.col_w.iter().sum();
        let row_h = 36.0;
        let mods = ui.input(|i| i.modifiers);
        let db = self.db.as_ref().expect("catalog open");
        egui::ScrollArea::horizontal().id_salt("videos_h").auto_shrink([false; 2]).show(ui, |ui| {
            let (hdr, _) = ui.allocate_exact_size(Vec2::new(total, 22.0), Sense::hover());
            let mut x = hdr.left();
            for (ci, (_, name, _, sort)) in COLS.iter().enumerate() {
                let w = self.col_w[ci];
                let r = Rect::from_min_size(Pos2::new(x, hdr.top()), Vec2::new(w, hdr.height()));
                let state = sort.filter(|s| *s == self.filter.sort).map(|_| self.filter.desc);
                let sort = *sort;
                let clicked = theme::header_cell(ui, r, name, state);
                // Drag the right border of a header to resize the column.
                let grip = Rect::from_center_size(Pos2::new(r.right(), r.center().y), Vec2::new(6.0, r.height()));
                let g = ui.interact(grip, ui.id().with(("col_w", ci)), Sense::drag());
                if g.hovered() || g.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if g.dragged() {
                    self.col_w[ci] = (self.col_w[ci] + g.drag_delta().x).max(24.0);
                }
                if clicked && !g.hovered() {
                    if let Some(s) = sort {
                        if self.filter.sort == s {
                            self.filter.desc = !self.filter.desc;
                        } else {
                            self.filter.sort = s;
                            self.filter.desc = false;
                        }
                        acts.push(Act::Refresh);
                    }
                }
                x += w;
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().id_salt("videos").auto_shrink([false; 2]).show_rows(
                ui,
                row_h,
                self.videos.len(),
                |ui, range| {
                    for i in range {
                        let v = &self.videos[i];
                        let sel = self.multi.contains(&v.id);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(total, row_h), Sense::click());
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, &v.title));
                        let p = ui.painter_at(rect);
                        let fill = if sel {
                            SELECT
                        } else if resp.hovered() {
                            Color32::from_gray(0x50)
                        } else if i % 2 == 0 {
                            ROW_A
                        } else {
                            ROW_B
                        };
                        p.rect_filled(rect, 0.0, fill);
                        if sel {
                            p.rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(2.0, LIME));
                        }
                        let mut x = rect.left();
                        for (ci, (col, ..)) in COLS.iter().enumerate() {
                            let w = self.col_w[ci];
                            let cell = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, row_h)).shrink2(Vec2::new(3.0, 2.0));
                            let cp = ui.painter_at(cell);
                            let txt = |s: String, font: FontId| {
                                cp.text(cell.left_center(), Align2::LEFT_CENTER, s, font, TEXT);
                            };
                            let normal = || FontId::proportional(12.0);
                            match col {
                                Col::Id => txt(v.id.to_string(), normal()),
                                Col::Preview => {
                                    let tex = cached_tex(&mut self.covers, &self.ctx, v.id, "cover", || db.video_cover(v.id).ok().flatten());
                                    if let Some(t) = tex {
                                        let [tw, th] = t.size();
                                        let s = (cell.width() / tw as f32).min(cell.height() / th as f32);
                                        let size = Vec2::new(tw as f32 * s, th as f32 * s);
                                        let r = Rect::from_min_size(Pos2::new(cell.left(), cell.center().y - size.y / 2.0), size);
                                        egui::Image::new(&t).paint_at(ui, r);
                                    }
                                }
                                Col::Title => txt(v.title.clone(), theme::bold(12.0)),
                                Col::Length => txt(fmt_time(v.length), theme::bold(12.0)),
                                Col::Rating => {
                                    cp.text(cell.left_center(), Align2::LEFT_CENTER, stars(v.rating), FontId::proportional(12.0), Color32::GOLD);
                                }
                                Col::Size => txt(human_size(v.file_size), normal()),
                                Col::Added => txt(v.index_time.clone(), normal()),
                                Col::Path => txt(v.path.clone(), normal()),
                                Col::Link => txt(v.link.clone(), normal()),
                                Col::Views => txt(v.views.to_string(), normal()),
                                Col::Moments => txt(v.moments.to_string(), normal()),
                            }
                            x += w;
                        }
                        let resp = resp.on_hover_text(format!("{}\n{}", v.title, v.path));
                        catalog_click(&resp, v.id, &self.multi, mods, acts);
                    }
                },
            );
        });
    }

    /// Video Catalog as tiles (cover, title, length); `catalog_view` sets the tile size.
    fn ui_catalog_tiles(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // No column headers here: sort with a combo + direction button.
        ui.horizontal(|ui| {
            ui.label("Sort by:");
            let items: Vec<_> = COLS.iter().filter_map(|c| c.3.map(|s| (s, c.1))).collect();
            let mut sort = self.filter.sort;
            if theme::search_combo(ui, "tile_sort", 90.0, &mut sort, &items, "").changed() {
                self.filter.sort = sort;
                acts.push(Act::Refresh);
            }
            let dir = if self.filter.desc { "Descending" } else { "Ascending" };
            if ui.button(dir).on_hover_text("Sort direction").clicked() {
                self.filter.desc = !self.filter.desc;
                acts.push(Act::Refresh);
            }
        });
        let w = self.catalog_view.tile_width();
        let size = Vec2::new(w, (w * 9.0 / 16.0 + 26.0).round());
        let gap = 6.0;
        // A row must fit next to the vertical scroll bar, or it would overflow the pane.
        let scroll = ui.spacing().scroll;
        let inner = ui.available_width() - scroll.bar_width - scroll.bar_inner_margin - scroll.bar_outer_margin;
        let cols = (((inner + gap) / (w + gap)).floor() as usize).max(1);
        let rows = self.videos.len().div_ceil(cols);
        let max_chars = ((w - 12.0) / 7.0).max(4.0) as usize;
        let mods = ui.input(|i| i.modifiers);
        let db = self.db.as_ref().expect("catalog open");
        ui.spacing_mut().item_spacing = Vec2::splat(gap);
        egui::ScrollArea::vertical().id_salt("video_tiles").auto_shrink([false; 2]).show_rows(ui, size.y, rows, |ui, range| {
            for r in range {
                ui.horizontal(|ui| {
                    for v in self.videos.iter().skip(r * cols).take(cols) {
                        let tex = cached_tex(&mut self.covers, &self.ctx, v.id, "cover", || db.video_cover(v.id).ok().flatten());
                        let lines = [elide(&v.title, max_chars)];
                        let length = fmt_time(v.length);
                        let resp = theme::tile(ui, size, tex.as_ref(), &lines, Some(&length), self.multi.contains(&v.id), None, None)
                            .on_hover_text(format!("{}\n{}", v.title, v.path));
                        catalog_click(&resp, v.id, &self.multi, mods, acts);
                    }
                });
            }
        });
    }

    fn ui_add(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::ScrollArea::vertical().id_salt("addpane").auto_shrink([false; 2]).show(ui, |ui| {
            theme::section(ui, "add1", "1. Drag and Drop files here", true, |ui| {
                // White list like the original ListView.
                let (hdr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
                let split = hdr.left() + 90.0;
                theme::header_cell(ui, Rect::from_min_max(hdr.min, Pos2::new(split, hdr.bottom())), "Cataloged", None);
                theme::header_cell(ui, Rect::from_min_max(Pos2::new(split, hdr.top()), hdr.max), "Path", None);
                let mut remove: Option<usize> = None;
                let mut remove_cataloged = false;
                let mut remove_all = false;
                egui::Frame::none().fill(Color32::WHITE).show(ui, |ui| {
                    ui.set_min_size(Vec2::new(ui.available_width(), 120.0));
                    egui::ScrollArea::vertical().id_salt("queue").max_height(220.0).show(ui, |ui| {
                        if self.queue.is_empty() {
                            ui.label(RichText::new("Drop video files here to add them").color(TEXT_GRAY));
                        }
                        for (i, q) in self.queue.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::click());
                            if resp.clicked() {
                                self.queue_sel = Some(i);
                            }
                            let p = ui.painter_at(r);
                            let dark = Color32::from_gray(0x20);
                            if self.queue_sel == Some(i) {
                                p.rect_filled(r, 0.0, SELECT);
                            }
                            p.text(r.left_center() + Vec2::new(4.0, 0.0), Align2::LEFT_CENTER, if q.cataloged { "Yes" } else { "No" }, FontId::proportional(12.0), dark);
                            p.text(Pos2::new(r.left() + 90.0, r.center().y), Align2::LEFT_CENTER, q.path.display().to_string(), FontId::proportional(12.0), dark);
                            resp.context_menu(|ui| {
                                if ui.button("Remove").clicked() {
                                    remove = Some(i);
                                    ui.close_menu();
                                }
                                if ui.button("Remove All Cataloged").clicked() {
                                    remove_cataloged = true;
                                    ui.close_menu();
                                }
                                if ui.button("Remove All").clicked() {
                                    remove_all = true;
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                });
                ui.horizontal(|ui| {
                    let sel_ok = self.queue_sel.is_some_and(|i| i < self.queue.len());
                    if ui.add_enabled(sel_ok, egui::Button::new("Remove selected")).on_hover_text("Remove the selected video from the list (the file stays)").clicked() {
                        remove = self.queue_sel;
                    }
                    if !self.queue.is_empty() && self.queue.iter().all(|q| q.cataloged) {
                        ui.label(RichText::new("All files are already indexed").color(TEXT_GRAY));
                    }
                });
                if remove.is_some() || remove_cataloged || remove_all {
                    self.queue_sel = None;
                }
                if let Some(i) = remove {
                    self.queue.remove(i);
                }
                if remove_cataloged {
                    self.queue.retain(|q| !q.cataloged);
                }
                if remove_all {
                    self.queue.clear();
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.include_sub, "Include Subfolders")
                        .on_hover_text("Scan every subfolder for videos when you add a folder");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if big_button(ui, Icon::File, "File").on_hover_text("Add a single video file").clicked() {
                            if let Some(f) = rfd::FileDialog::new().add_filter("Video", indexer::VIDEO_EXTS).pick_files() {
                                self.add_paths(f);
                            }
                        }
                        if big_button(ui, Icon::Folder, "Folder").on_hover_text("Add all videos from a folder").clicked() {
                            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                self.add_paths(vec![d]);
                            }
                        }
                    });
                });
            });
            theme::section(ui, "add2", "2. Set thumb generation interval", false, |ui| {
                for s in [60, 120, 300] {
                    ui.radio_value(&mut self.interval_pick, s, format!("{s} seconds"));
                }
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.interval_pick, 0, "Custom");
                    ui.add(egui::DragValue::new(&mut self.pref_interval).range(1.0..=3600.0).suffix(" s"));
                });
            });
            theme::section(ui, "add3", "3. Fill out shared properties", false, |ui| {
                egui::Grid::new("shared").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Keywords:");
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut self.shared_tag_input).desired_width(160.0));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if ui.button("Add").clicked() || enter {
                            let t = std::mem::take(&mut self.shared_tag_input).trim().to_string();
                            if !t.is_empty() && !self.shared_tags.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                                self.shared_tags.push(t);
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.horizontal_wrapped(|ui| {
                        let mut rm = None;
                        for (i, t) in self.shared_tags.iter().enumerate() {
                            if ui.link(t).on_hover_text("Click to remove").clicked() {
                                rm = Some(i);
                            }
                        }
                        if let Some(i) = rm {
                            self.shared_tags.remove(i);
                        }
                    });
                    ui.end_row();
                    ui.label("Genre:");
                    ui.horizontal(|ui| {
                        genre_combo(ui, "shared_genre", &self.genres, &mut self.shared_genre);
                        if ui.button("...").on_hover_text("Edit genres").clicked() {
                            self.genres_dlg = Some(GenresDlg::default());
                        }
                    });
                    ui.end_row();
                    ui.label("Rating:");
                    rating_widget(ui, &mut self.shared_rating);
                    ui.end_row();
                });
            });
            theme::section(ui, "add4", "4. Index video(s)", true, |ui| {
                let pending = self.queue.iter().filter(|q| !q.cataloged).count();
                ui.horizontal(|ui| {
                    if ui.add_enabled(pending > 0 && self.job.is_none(), egui::Button::new("Start").min_size(Vec2::new(90.0, 26.0))).clicked() {
                        acts.push(Act::StartJob);
                    }
                    if ui.add_enabled(self.job.is_some(), egui::Button::new("Stop").min_size(Vec2::new(90.0, 26.0))).clicked() {
                        if let Some(job) = &self.job {
                            job.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    ui.label(RichText::new(format!("{pending} video(s) to index")).color(TEXT_GRAY));
                });
                if let Some(job) = &self.job {
                    ui.label(&job.current);
                    theme::progress_bar(ui, job.file_progress, 12.0, LIME.gamma_multiply(0.8));
                    theme::progress_bar(ui, job.frame_progress, 12.0, LIME.gamma_multiply(0.8));
                }
                egui::ScrollArea::vertical().id_salt("log").max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in &self.log {
                        ui.label(RichText::new(l).small().color(TEXT_GRAY));
                    }
                });
            });
        });
    }

    fn ui_actors(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        theme::section(ui, "actor_filter", "Filter Actors on...", true, |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 70.0) / 2.0;
                ui.add(egui::TextEdit::singleline(&mut self.actor_first_q).hint_text("First Name").desired_width(w));
                ui.add(egui::TextEdit::singleline(&mut self.actor_last_q).hint_text("Last Name").desired_width(w));
                if ui.button("Reset").on_hover_text("Clear all filters").clicked() {
                    self.actor_first_q.clear();
                    self.actor_last_q.clear();
                }
            });
        });
        let (fq, lq) = (self.actor_first_q.to_lowercase(), self.actor_last_q.to_lowercase());
        let size = Vec2::new(110.0, 140.0) * self.zoom;
        let db = self.db.as_ref().expect("catalog open");
        let bottom = 34.0;
        egui::ScrollArea::vertical()
            .id_salt("actors")
            .max_height(ui.available_height() - bottom)
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                    for a in self.actors.iter().filter(|a| {
                        a.first.to_lowercase().contains(&fq) && a.last.to_lowercase().contains(&lq)
                    }) {
                        let tex = cached_tex(&mut self.portraits, &self.ctx, a.id, "actor", || db.actor_image(a.id).ok().flatten());
                        let sel = self.actor_multi.contains(&a.id);
                        // Actors that go to Cast with this one: the Ctrl+click selection if it holds it.
                        let group = if sel { self.actor_multi.clone() } else { vec![a.id] };
                        // One widget for click (select) and drag (to Cast); `dnd_drag_source` puts a
                        // drag-only widget on top and swallows the clicks.
                        let resp = actor_tile(ui, size, tex.as_ref(), a, sel).interact(Sense::click_and_drag());
                        resp.dnd_set_drag_payload(group.clone());
                        if let (true, Some(t), Some(pos)) = (resp.dragged(), &tex, ui.ctx().pointer_interact_pos()) {
                            let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, resp.id));
                            let r = Rect::from_center_size(pos, resp.rect.size() * 0.8);
                            p.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_white_alpha(200));
                        }
                        if resp.clicked() {
                            // Ctrl+click adds / removes the actor, a plain click selects only it.
                            if ui.input(|i| i.modifiers.command) {
                                if sel {
                                    self.actor_multi.retain(|id| *id != a.id);
                                } else {
                                    self.actor_multi.push(a.id);
                                }
                                self.actor_sel = self.actor_multi.last().copied();
                            } else {
                                self.actor_sel = Some(a.id);
                                self.actor_multi = vec![a.id];
                            }
                        }
                        if resp.double_clicked() {
                            acts.push(Act::EditActor(a.id));
                        }
                        let resp = resp.on_hover_text(actor_tooltip(a));
                        resp.context_menu(|ui| {
                            if ui.button("Edit").clicked() {
                                acts.push(Act::EditActor(a.id));
                                ui.close_menu();
                            }
                            let actors = if group.len() > 1 { format!("Add {} Actors to Cast", group.len()) } else { "Add to Cast".into() };
                            let n = self.multi.len();
                            let label = if n > 1 { format!("{actors} ({n} videos)") } else { actors };
                            if self.selected.is_some() && ui.button(label).clicked() {
                                acts.extend(group.iter().map(|id| Act::AddCast(*id)));
                                ui.close_menu();
                            }
                            if ui.button("Delete").on_hover_text("Delete actor from catalog").clicked() {
                                acts.push(Act::DeleteActor(a.id));
                                ui.close_menu();
                            }
                            if ui.button("Filter videos on").on_hover_text("Find videos with this actor").clicked() {
                                acts.push(Act::FilterByActor(a.id));
                                ui.close_menu();
                            }
                        });
                    }
                });
            });
        ui.horizontal(|ui| {
            if theme::button(ui, "New").on_hover_text("Add a new actor to the database").clicked() {
                acts.push(Act::NewActor);
            }
            if ui.add_enabled(self.actor_sel.is_some(), egui::Button::new("Edit").min_size(Vec2::new(90.0, 26.0))).clicked() {
                if let Some(id) = self.actor_sel {
                    acts.push(Act::EditActor(id));
                }
            }
        });
    }

    // ---------- right (auto-hide) panes ----------

    fn ui_details(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some(v) = &mut self.edit else {
            ui.label(RichText::new("Select a video in the catalog").color(TEXT_GRAY));
            return;
        };
        let mut save = false;
        egui::Grid::new("details_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            let w = (ui.available_width() - 90.0).max(140.0);
            ui.label("Title:");
            save |= ui.add(egui::TextEdit::singleline(&mut v.title).desired_width(w)).lost_focus();
            ui.end_row();
            ui.label("Added:");
            ui.label(&v.index_time);
            ui.end_row();
            ui.label("Length:");
            ui.label(fmt_time(v.length));
            ui.end_row();
            ui.label("FileSize:");
            ui.label(human_size(v.file_size));
            ui.end_row();
            ui.label("Views:");
            ui.label(if v.views > 0 { format!("{} (last {})", v.views, v.last_viewed) } else { "0".into() })
                .on_hover_text("How many times playback of this video was started");
            ui.end_row();
            ui.label("Description:");
            save |= ui.add(egui::TextEdit::multiline(&mut v.description).desired_rows(4).desired_width(w)).lost_focus();
            ui.end_row();
            ui.label("Genre:");
            ui.horizontal(|ui| {
                save |= genre_combo(ui, "genre", &self.genres, &mut v.genre);
                if ui.button("...").on_hover_text("Edit genres").clicked() {
                    self.genres_dlg = Some(GenresDlg::default());
                }
            });
            ui.end_row();
            ui.label("Rating:");
            save |= rating_widget(ui, &mut v.rating);
            ui.end_row();
            ui.label("Link:");
            ui.horizontal(|ui| {
                save |= ui.add(egui::TextEdit::singleline(&mut v.link).desired_width(w - 40.0)).lost_focus();
                if ui.add_enabled(!v.link.trim().is_empty(), egui::Button::new("Go")).clicked() {
                    open_default(v.link.trim());
                }
            });
            ui.end_row();
            ui.label("Video:");
            ui.add(egui::Label::new(RichText::new(&v.path).small()).wrap());
            ui.end_row();
        });
        if save {
            acts.push(Act::SaveVideo);
        }
    }

    fn ui_keywording(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.selected.is_none() {
            ui.label(RichText::new("Select a video in the catalog").color(TEXT_GRAY));
            return;
        }
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.tag_target, TagTarget::Video, "Tag Video");
            let n = self.scene_sel.len();
            ui.radio_value(&mut self.tag_target, TagTarget::Scenes, format!("Tag ({n}) selected scenes"));
            ui.radio_value(&mut self.tag_target, TagTarget::Both, "Tag Both").on_hover_text("Tag video and selected scenes");
        });
        let mut shown: Vec<String> = Vec::new();
        if matches!(self.tag_target, TagTarget::Video | TagTarget::Both) {
            shown.extend(self.video_tags.iter().map(|t| t.name.clone()));
        }
        if matches!(self.tag_target, TagTarget::Scenes | TagTarget::Both) {
            for s in &self.scene_sel {
                shown.extend(self.scene_tags.get(s).into_iter().flatten().cloned());
            }
        }
        shown.sort_by_key(|s| s.to_lowercase());
        shown.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        egui::Frame::none().fill(DARK).inner_margin(4.0).show(ui, |ui| {
            ui.set_min_size(Vec2::new(ui.available_width(), 24.0));
            ui.horizontal_wrapped(|ui| {
                for t in &shown {
                    if ui.link(t).on_hover_text("Click to remove keyword").clicked() {
                        acts.push(Act::RemoveTag(t.clone()));
                    }
                }
            });
        });
        let r = egui::Frame::none()
            .fill(Color32::WHITE)
            .inner_margin(4.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.tag_input)
                        .hint_text(RichText::new("Type your new keyword here. Enter to add").italics().color(Color32::from_gray(0x80)))
                        .text_color(Color32::from_gray(0x20))
                        .frame(false)
                        .desired_width(f32::INFINITY),
                )
            })
            .inner;
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            acts.push(Act::AddTag(std::mem::take(&mut self.tag_input)));
            r.request_focus();
        }
        ui.label("Suggestions:");
        let q = self.tag_input.trim().to_lowercase();
        egui::Frame::none().fill(DARK).inner_margin(4.0).show(ui, |ui| {
            ui.set_min_size(Vec2::new(ui.available_width(), 24.0));
            egui::ScrollArea::vertical().id_salt("suggest").max_height(200.0).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for t in self
                        .all_tags
                        .iter()
                        .filter(|t| !shown.iter().any(|s| s.eq_ignore_ascii_case(&t.name)) && t.name.to_lowercase().contains(&q))
                    {
                        if ui.link(&t.name).clicked() {
                            acts.push(Act::AddTag(t.name.clone()));
                        }
                    }
                });
            });
        });
    }

    fn ui_actions(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some(id) = self.selected else {
            ui.label(RichText::new("Select a video in the catalog").color(TEXT_GRAY));
            return;
        };
        theme::section(ui, "common_actions", "Common Actions", true, |ui| {
            let w = Vec2::new(ui.available_width().min(256.0), 26.0);
            if ui.add(egui::Button::new("Play").min_size(w)).on_hover_text("Play video file in external video player").clicked() {
                acts.push(Act::OpenDefault(id, 0.0));
            }
            if ui.add(egui::Button::new("Open Folder").min_size(w)).on_hover_text("Open folder containing the video file").clicked() {
                acts.push(Act::ShowInFolder(id));
            }
            let n = self.multi.len();
            let label = if n > 1 { format!("Remove ({n})") } else { "Remove".into() };
            if ui.add(egui::Button::new(label).min_size(w)).on_hover_text("Remove this video from the catalog").clicked() {
                acts.push(Act::RemoveVideos(if n > 1 { self.multi.clone() } else { vec![id] }));
            }
        });
    }

    fn ui_cast(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.selected.is_none() {
            ui.label(RichText::new("Select a video in the catalog").color(TEXT_GRAY));
            return;
        }
        // Fixed-height row: a bare right_to_left layout would take all remaining height and push the drop zone off-screen.
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 26.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(self.cast_sel.is_some(), egui::Button::new("Remove")).on_hover_text("Remove the selected Actor from this video").clicked() {
                if let Some(a) = self.cast_sel {
                    acts.push(Act::RemoveCast(a));
                }
            }
            if ui.add_enabled(self.cast_sel.is_some(), egui::Button::new("Edit")).on_hover_text("Edit the selected Actor").clicked() {
                if let Some(a) = self.cast_sel {
                    acts.push(Act::EditActor(a));
                }
            }
            if ui.button("New").on_hover_text("Create a new actor and add it to this video").clicked() {
                acts.push(Act::NewCastActor);
            }
        });
        let db = self.db.as_ref().expect("catalog open");
        let size = Vec2::new(110.0, 140.0) * self.zoom;
        let frame = egui::Frame::none().fill(PANEL).inner_margin(4.0);
        let (_, dropped) = ui.dnd_drop_zone::<Vec<i64>, ()>(frame, |ui| {
            ui.set_min_size(ui.available_size());
            if self.cast.is_empty() {
                ui.label(RichText::new("Drag Actors here from the Actors window").color(TEXT_GRAY));
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                for a in &self.cast {
                    let tex = cached_tex(&mut self.portraits, &self.ctx, a.id, "actor", || db.actor_image(a.id).ok().flatten());
                    let resp = actor_tile(ui, size, tex.as_ref(), a, self.cast_sel == Some(a.id)).on_hover_text(actor_tooltip(a));
                    if resp.clicked() {
                        self.cast_sel = Some(a.id);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Edit").clicked() {
                            acts.push(Act::EditActor(a.id));
                            ui.close_menu();
                        }
                        if ui.button("Remove").on_hover_text("Remove actor from video").clicked() {
                            acts.push(Act::RemoveCast(a.id));
                            ui.close_menu();
                        }
                        if ui.button("Filter videos on").on_hover_text("Find videos with this actor").clicked() {
                            acts.push(Act::FilterByActor(a.id));
                            ui.close_menu();
                        }
                    });
                }
            });
        });
        if let Some(ids) = dropped {
            acts.extend(ids.iter().map(|id| Act::AddCast(*id)));
        }
    }

    // ---------- centre: Video Scenes ----------

    fn ui_scenes(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let title = self.edit.as_ref().map(|v| format!("Video Scenes - {}", v.title)).unwrap_or_else(|| "Video Scenes".into());
        theme::pane_title(ui, &title);
        let Some(vid) = self.selected else { return };
        let gap = 6.0;
        let tw = 160.0 * self.zoom;
        let aspect = self.scenes.first().map(|s| s.aspect).unwrap_or(9.0 / 16.0);
        let th = tw * aspect;
        let cols = (((ui.available_width() - 12.0 + gap) / (tw + gap)).floor() as usize).max(1);
        let rows = self.scenes.len().div_ceil(cols);
        let ctrl = ui.input(|i| i.modifiers.command);
        egui::Frame::none().inner_margin(4.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(gap);
            egui::ScrollArea::vertical().id_salt("scenes").auto_shrink([false; 2]).show_rows(ui, th, rows, |ui, range| {
                for r in range {
                    ui.horizontal(|ui| {
                        for s in self.scenes.iter().skip(r * cols).take(cols) {
                            let sel = self.scene_sel.contains(&s.id);
                            let time = if self.show_time { vec![fmt_time(s.time)] } else { vec![] };
                            let tags = self.scene_tags.get(&s.id).map(|t| t.join(" "));
                            let resp = theme::tile(ui, Vec2::new(tw, th), Some(&s.tex), &time, tags.as_deref(), sel, None, None);
                            if resp.clicked() || resp.secondary_clicked() {
                                self.del_catalog = false;
                            }
                            if resp.clicked() {
                                if ctrl {
                                    toggle(&mut self.scene_sel, s.id);
                                } else {
                                    self.scene_sel = vec![s.id];
                                    // An external player would open a new window on every click.
                                    if !self.external_player {
                                        acts.push(Act::Play(vid, s.time));
                                    }
                                }
                            }
                            resp.context_menu(|ui| {
                                if !self.scene_sel.contains(&s.id) {
                                    self.scene_sel = vec![s.id];
                                }
                                if ui.button("Use image as Video Thumbnail").on_hover_text("Use this scene to represent this video").clicked() {
                                    acts.push(Act::CoverFromScene(s.id));
                                    ui.close_menu();
                                }
                                if ui.button("Keywording").on_hover_text("Set keyword for this scene").clicked() {
                                    acts.push(Act::KeywordScene(s.id));
                                    ui.close_menu();
                                }
                                if ui.button("Use image for New Actor portrait").clicked() {
                                    acts.push(Act::NewActorFromScene(s.id));
                                    ui.close_menu();
                                }
                                if ui.button("Remove frame(s)").on_hover_text("Remove this scene from the catalog").clicked() {
                                    acts.push(Act::DeleteScenes(self.scene_sel.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("Play from here").clicked() {
                                    acts.push(Act::Play(vid, s.time));
                                    ui.close_menu();
                                }
                                if ui.button("Save as").on_hover_text("Save thumbnail as file").clicked() {
                                    acts.push(Act::SaveSceneAs(s.id));
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                }
            });
        });
    }

    // ---------- Video Player pane ----------

    fn ui_player(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if let Some(p) = &self.player {
            if let Some((seq, img)) = p.frame_since(self.player_seq) {
                self.player_seq = seq;
                match &mut self.player_tex {
                    Some(t) => t.set(egui::ImageData::Color(img), egui::TextureOptions::LINEAR),
                    None => {
                        self.player_tex =
                            Some(self.ctx.load_texture("player", egui::ImageData::Color(img), egui::TextureOptions::LINEAR))
                    }
                }
            }
        }
        let has = self.player.is_some();
        let state = self.player.as_ref().map(|p| p.state());
        if let Some(t) = self.seek_pending {
            // Keep the target until the reopened video reaches it (libvlc reports 0 while it opens).
            let reached = self.player.as_ref().is_some_and(|p| (p.time() - t).abs() < 1.0);
            let failed = matches!(state, Some(vlc::State::Ended | vlc::State::Error));
            if reached || failed || self.seek_started.elapsed() > Duration::from_secs(3) {
                self.seek_pending = None;
            }
        }
        let len = self.player.as_ref().map(|p| p.length()).unwrap_or(0.0);
        let now = self.current_time();
        let glide = self.seek_glide_pos();
        let (mut toggle_play, mut fullscreen, mut stop) = (false, false, false);
        let mut seek_to: Option<f64> = None;

        if !self.fullscreen {
            theme::pane_title(ui, "Video Player");
        }
        // Fixed-height controls + video filling the rest: content never exceeds the panel,
        // otherwise the resizable bottom panel grows every frame.
        egui::TopBottomPanel::bottom("player_controls")
            .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 4.0)))
            .exact_height(104.0)
            .show_separator_line(false)
            .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add_space(6.0);
                if icon_button(ui, Icon::Rewind, 36.0, has).on_hover_text("Rewind 10 seconds").clicked() {
                    seek_to = Some((now - 10.0).max(0.0));
                }
                let playing = matches!(state, Some(vlc::State::Playing | vlc::State::Opening));
                let icon = if playing { Icon::Pause } else { Icon::Play };
                if icon_button(ui, icon, 46.0, has || self.selected.is_some()).on_hover_text(if playing { "Pause video" } else { "Play video" }).clicked() {
                    toggle_play = true;
                }
                if icon_button(ui, Icon::Stop, 36.0, has).on_hover_text("Stop video").clicked() {
                    stop = true;
                }
                if icon_button(ui, Icon::Forward, 36.0, has).on_hover_text("Forward 10 seconds").clicked() {
                    seek_to = Some(now + 10.0);
                }
                let right = 36.0 * 3.0 + 44.0 + 24.0;
                let w = (ui.available_width() - right).max(80.0);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    let shown = self.seek_drag.or(glide).unwrap_or(now);
                    ui.horizontal(|ui| {
                        if let Some(t) = self.moment_jump_buttons(ui) {
                            seek_to = Some(t);
                        }
                        self.moment_mark_buttons(ui);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 16.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(RichText::new(format!("{} / {}", fmt_time(shown), fmt_time(len))).size(10.0).color(TEXT_GRAY));
                                self.current_moment_icon(ui, shown);
                            },
                        );
                    });
                    let (r, pos) = seek_bar(ui, w, shown, len);
                    if has {
                        if r.dragged() {
                            self.seek_drag = Some(pos);
                        } else if r.drag_stopped() || r.clicked() {
                            seek_to = Some(pos);
                        }
                    }
                    if let Some(t) = self.moment_strip(ui, w, len, shown, acts) {
                        seek_to = Some(t);
                    }
                });
                if icon_button(ui, Icon::Camera, 36.0, has)
                    .on_hover_text("Capture a single frame from this position in the video.")
                    .clicked()
                {
                    acts.push(Act::Capture);
                }
                if icon_button(ui, Icon::Fullscreen, 36.0, has).on_hover_text("Go to fullscreen, Esc to end").clicked() {
                    fullscreen = true;
                }
                let en = self.player_video.is_some();
                let ext = icon_button(ui, Icon::External, 36.0, en);
                ext.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, en, "External player"));
                if ext.on_hover_text("Play video file in external video player").clicked() {
                    if let Some(id) = self.player_video {
                        acts.push(Act::OpenDefault(id, now));
                    }
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().slider_width = 36.0;
                    let mut vol = self.volume;
                    if ui.add(egui::Slider::new(&mut vol, 0..=100).vertical().show_value(false)).on_hover_text("Volume").changed() {
                        self.volume = vol;
                        if let Some(p) = &self.player {
                            p.set_volume(vol);
                        }
                    }
                    if speaker(ui, self.muted).on_hover_text("Mute").clicked() {
                        self.muted = !self.muted;
                        if let Some(p) = &self.player {
                            p.set_mute(self.muted);
                        }
                    }
                });
            });
            });
        egui::CentralPanel::default().frame(egui::Frame::none().fill(Color32::BLACK)).show_inside(ui, |ui| {
            let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            if let Some(t) = &self.player_tex {
                let [w, h] = t.size();
                let scale = (rect.width() / w as f32).min(rect.height() / h as f32);
                let r = Rect::from_center_size(rect.center(), Vec2::new(w as f32 * scale, h as f32 * scale));
                egui::Image::new(t).paint_at(ui, r);
            }
            if self.show_moment_plates {
                self.moment_overlay(ui, rect, self.seek_drag.or(glide).unwrap_or(now));
            }
            if resp.double_clicked() {
                fullscreen = true;
            }
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Video"));
            if self.player_video.is_some() {
                resp.context_menu(|ui| self.moment_menu(ui, None));
            }
            if let Some(s @ (vlc::State::Ended | vlc::State::Error)) = state {
                let msg = if s == vlc::State::Ended { "Ended" } else { "Cannot play this file" };
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, msg, FontId::proportional(20.0), Color32::WHITE);
            }
        });

        if let Some(t) = seek_to {
            self.seek(t);
        }
        if toggle_play {
            self.toggle_pause();
        }
        if fullscreen {
            self.set_fullscreen(!self.fullscreen);
        }
        if stop {
            self.close_player();
        }
    }

    /// Original shortcuts (mainwindow.baml InputBindings) that make sense in the clone.
    fn shortcuts(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let sc = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if sc(Modifiers::COMMAND, Key::N) {
            self.new_catalog = Some(NewCatalogDlg { path: None });
        }
        if sc(Modifiers::COMMAND, Key::O) {
            self.open_catalog_dialog();
        }
        if self.db.is_none() {
            return;
        }
        if sc(Modifiers::COMMAND, Key::Q) {
            acts.push(Act::NewActor);
        }
        if sc(Modifiers::COMMAND, Key::S) {
            let r = self.save_catalog();
            self.ok(r);
        }
        if sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::A) {
            acts.push(Act::AddVideoDialog);
        }
        if sc(Modifiers::COMMAND, Key::PageDown) {
            acts.push(Act::Step(1));
        }
        if sc(Modifiers::COMMAND, Key::PageUp) {
            acts.push(Act::Step(-1));
        }
        if self.tab == Tab::Catalog && sc(Modifiers::COMMAND, Key::F) {
            match &mut self.quick {
                Some(q) => q.focus = true,
                None => self.quick = Some(QuickSearch { text: String::new(), focus: true }),
            }
        }
        if sc(Modifiers::ALT, Key::Enter) {
            self.set_fullscreen(!self.fullscreen);
        }
        if ctx.wants_keyboard_input() || self.moment_popup.is_some() {
            return;
        }
        if self.tab == Tab::Catalog && sc(Modifiers::COMMAND, Key::A) && !self.videos.is_empty() {
            self.multi = self.videos.iter().map(|v| v.id).collect();
            self.del_catalog = true;
            if self.selected.is_none() {
                let id = self.videos[0].id;
                self.show(id);
            }
        }
        let (space, left, right, f, esc, del) = ctx.input(|i| {
            (
                i.key_pressed(Key::Space),
                i.key_pressed(Key::ArrowLeft) || (i.key_pressed(Key::A) && i.modifiers == Modifiers::NONE),
                i.key_pressed(Key::ArrowRight) || (i.key_pressed(Key::D) && i.modifiers == Modifiers::NONE),
                i.key_pressed(Key::F),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Delete),
            )
        });
        let plain = |k: Key| ctx.input(|i| i.key_pressed(k) && i.modifiers == Modifiers::NONE);
        if plain(Key::I) {
            self.moment_in();
        }
        if plain(Key::O) {
            self.moment_out();
        }
        if plain(Key::OpenBracket) || plain(Key::CloseBracket) {
            self.jump_moment(plain(Key::CloseBracket));
        }
        // Esc drops a moment being marked before it leaves fullscreen.
        let esc = if esc && self.moment_draft.is_some() {
            self.moment_cancel();
            false
        } else {
            esc
        };
        if space {
            self.toggle_pause();
        }
        if (left || right) && self.player.is_some() {
            let now = self.current_time();
            self.seek(now + if left { -10.0 } else { 10.0 });
        }
        if f {
            self.set_fullscreen(!self.fullscreen);
        }
        if esc && self.fullscreen {
            self.set_fullscreen(false);
        }
        if del && self.del_catalog {
            acts.push(Act::RemoveVideos(self.multi.clone()));
        } else if del && !self.scene_sel.is_empty() {
            acts.push(Act::DeleteScenes(self.scene_sel.clone()));
        }
    }

    // ---------- dialogs ----------

    fn ui_filter_window(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        if !self.show_filter {
            return;
        }
        let mut open = true;
        let mut hide = false;
        let moment_types = self.moment_types.clone();
        let type_icons: Vec<Option<TextureHandle>> = moment_types.iter().map(|t| self.type_icon(t)).collect();
        egui::Window::new("Filter Videos")
            .open(&mut open)
            .collapsible(false)
            .default_size([520.0, 440.0])
            .show(ctx, |ui| {
                let f = &mut self.filter_edit;
                ui.horizontal(|ui| {
                    for (t, n) in [
                        (FilterTab::Content, "Filter on Content"),
                        (FilterTab::Keywords, "Filter on Keywords"),
                        (FilterTab::Cast, "Filter on Cast"),
                        (FilterTab::Moments, "Filter on Moments"),
                    ] {
                        let active = self.filter_tab == t;
                        let b = egui::Button::new(RichText::new(n).color(if active { Color32::BLACK } else { TEXT }))
                            .fill(if active { Color32::from_gray(0xe8) } else { Color32::from_gray(0x3a) })
                            .rounding(0.0);
                        if ui.add(b).clicked() {
                            self.filter_tab = t;
                        }
                    }
                });
                egui::Frame::none().fill(PANEL).inner_margin(8.0).show(ui, |ui| {
                    ui.set_min_size(Vec2::new(ui.available_width(), 300.0));
                    match self.filter_tab {
                        FilterTab::Content => {
                            egui::Grid::new("fcontent").num_columns(3).spacing([8.0, 8.0]).show(ui, |ui| {
                                for (label, val, or) in [
                                    ("Title contains:", &mut f.title, true),
                                    ("Description contains:", &mut f.description, true),
                                    ("Link contains:", &mut f.link, true),
                                    ("File path contains:", &mut f.path, false),
                                ] {
                                    ui.label(label);
                                    ui.add(egui::TextEdit::singleline(val).desired_width(200.0));
                                    ui.label(if or { "OR" } else { "" });
                                    ui.end_row();
                                }
                                ui.label("AND Genre is:");
                                let mut items = vec![(None, "")];
                                items.extend(self.genres.iter().map(|g| (Some(g.id), g.name.as_str())));
                                theme::search_combo(ui, "fgenre", 120.0, &mut f.genre, &items, "");
                                ui.label("");
                                ui.end_row();
                                ui.label("AND Rating is:");
                                ui.horizontal(|ui| {
                                    let names = [
                                        (RatingCmp::BelowOrEqual, "Below or equal to"),
                                        (RatingCmp::Equal, "Equal to"),
                                        (RatingCmp::AboveOrEqual, "Above or Equal to"),
                                    ];
                                    theme::search_combo(ui, "fratingcmp", 130.0, &mut f.rating_cmp, &names, "");
                                    rating_widget(ui, &mut f.rating);
                                });
                                ui.end_row();
                            });
                        }
                        FilterTab::Keywords => {
                            ui.strong("[AND] Video Keywords");
                            ui.horizontal(|ui| {
                                ui.label("Match:");
                                ui.radio_value(&mut f.tags_all, false, "Any");
                                ui.radio_value(&mut f.tags_all, true, "All");
                            });
                            egui::ScrollArea::vertical().id_salt("ftags").max_height(240.0).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for t in &self.all_tags {
                                        if ui.selectable_label(f.tag_ids.contains(&t.id), &t.name).clicked() {
                                            toggle(&mut f.tag_ids, t.id);
                                        }
                                    }
                                });
                            });
                        }
                        FilterTab::Cast => {
                            ui.strong("[AND] Cast");
                            egui::ScrollArea::vertical().id_salt("factors").max_height(240.0).show(ui, |ui| {
                                for a in &self.actors {
                                    let mut on = f.actor_ids.contains(&a.id);
                                    if ui.checkbox(&mut on, a.name()).changed() {
                                        toggle(&mut f.actor_ids, a.id);
                                    }
                                }
                            });
                        }
                        FilterTab::Moments => {
                            ui.strong("[AND] Has a moment of any of these types");
                            egui::ScrollArea::vertical().id_salt("fmoments").max_height(240.0).show(ui, |ui| {
                                for (t, tex) in moment_types.iter().zip(&type_icons) {
                                    ui.horizontal(|ui| {
                                        moments::moment_icon(ui, t, tex.as_ref(), 16.0);
                                        let mut on = f.moment_type_ids.contains(&t.id);
                                        if ui.checkbox(&mut on, &t.name).changed() {
                                            toggle(&mut f.moment_type_ids, t.id);
                                        }
                                    });
                                }
                            });
                        }
                    }
                    // Buttons at the bottom of the 300 px panel. Fixed-height row: a bare right_to_left
                    // layout takes all remaining height and the window grows every frame.
                    ui.add_space((ui.min_rect().bottom() - 30.0 - ui.cursor().top()).max(0.0));
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::button(ui, "Use Filter").clicked() {
                            let (sort, desc) = (self.filter.sort, self.filter.desc);
                            self.filter = Filter { sort, desc, ..f.clone() };
                            acts.push(Act::Refresh);
                        }
                        if theme::button(ui, "Clear").clicked() {
                            match self.filter_tab {
                                FilterTab::Content => {
                                    *f = Filter {
                                        tag_ids: std::mem::take(&mut f.tag_ids),
                                        tags_all: f.tags_all,
                                        actor_ids: std::mem::take(&mut f.actor_ids),
                                        moment_type_ids: std::mem::take(&mut f.moment_type_ids),
                                        ..f.cleared()
                                    }
                                }
                                FilterTab::Keywords => f.tag_ids.clear(),
                                FilterTab::Cast => f.actor_ids.clear(),
                                FilterTab::Moments => f.moment_type_ids.clear(),
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "Hide").clicked() {
                        hide = true;
                    }
                    if theme::button(ui, "No Filter").clicked() {
                        self.filter = self.filter.cleared();
                        self.filter_edit = self.filter.clone();
                        acts.push(Act::Refresh);
                    }
                });
            });
        self.show_filter = open && !hide;
    }

    fn ui_actor_dialog(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some(d) = &mut self.actor_dlg else { return };
        let mut open = true;
        let mut cancel = false;
        let title = if d.id.is_some() { "Edit Actor" } else { "Add Actor" };
        egui::Window::new(title).open(&mut open).collapsible(false).default_size([780.0, 540.0]).show(ctx, |ui| {
            ui.columns(2, |c| {
                theme::section(&mut c[0], "dlg_name", "1.Name", true, |ui| {
                    ui.horizontal(|ui| {
                        let w = ui.available_width() / 2.0 - 6.0;
                        ui.add(egui::TextEdit::singleline(&mut d.first).hint_text("First Name").desired_width(w));
                        ui.add(egui::TextEdit::singleline(&mut d.last).hint_text("Last Name").desired_width(w));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Gender:").on_hover_text("Picks the placeholder shown while the actor has no portrait");
                        ui.radio_value(&mut d.gender, Gender::Male, "Male");
                        ui.radio_value(&mut d.gender, Gender::Female, "Female");
                        ui.radio_value(&mut d.gender, Gender::NotSet, "Not set");
                    });
                });
                theme::section(&mut c[0], "dlg_bio", "3.Bio", true, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut d.bio).desired_rows(8).desired_width(f32::INFINITY));
                });
                theme::section(&mut c[1], "dlg_portrait", "2.Portrait", true, |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 380.0), Sense::hover());
                    ui.painter().rect_filled(rect, 0.0, Color32::from_gray(0xc8));
                    let inner = rect.shrink(6.0);
                    ui.painter().rect_filled(inner, 0.0, Color32::BLACK);
                    if let Some(t) = &d.tex {
                        let [w, h] = t.size();
                        let s = (inner.width() / w as f32).min(inner.height() / h as f32).min(1.5);
                        egui::Image::new(t).paint_at(ui, Rect::from_center_size(inner.center(), Vec2::new(w as f32 * s, h as f32 * s)));
                    }
                    ui.horizontal(|ui| {
                        if theme::button(ui, "Paste Image").on_hover_text("Paste image from clipboard (Ctrl+V)").clicked() {
                            acts.push(Act::PastePortrait(true));
                        }
                        if theme::button(ui, "Pick Image").clicked() {
                            acts.push(Act::PickPortrait);
                        }
                    });
                });
            });
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, "Cancel").clicked() {
                    cancel = true;
                }
                if theme::button(ui, "OK").clicked() {
                    acts.push(Act::SaveActorDlg);
                }
            });
        });
        if !open || cancel {
            self.actor_dlg = None;
        }
    }

    /// Puts the quick-search text into the chosen filter fields (other filter criteria are kept).
    fn apply_quick_search(&mut self, text: &str) {
        let on = self.quick_fields;
        let pick = |i: usize| if on[i] { text.to_string() } else { String::new() };
        let f = &mut self.filter;
        f.title = pick(0);
        f.path = pick(1);
        f.description = pick(2);
        f.link = pick(3);
        f.keyword = pick(4);
        f.actor = pick(5);
        self.filter_edit = self.filter.clone();
        self.refresh_videos();
    }

    fn ui_quick_search(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        if self.tab != Tab::Catalog {
            self.quick = None;
        }
        let Some(q) = &mut self.quick else { return };
        let (mut changed, mut close, mut clear) = (false, false, false);
        let mut open = true;
        egui::Window::new("Quick Search")
            .open(&mut open)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::LEFT_TOP, [40.0, 70.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let te = ui.add(egui::TextEdit::singleline(&mut q.text).hint_text("Search...").desired_width(180.0));
                    if q.focus {
                        te.request_focus();
                        q.focus = false;
                    }
                    changed |= te.changed();
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                        clear = true;
                    }
                    let enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let go = icon_button(ui, Icon::Search, 24.0, true).on_hover_text("Search").clicked();
                    if ui.button("Clear").clicked() {
                        q.text.clear();
                        changed = true;
                    }
                    if enter || go {
                        close = true;
                        if let Some(v) = self.videos.first() {
                            acts.push(Act::Select(v.id));
                        }
                    }
                    for (on, name) in self.quick_fields.iter_mut().zip(QUICK_FIELDS) {
                        changed |= ui.checkbox(on, name).changed();
                    }
                    ui.label(RichText::new(format!("{} videos", self.videos.len())).color(TEXT_GRAY));
                });
            });
        let text = q.text.clone();
        if clear {
            self.apply_quick_search("");
        } else if changed {
            self.apply_quick_search(&text);
        }
        if close || !open {
            self.quick = None;
        }
    }

    fn ui_genres_dialog(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some(d) = &mut self.genres_dlg else { return };
        let mut open = true;
        egui::Window::new("Genres").open(&mut open).collapsible(false).default_size([320.0, 460.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let ok = ui.add(egui::TextEdit::singleline(&mut d.new).hint_text("New genre").desired_width(200.0));
                let enter = ok.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui.button("Add").clicked() || enter) && !d.new.trim().is_empty() {
                    acts.push(Act::AddGenre(std::mem::take(&mut d.new)));
                }
            });
            egui::ScrollArea::vertical().id_salt("genres").max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                for g in &self.genres {
                    if ui.selectable_label(d.sel == Some(g.id), &g.name).clicked() {
                        d.sel = Some(g.id);
                        d.rename = g.name.clone();
                    }
                }
            });
            ui.separator();
            ui.add_enabled_ui(d.sel.is_some(), |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.rename).desired_width(200.0));
                    if ui.button("Rename").clicked() && !d.rename.trim().is_empty() {
                        if let Some(id) = d.sel {
                            acts.push(Act::RenameGenre(id, d.rename.clone()));
                        }
                    }
                });
                if ui.button("Delete").on_hover_text("Videos with this genre become \"Not set\"").clicked() {
                    if let Some(id) = d.sel.take() {
                        acts.push(Act::DeleteGenre(id));
                        d.rename.clear();
                    }
                }
            });
            ui.separator();
            if ui.button("Add default genres").on_hover_text("Add the standard genres that are missing").clicked() {
                acts.push(Act::DefaultGenres);
            }
        });
        if !open {
            self.genres_dlg = None;
        }
    }

    fn ui_export_dialog(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some(d) = &mut self.export_dlg else { return };
        let mut open = true;
        egui::Window::new("Export Video List").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label("Format");
            ui.horizontal(|ui| {
                for f in export::Format::ALL {
                    ui.radio_value(&mut d.format, f, f.label());
                }
            });
            ui.separator();
            ui.label("Include");
            for f in export::Field::ALL {
                let mut on = d.fields.contains(&f);
                if ui.checkbox(&mut on, f.label()).changed() {
                    if on {
                        d.fields.insert(f);
                    } else {
                        d.fields.remove(&f);
                    }
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(!d.fields.is_empty(), egui::Button::new("Export...")).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter(d.format.label(), &[d.format.ext()])
                        .set_file_name(format!("videos.{}", d.format.ext()))
                        .save_file()
                    {
                        let fields = export::Field::ALL.into_iter().filter(|f| d.fields.contains(f)).collect();
                        acts.push(Act::ExportVideos(fields, d.format, p));
                    }
                }
            });
        });
        if !open {
            self.export_dlg = None;
        }
    }

    fn ui_check_dialog(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some(d) = &mut self.check_dlg else { return };
        let mut open = true;
        let mut tab = None;
        egui::Window::new("Duplicates and Missing Files").open(&mut open).collapsible(false).default_size([640.0, 480.0]).show(ctx, |ui| {
            // One row: tick box (remove), title (click = select in catalog), size, path.
            let mut row = |ui: &mut Ui, v: &Video, sel: &mut HashSet<i64>| {
                ui.horizontal(|ui| {
                    let mut on = sel.contains(&v.id);
                    if ui.checkbox(&mut on, "").changed() {
                        if on {
                            sel.insert(v.id);
                        } else {
                            sel.remove(&v.id);
                        }
                    }
                    if ui.link(&v.title).on_hover_text("Show in Video Catalog").clicked() {
                        acts.push(Act::Select(v.id));
                        tab = Some(Tab::Catalog);
                    }
                    ui.label(RichText::new(human_size(v.file_size)).color(TEXT_GRAY));
                    ui.add(egui::Label::new(RichText::new(&v.path).color(TEXT_GRAY)).truncate());
                });
            };
            egui::ScrollArea::vertical().id_salt("check").max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                theme::section(ui, "check_missing", &format!("Missing files ({})", d.check.missing.len()), true, |ui| {
                    if d.check.missing.is_empty() {
                        ui.label("All cataloged files exist.");
                    }
                    for v in &d.check.missing {
                        row(ui, v, &mut d.sel);
                    }
                });
                ui.add_space(8.0);
                let title = format!("Possible duplicates: same size, length and content ({})", d.check.duplicates.len());
                theme::section(ui, "check_dups", &title, true, |ui| {
                    if d.check.duplicates.is_empty() {
                        ui.label("No duplicates found.");
                    }
                    for g in &d.check.duplicates {
                        for v in g {
                            row(ui, v, &mut d.sel);
                        }
                        ui.separator();
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(!d.check.missing.is_empty(), egui::Button::new("Select all missing")).clicked() {
                    d.sel.extend(d.check.missing.iter().map(|v| v.id));
                }
                let n = d.sel.len();
                if ui
                    .add_enabled(n > 0, egui::Button::new(format!("Remove {n} from catalog")))
                    .on_hover_text("Remove the ticked videos from the catalog (files on disk are not deleted)")
                    .clicked()
                {
                    for id in d.sel.drain() {
                        acts.push(Act::RemoveVideo(id));
                        d.check.missing.retain(|v| v.id != id);
                        for g in &mut d.check.duplicates {
                            g.retain(|v| v.id != id);
                        }
                    }
                    d.check.duplicates.retain(|g| g.len() > 1);
                }
                if ui.button("Check again").clicked() {
                    acts.push(Act::CheckCatalog);
                }
            });
        });
        if let Some(t) = tab {
            self.tab = t;
        }
        if !open {
            self.check_dlg = None;
        }
    }

    fn ui_password_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.pw_dlg else { return };
        let (title, text, confirm) = match &d.mode {
            PwMode::Unlock(p, _) => ("Enter Password", format!("Catalog: {}", p.display()), false),
            PwMode::Protect(p) => (
                "Set Password",
                format!("{}
This catalog is not encrypted. Set a password; the file will be saved encrypted.", p.display()),
                true,
            ),
            PwMode::New(p) => ("Set Password", format!("New catalog: {}", p.display()), true),
            PwMode::Change => ("Change Password", "Enter the new catalog password.".to_string(), true),
        };
        let (mut ok, mut cancel) = (false, false);
        egui::Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(text);
            ui.add_space(6.0);
            egui::Grid::new("pw_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Password:");
                let r = ui.add(egui::TextEdit::singleline(&mut d.pw).password(true).desired_width(240.0));
                if d.focus {
                    r.request_focus();
                    d.focus = false;
                }
                ok |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !confirm;
                ui.end_row();
                if confirm {
                    ui.label("Confirm:");
                    let r = ui.add(egui::TextEdit::singleline(&mut d.pw2).password(true).desired_width(240.0));
                    ok |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.end_row();
                }
            });
            if confirm {
                ui.label(RichText::new("If you forget this password there is no way to recover the catalog.").color(TEXT_GRAY));
            }
            if !d.error.is_empty() {
                ui.label(RichText::new(&d.error).color(Color32::from_rgb(0xff, 0x70, 0x70)));
            }
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, "Cancel").clicked() {
                    cancel = true;
                }
                if theme::button(ui, "OK").clicked() {
                    ok = true;
                }
            });
        });
        if cancel {
            self.pw_dlg = None;
        } else if ok {
            let Some(d) = self.pw_dlg.take() else { return };
            match self.submit_password(&d.mode, &d.pw, &d.pw2) {
                Ok(()) => {}
                Err(e) => self.pw_dlg = Some(PasswordDlg { error: e.to_string(), pw: String::new(), pw2: String::new(), focus: true, ..d }),
            }
        }
    }

    /// "Remove N videos" confirmation (Remove with several videos selected).
    fn ui_remove_dialog(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some(ids) = &self.remove_dlg else { return };
        let (mut ok, mut cancel) = (false, false);
        egui::Window::new("Remove videos").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(format!("Remove {} videos from catalog? Files stay on disk.", ids.len()));
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 26.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cancel = theme::button(ui, "Cancel").clicked();
                ok = theme::button(ui, "OK").clicked();
            });
        });
        if ok {
            for id in self.remove_dlg.take().unwrap_or_default() {
                acts.push(Act::RemoveVideo(id));
            }
        } else if cancel {
            self.remove_dlg = None;
        }
    }

    fn ui_new_catalog_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.new_catalog else { return };
        let mut open = true;
        let (mut cancel, mut ok) = (false, false);
        egui::Window::new("Create new project").open(&mut open).collapsible(false).resizable(false).default_width(600.0).show(ctx, |ui| {
            egui::Frame::none().fill(Color32::from_gray(0x6a)).inner_margin(12.0).show(ui, |ui| {
                ui.vertical_centered(|ui| ui.label(RichText::new("Create new catalog").font(theme::bold(20.0))));
                ui.add_space(8.0);
                ui.label(
                    "Select where you want your video catalog to be stored. Make sure you have full write access to the folder \
                     you select and that the device has enough space for your catalog to grow.",
                );
                ui.add_space(6.0);
                ui.label("Click \"Pick Catalog File Location\" now to get started and then ok.");
                ui.add_space(8.0);
                ui.vertical_centered(|ui| theme::logo(ui, 30.0));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let txt = d.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "No Catalog file location selected yet".into());
                ui.label(txt);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "Pick Catalog File Location").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .set_title("New video catalog")
                            .add_filter("Video catalog", &["fvc"])
                            .set_file_name("MyVideos.fvc")
                            .save_file()
                        {
                            d.path = Some(p);
                        }
                    }
                });
            });
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(d.path.is_some(), egui::Button::new(RichText::new("OK").size(14.0)).min_size(Vec2::new(90.0, 26.0))).clicked() {
                    ok = true;
                }
                if theme::button(ui, "Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if ok {
            if let Some(p) = self.new_catalog.take().and_then(|d| d.path) {
                self.pw_dlg = Some(PasswordDlg::new(PwMode::New(p)));
            }
        } else if !open || cancel {
            self.new_catalog = None;
        }
    }

    fn ui_about(&mut self, ctx: &egui::Context) {
        egui::Window::new("About").open(&mut self.show_about).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                theme::logo(ui, 28.0);
                ui.label(format!("Clean-room Rust clone, version {}", env!("CARGO_PKG_VERSION")));
            });
        });
    }

    fn ui_shortcuts(&mut self, ctx: &egui::Context) {
        const ROWS: &[(&str, &str)] = &[
            ("New catalog", "Ctrl+N"),
            ("Open catalog", "Ctrl+O"),
            ("Save catalog", "Ctrl+S"),
            ("New actor", "Ctrl+Q"),
            ("Add video", "Ctrl+Shift+A"),
            ("Next video", "Ctrl+PgDn"),
            ("Previous video", "Ctrl+PgUp"),
            ("Quick search (Video Catalog)", "Ctrl+F"),
            ("Play / pause", "Space"),
            ("Back 10 s", "Left or A"),
            ("Forward 10 s", "Right or D"),
            ("Fullscreen", "F or Alt+Enter"),
            ("Exit fullscreen", "Esc"),
            ("Moment start / end", "I / O"),
            ("Cancel the moment being marked", "Esc"),
            ("Previous / next moment", "[ / ]"),
            ("Moment type in the New Moment window", "1 - 9"),
            ("Delete selected scenes", "Delete"),
            ("Confirm text entry", "Enter"),
            ("Close quick search", "Esc"),
        ];
        egui::Window::new("Keyboard shortcuts").open(&mut self.show_shortcuts).collapsible(false).resizable(false).show(ctx, |ui| {
            egui::Grid::new("shortcuts").striped(true).spacing([24.0, 4.0]).show(ui, |ui| {
                for (action, key) in ROWS {
                    ui.label(*action);
                    ui.label(RichText::new(*key).strong());
                    ui.end_row();
                }
            });
        });
    }

    fn ui_menu(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::menu::bar(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.add(egui::Button::new("New...").shortcut_text("Ctrl+N")).on_hover_text("Create a new catalog.").clicked() {
                    self.new_catalog = Some(NewCatalogDlg { path: None });
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Open...").shortcut_text("Ctrl+O")).on_hover_text("Open an existing catalog.").clicked() {
                    ui.close_menu();
                    self.open_catalog_dialog();
                }
                let has_db = self.db.is_some();
                if ui.add_enabled(has_db, egui::Button::new("Save").shortcut_text("Ctrl+S")).on_hover_text("Save the encrypted catalog file.").clicked() {
                    let r = self.save_catalog();
                    self.ok(r);
                    ui.close_menu();
                }
                // TEMPORARY (debugging): plain SQLite copy of the catalog.
                if ui
                    .add_enabled(has_db, egui::Button::new("Export Unencrypted Copy..."))
                    .on_hover_text("Save the catalog as a plain SQLite file (NOT encrypted) to inspect it")
                    .clicked()
                {
                    ui.close_menu();
                    let name = self.catalog.as_ref().and_then(|(p, _)| p.file_stem()).map(|s| s.to_string_lossy().to_string());
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("SQLite database", &["sqlite", "db"])
                        .set_file_name(format!("{}_plain.sqlite", name.unwrap_or_else(|| "catalog".into())))
                        .save_file()
                    {
                        let r = self.export_plain(&p);
                        self.ok(r);
                    }
                }
                if ui.add_enabled(has_db, egui::Button::new("Change Password...")).clicked() {
                    self.pw_dlg = Some(PasswordDlg::new(PwMode::Change));
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(has_db, egui::Button::new("Add Actor...").shortcut_text("Ctrl+Q")).clicked() {
                    acts.push(Act::NewActor);
                    ui.close_menu();
                }
                if ui.add_enabled(has_db, egui::Button::new("Add Video...").shortcut_text("Ctrl+Shift+A")).clicked() {
                    acts.push(Act::AddVideoDialog);
                    ui.close_menu();
                }
                if ui.add_enabled(has_db, egui::Button::new("Genres...")).on_hover_text("Create, rename and delete genres").clicked() {
                    self.genres_dlg = Some(GenresDlg::default());
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_db, egui::Button::new("Moment Types..."))
                    .on_hover_text("Create and edit the kinds of moments marked on videos")
                    .clicked()
                {
                    self.moment_types_dlg = Some(MomentTypesDlg::default());
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_db, egui::Button::new("Find Duplicates and Missing Files..."))
                    .on_hover_text("Check that every cataloged video still exists on disk and look for copies")
                    .clicked()
                {
                    acts.push(Act::CheckCatalog);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_db, egui::Button::new("Export Video List..."))
                    .on_hover_text("Save the list of all videos to an Excel, CSV or JSON file")
                    .clicked()
                {
                    self.export_dlg = Some(ExportDlg { format: export::Format::Xlsx, fields: export::Field::ALL.into_iter().collect() });
                    ui.close_menu();
                }
                ui.menu_button("Recent Catalogs", |ui| {
                    for p in self.recent.clone() {
                        if ui.button(p.display().to_string()).clicked() {
                            ui.close_menu();
                            self.open_catalog(&p);
                        }
                    }
                });
                ui.separator();
                if ui.button("Exit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Window", |ui| {
                for (t, n) in Tab::ALL {
                    if ui.button(n).clicked() {
                        self.tab = t;
                        ui.close_menu();
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.show_player, "Video Player");
                ui.checkbox(&mut self.show_moment_plates, "Show moments on video")
                    .on_hover_text("Name and comment of the playing moment in the corner of the video");
                if ui
                    .checkbox(&mut self.external_player, "Play in external player")
                    .on_hover_text("Play videos in the system default video player")
                    .changed()
                {
                    save_settings(self.external_player);
                }
                for (s, n) in Side::ALL {
                    if ui.button(n).clicked() {
                        self.side = Some(s);
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.button("Reset Current Layout").on_hover_text("Reset window layout to the default.").clicked() {
                    self.tab = Tab::Catalog;
                    self.side = Some(Side::Details);
                    self.show_player = true;
                    self.zoom = 1.0;
                    ui.close_menu();
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard shortcuts").clicked() {
                    self.show_shortcuts = true;
                    ui.close_menu();
                }
                if ui.button("About").clicked() {
                    self.show_about = true;
                    ui.close_menu();
                }
            });
        });
    }

    fn ui_status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            magnifier(ui);
            ui.label(RichText::new(format!("{:.2}", self.zoom)).size(10.0));
            ui.spacing_mut().slider_width = 128.0;
            ui.add(egui::Slider::new(&mut self.zoom, 0.25..=3.0).show_value(false))
                .on_hover_text("Set dynamic scale of video thumbnails");
            ui.checkbox(&mut self.show_time, "Show Time").on_hover_text("Show video thumbnail times");
            if let Some(port) = self.mcp_server.as_ref().map(|s| s.port) {
                ui.label(RichText::new(format!("MCP :{port}")).color(TEXT_GRAY).size(10.0))
                    .on_hover_text("MCP server (HTTP) is running on 127.0.0.1");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (n, bytes) = self.totals;
                ui.label(RichText::new(format!("{n} videos, {:.2} GB", bytes as f64 / 1e9)).color(TEXT))
                    .on_hover_text("Number of videos and total size of their files in the catalog");
                ui.separator();
                if let Some(job) = &self.job {
                    ui.add(egui::ProgressBar::new(job.file_progress).desired_width(200.0).fill(LIME.gamma_multiply(0.8)));
                    ui.label("Indexing video:");
                } else {
                    ui.add(egui::Label::new(RichText::new(&self.status).color(TEXT_GRAY)).truncate());
                }
            });
        });
    }

    /// Start page = catalog chooser: shown on every start-up until a catalog is unlocked.
    fn ui_start_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(Color32::from_gray(0x72))).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                egui::Frame::none().fill(Color32::BLACK).inner_margin(egui::Margin::symmetric(40.0, 20.0)).rounding(6.0).show(ui, |ui| {
                    theme::logo(ui, 52.0);
                });
                ui.add_space(20.0);
                ui.label(RichText::new("Select a video catalog").font(theme::bold(20.0)).color(Color32::WHITE));
                ui.add_space(4.0);
                ui.label(RichText::new("Catalogs are always stored encrypted with a password.").size(13.0));
                ui.add_space(12.0);
                let mut open = None;
                let mut remove = None;
                egui::Frame::none().fill(PANEL).inner_margin(8.0).rounding(4.0).show(ui, |ui| {
                    ui.set_width(560.0);
                    if self.recent.is_empty() {
                        ui.label(RichText::new("No recent catalogs").color(TEXT_GRAY));
                    }
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for (i, p) in self.recent.iter().enumerate() {
                            let exists = p.exists();
                            let text = RichText::new(p.display().to_string()).color(if exists { TEXT } else { TEXT_GRAY });
                            let r = ui.add_sized([ui.available_width(), 22.0], egui::SelectableLabel::new(self.start_sel == i, text));
                            let r = if exists { r } else { r.on_hover_text("File not found") };
                            if r.clicked() {
                                self.start_sel = i;
                            }
                            if r.double_clicked() && exists {
                                open = Some(p.clone());
                            }
                            r.context_menu(|ui| {
                                if ui.button("Remove from list").on_hover_text("Forget this catalog; the file is not deleted").clicked() {
                                    remove = Some(i);
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let sel = self.recent.get(self.start_sel).filter(|p| p.exists()).cloned();
                        if ui.add_enabled(sel.is_some(), egui::Button::new("Open").min_size(Vec2::new(90.0, 26.0))).clicked()
                            || (sel.is_some() && self.pw_dlg.is_none() && ui.input(|i| i.key_pressed(Key::Enter)))
                        {
                            open = sel;
                        }
                        if theme::button(ui, "Browse...").on_hover_text("Open another catalog file").clicked() {
                            self.open_catalog_dialog();
                        }
                        if theme::button(ui, "New...").on_hover_text("Create a new catalog").clicked() {
                            self.new_catalog = Some(NewCatalogDlg { path: None });
                        }
                        let has = self.start_sel < self.recent.len();
                        if ui
                            .add_enabled(has, egui::Button::new("Remove").min_size(Vec2::new(90.0, 26.0)))
                            .on_hover_text("Remove the selected catalog from the list; the file is not deleted")
                            .clicked()
                        {
                            remove = Some(self.start_sel);
                        }
                    });
                });
                if let Some(i) = remove {
                    self.recent.remove(i);
                    save_recent(&self.recent);
                    self.start_sel = self.start_sel.min(self.recent.len().saturating_sub(1));
                }
                if let Some(p) = open {
                    self.open_catalog(&p);
                }
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

impl App {
    /// One UI frame (everything `update` does; tests drive it without an eframe window).
    fn frame(&mut self, ctx: &egui::Context) {
        self.poll_job();
        self.poll_mcp();
        if ctx.input(|i| i.viewport().close_requested()) {
            if let Err(e) = self.save_catalog() {
                // Keep the window once so the error is seen; a second close quits anyway.
                if !self.close_failed {
                    self.close_failed = true;
                    self.status = format!("Error: catalog not saved: {e}. Close again to quit without saving.");
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        }
        if self.db.is_some() && self.last_save.elapsed() >= AUTOSAVE {
            if self.db().conn.total_changes() != self.saved_changes {
                let r = self.save_catalog();
                self.ok(r);
            }
            self.last_save = Instant::now();
        }
        ctx.request_repaint_after(AUTOSAVE);
        let mut acts = Vec::new();
        self.sync_moments();
        self.shortcuts(ctx, &mut acts);
        if self.fullscreen && self.player.is_some() {
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(Color32::BLACK))
                .show(ctx, |ui| self.ui_player(ui, &mut acts));
            self.ui_moment_types_dialog(ctx, &mut acts);
            self.ui_moment_popup(ctx, &mut acts);
            self.apply(acts);
            return;
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if self.actor_dlg.is_some() {
            // Ctrl+V with an image in the clipboard yields no Paste event, only the V key release.
            let paste = ctx.input(|i| {
                i.modifiers.command && i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::V, pressed: false, .. }))
            });
            if paste {
                acts.push(Act::PastePortrait(false));
            }
            let is_image = |p: &PathBuf| p.extension().is_some_and(|e| ["jpg", "jpeg", "png"].contains(&e.to_ascii_lowercase().to_str().unwrap_or("")));
            if let Some(p) = dropped.into_iter().find(is_image) {
                acts.push(Act::DropPortrait(p));
            }
        } else if !dropped.is_empty() && self.db.is_some() {
            self.add_paths(dropped);
            self.tab = Tab::Add;
        }

        let bar = egui::Frame::none().fill(WINDOW).inner_margin(egui::Margin::symmetric(6.0, 3.0));
        egui::TopBottomPanel::top("menu").frame(bar).show(ctx, |ui| self.ui_menu(ui, &mut acts));
        egui::TopBottomPanel::bottom("status").frame(bar).show(ctx, |ui| self.ui_status(ui));

        if self.db.is_none() {
            self.ui_start_page(ctx);
        } else {
            egui::SidePanel::right("side_tabs")
                .exact_width(24.0)
                .resizable(false)
                .frame(egui::Frame::none().fill(WINDOW))
                .show(ctx, |ui| {
                    theme::side_tabs(ui, &mut self.side, &Side::ALL)
                });
            if let Some(side) = self.side {
                egui::SidePanel::right("side_pane")
                    .default_width(330.0)
                    .min_width(220.0)
                    .max_width((ctx.available_rect().width() - MIN_CENTER - 240.0).max(220.0))
                    .resizable(true)
                    .frame(egui::Frame::none().fill(PANEL))
                    .show(ctx, |ui| {
                        let name = Side::ALL.iter().find(|(s, _)| *s == side).map_or("", |(_, n)| n);
                        theme::pane_title(ui, name);
                        egui::Frame::none().inner_margin(6.0).show(ui, |ui| {
                            confined(ui, |ui| match side {
                                Side::Details => self.ui_details(ui, &mut acts),
                                Side::Keywording => self.ui_keywording(ui, &mut acts),
                                Side::Actions => self.ui_actions(ui, &mut acts),
                                Side::Cast => self.ui_cast(ui, &mut acts),
                                Side::Moments => self.ui_moments_side(ui, &mut acts),
                            })
                        });
                    });
            }
            if self.show_player {
                egui::TopBottomPanel::bottom("player")
                    .resizable(true)
                    .default_height(300.0)
                    .min_height(150.0)
                    .max_height((ctx.available_rect().height() - MIN_CENTER).max(150.0))
                    .frame(egui::Frame::none().fill(PLAYER_BG))
                    .show(ctx, |ui| self.ui_player(ui, &mut acts));
            }
            egui::SidePanel::left("left")
                .resizable(true)
                .default_width(400.0)
                .min_width(240.0)
                .max_width((ctx.available_rect().width() - MIN_CENTER).max(240.0))
                .frame(egui::Frame::none().fill(PANEL))
                .show(ctx, |ui| {
                    egui::TopBottomPanel::bottom("left_tabs").frame(egui::Frame::none()).exact_height(24.0).show_inside(ui, |ui| {
                        theme::bottom_tabs(ui, &mut self.tab, &Tab::ALL);
                    });
                    let name = Tab::ALL.iter().find(|(t, _)| *t == self.tab).map_or("", |(_, n)| n);
                    theme::pane_title(ui, name);
                    egui::Frame::none().inner_margin(4.0).show(ui, |ui| {
                        confined(ui, |ui| match self.tab {
                            Tab::Catalog => self.ui_catalog(ui, &mut acts),
                            Tab::Add => self.ui_add(ui, &mut acts),
                            Tab::Actors => self.ui_actors(ui, &mut acts),
                            Tab::Moments => self.ui_moments_tab(ui, &mut acts),
                        })
                    });
                });
            egui::CentralPanel::default().frame(egui::Frame::none().fill(PANEL)).show(ctx, |ui| self.ui_scenes(ui, &mut acts));
            self.ui_filter_window(ctx, &mut acts);
            self.ui_actor_dialog(ctx, &mut acts);
            self.ui_genres_dialog(ctx, &mut acts);
            self.ui_export_dialog(ctx, &mut acts);
            self.ui_moment_types_dialog(ctx, &mut acts);
            self.ui_moment_popup(ctx, &mut acts);
            self.ui_check_dialog(ctx, &mut acts);
            self.ui_remove_dialog(ctx, &mut acts);
            self.ui_quick_search(ctx, &mut acts);
        }
        self.ui_new_catalog_dialog(ctx);
        self.ui_password_dialog(ctx);
        self.ui_about(ctx);
        self.ui_shortcuts(ctx);
        self.apply(acts);
    }
}

/// Space kept for the Video Scenes area when panes are resized (AvalonDock never lets a pane cover another).
const MIN_CENTER: f32 = 200.0;

/// Runs `add` in a child ui limited to the space left in `ui`. egui panels widen to fit their content, so a
/// slightly too wide row made a pane grow by itself every frame; here wider content is clipped instead and
/// only the user resizes panes.
fn confined<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let r = add(&mut child);
    ui.advance_cursor_after_rect(rect);
    r
}

// ---------- drawn widgets ----------

#[derive(Clone, Copy)]
enum Icon {
    Rewind,
    Play,
    Pause,
    Stop,
    Forward,
    Camera,
    Fullscreen,
    Funnel,
    Search,
    Folder,
    File,
    External,
}

/// Round (transport) or rounded-square (camera, fullscreen, filter) button with a painted glyph.
fn icon_button(ui: &mut Ui, icon: Icon, d: f32, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(d), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let c = rect.center();
    let fill = if enabled && resp.is_pointer_button_down_on() {
        Color32::from_gray(0x2a)
    } else if enabled && resp.hovered() {
        Color32::from_gray(0x5a)
    } else {
        Color32::from_gray(0x3c)
    };
    let edge = Stroke::new(1.5, Color32::from_gray(0x1e));
    match icon {
        Icon::Rewind | Icon::Play | Icon::Pause | Icon::Stop | Icon::Forward => {
            p.circle_filled(c, d / 2.0 - 1.0, fill);
            p.circle_stroke(c, d / 2.0 - 1.0, edge);
            p.circle_stroke(c, d / 2.0 - 3.0, Stroke::new(1.0, Color32::from_gray(0x5a)));
        }
        _ => {
            p.rect_filled(rect.shrink(1.0), 5.0, fill);
            p.rect_stroke(rect.shrink(1.0), 5.0, edge);
        }
    }
    let col = if enabled { Color32::from_gray(0xd8) } else { Color32::from_gray(0x70) };
    paint_glyph(p, c, d * 0.16, icon, col);
    resp
}

fn paint_glyph(p: &egui::Painter, c: Pos2, s: f32, icon: Icon, col: Color32) {
    let tri = |pts: [Pos2; 3]| p.add(egui::Shape::convex_polygon(pts.to_vec(), col, Stroke::NONE));
    match icon {
        Icon::Play => {
            tri([c + Vec2::new(-s * 0.9, -s * 1.3), c + Vec2::new(-s * 0.9, s * 1.3), c + Vec2::new(s * 1.4, 0.0)]);
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_center_size(c - Vec2::new(s * 0.6, 0.0), Vec2::new(s * 0.7, s * 2.4)), 1.0, col);
            p.rect_filled(Rect::from_center_size(c + Vec2::new(s * 0.6, 0.0), Vec2::new(s * 0.7, s * 2.4)), 1.0, col);
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(s * 2.0)), 1.0, col);
        }
        Icon::Rewind | Icon::Forward => {
            let dir = if matches!(icon, Icon::Forward) { 1.0 } else { -1.0 };
            for off in [-0.6, 0.6] {
                let o = c + Vec2::new(off * s, 0.0);
                tri([o + Vec2::new(-dir * s * 0.6, -s), o + Vec2::new(-dir * s * 0.6, s), o + Vec2::new(dir * s * 0.6, 0.0)]);
            }
        }
        Icon::Search => {
            p.circle_stroke(c - Vec2::new(s * 0.3, s * 0.3), s * 1.1, Stroke::new(1.5, col));
            p.line_segment([c + Vec2::new(s * 0.5, s * 0.5), c + Vec2::new(s * 1.4, s * 1.4)], Stroke::new(2.0, col));
        }
        Icon::Camera => {
            let body = Rect::from_center_size(c + Vec2::new(0.0, s * 0.2), Vec2::new(s * 3.2, s * 2.2));
            p.rect_filled(body, 2.0, col);
            p.rect_filled(Rect::from_center_size(c + Vec2::new(-s * 0.6, -s * 1.1), Vec2::new(s * 1.0, s * 0.6)), 1.0, col);
            p.circle_filled(body.center(), s * 0.75, Color32::from_gray(0x3c));
            p.circle_stroke(body.center(), s * 0.75, Stroke::new(1.0, col));
        }
        Icon::Fullscreen => {
            let r = Rect::from_center_size(c, Vec2::splat(s * 3.0));
            let k = s;
            let st = Stroke::new(2.0, col);
            for (corner, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
                p.line_segment([corner, corner + Vec2::new(dx * k, 0.0)], st);
                p.line_segment([corner, corner + Vec2::new(0.0, dy * k)], st);
            }
        }
        Icon::External => {
            // Window with an arrow leaving it through the top-right corner.
            let st = Stroke::new(2.0, col);
            let r = Rect::from_center_size(c + Vec2::new(-s * 0.3, s * 0.3), Vec2::splat(s * 2.6));
            p.line_segment([r.right_top() - Vec2::new(s * 1.0, 0.0), r.left_top()], st);
            p.line_segment([r.left_top(), r.left_bottom()], st);
            p.line_segment([r.left_bottom(), r.right_bottom()], st);
            p.line_segment([r.right_bottom(), r.right_top() + Vec2::new(0.0, s * 1.0)], st);
            let tip = c + Vec2::new(s * 1.6, -s * 1.6);
            p.line_segment([c, tip], st);
            p.line_segment([tip, tip - Vec2::new(s * 1.1, 0.0)], st);
            p.line_segment([tip, tip + Vec2::new(0.0, s * 1.1)], st);
        }
        Icon::Funnel => {
            let pts = vec![
                c + Vec2::new(-s * 2.2, -s * 1.8),
                c + Vec2::new(s * 2.2, -s * 1.8),
                c + Vec2::new(s * 0.5, 0.0),
                c + Vec2::new(s * 0.5, s * 2.0),
                c + Vec2::new(-s * 0.5, s * 1.4),
                c + Vec2::new(-s * 0.5, 0.0),
            ];
            p.add(egui::Shape::closed_line(pts, Stroke::new(1.5, col)));
        }
        Icon::Folder => {
            let body = Rect::from_center_size(c + Vec2::new(0.0, s * 0.3), Vec2::new(s * 4.0, s * 2.6));
            p.rect_filled(Rect::from_min_size(body.left_top() - Vec2::new(0.0, s * 0.6), Vec2::new(s * 1.6, s * 0.8)), 1.0, Color32::from_rgb(0x8f, 0xb8, 0xe0));
            p.rect_filled(body, 2.0, Color32::from_rgb(0x8f, 0xb8, 0xe0));
        }
        Icon::File => {
            let body = Rect::from_center_size(c, Vec2::new(s * 2.4, s * 3.2));
            p.rect_filled(body, 1.0, Color32::from_gray(0xf0));
            for i in 0..3 {
                let y = body.top() + s * (0.8 + i as f32 * 0.7);
                p.line_segment([Pos2::new(body.left() + s * 0.4, y), Pos2::new(body.right() - s * 0.4, y)], Stroke::new(1.0, Color32::from_gray(0x80)));
            }
        }
    }
}

/// Large icon + caption button of the Add Videos pane ("Folder", "File").
fn big_button(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(96.0, 32.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 3.0, Color32::from_gray(0x5a));
    }
    let ir = Rect::from_min_size(rect.left_top(), Vec2::splat(rect.height()));
    paint_glyph(p, ir.center(), rect.height() * 0.16, icon, TEXT);
    p.text(Pos2::new(ir.right() + 6.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(17.0), TEXT);
    resp
}

/// Green progress slider of the Video Player. Returns the pointer position as seconds.
fn seek_bar(ui: &mut Ui, width: f32, pos: f64, len: f64) -> (Response, f64) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click_and_drag());
    let p = ui.painter();
    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width() - 16.0, 14.0));
    p.rect_filled(track, 7.0, Color32::from_gray(0x1c));
    p.rect_stroke(track, 7.0, Stroke::new(1.0, Color32::from_gray(0x5a)));
    let frac = if len > 0.0 { (pos / len).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let x = track.left() + track.width() * frac;
    if frac > 0.0 {
        p.rect_filled(Rect::from_min_max(track.min, Pos2::new(x, track.bottom())).shrink(2.0), 5.0, Color32::from_rgb(0x8e, 0xd6, 0x1a));
    }
    let k = Pos2::new(x, track.center().y);
    p.circle_filled(k, 9.0, Color32::from_gray(0xf0));
    p.circle_stroke(k, 9.0, Stroke::new(1.0, Color32::from_gray(0x60)));
    p.circle_filled(k, 3.5, Color32::from_gray(0x9a));
    let mut new = pos;
    if let Some(pp) = resp.interact_pointer_pos() {
        new = (((pp.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64) * len;
    }
    (resp, new)
}

fn speaker(ui: &mut Ui, muted: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 16.0), Sense::click());
    let p = ui.painter();
    let col = if resp.hovered() { Color32::WHITE } else { Color32::from_gray(0x90) };
    let c = rect.center();
    p.rect_filled(Rect::from_center_size(c - Vec2::new(5.0, 0.0), Vec2::new(4.0, 6.0)), 0.0, col);
    p.add(egui::Shape::convex_polygon(
        vec![c + Vec2::new(-3.0, -3.0), c + Vec2::new(2.0, -7.0), c + Vec2::new(2.0, 7.0), c + Vec2::new(-3.0, 3.0)],
        col,
        Stroke::NONE,
    ));
    if muted {
        p.line_segment([c + Vec2::new(4.0, -4.0), c + Vec2::new(10.0, 4.0)], Stroke::new(1.5, Color32::from_rgb(0xe0, 0x50, 0x50)));
    } else {
        p.line_segment([c + Vec2::new(5.0, -3.0), c + Vec2::new(5.0, 3.0)], Stroke::new(1.0, col));
        p.line_segment([c + Vec2::new(8.0, -5.0), c + Vec2::new(8.0, 5.0)], Stroke::new(1.0, col));
    }
    resp
}

fn magnifier(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let c = rect.center() - Vec2::splat(2.0);
    ui.painter().circle_stroke(c, 4.5, Stroke::new(1.5, TEXT));
    ui.painter().line_segment([c + Vec2::splat(3.2), c + Vec2::splat(7.5)], Stroke::new(2.0, TEXT));
}

// ---------- helpers ----------

/// Right-click menu of a video in the catalog (list row or tile).
/// Click, double click and context menu of a catalog row / tile; `multi` = current selection.
fn catalog_click(resp: &Response, id: i64, multi: &[i64], mods: Modifiers, acts: &mut Vec<Act>) {
    if resp.clicked() {
        acts.push(Act::SelectClick(id, mods.command, mods.shift));
    }
    if resp.double_clicked() {
        acts.push(Act::Play(id, 0.0));
    }
    // Right click outside the selection selects only that video.
    let inside = multi.contains(&id);
    if resp.secondary_clicked() && !inside {
        acts.push(Act::SelectClick(id, false, false));
    }
    let ids = if inside { multi.to_vec() } else { vec![id] };
    resp.context_menu(|ui| video_menu(ui, id, &ids, acts));
}

/// `ids` = videos the menu acts on (the selection, `id` among them).
fn video_menu(ui: &mut Ui, id: i64, ids: &[i64], acts: &mut Vec<Act>) {
    let label = if ids.len() > 1 { format!("Remove ({})", ids.len()) } else { "Remove".into() };
    if ui.button(label).on_hover_text("Remove video from catalog").clicked() {
        acts.push(Act::RemoveVideos(ids.to_vec()));
        ui.close_menu();
    }
    ui.menu_button("File", |ui| {
        if ui.button("Play").on_hover_text("Play video in external program").clicked() {
            acts.push(Act::OpenDefault(id, 0.0));
            ui.close_menu();
        }
        if ui.button("Open Folder").on_hover_text("Open video folder").clicked() {
            acts.push(Act::ShowInFolder(id));
            ui.close_menu();
        }
    });
}

/// `s` cut to `max` characters with an ellipsis.
fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// Actor portrait tile (Actors pane, Cast): photo or a man / woman placeholder, number of videos in a balloon.
fn actor_tile(ui: &mut Ui, size: Vec2, tex: Option<&TextureHandle>, a: &Actor, selected: bool) -> Response {
    let placeholder = match a.gender {
        Gender::Male => theme::Silhouette::Man,
        Gender::Female => theme::Silhouette::Woman,
        Gender::NotSet => theme::Silhouette::Neutral,
    };
    let lines = [a.first.clone(), a.last.clone()];
    theme::tile(ui, size, tex, &lines, None, selected, Some(placeholder), Some(&a.videos.to_string()))
}

fn actor_tooltip(a: &Actor) -> String {
    let n = format!("{} video(s) in the catalog", a.videos);
    if a.bio.is_empty() {
        n
    } else {
        format!("{n}\n\n{}", a.bio)
    }
}

fn genre_combo(ui: &mut Ui, id: &str, genres: &[Tag], value: &mut Option<i64>) -> bool {
    let items: Vec<_> = genres.iter().map(|g| (Some(g.id), g.name.as_str())).collect();
    theme::search_combo(ui, id, 140.0, value, &items, "Not set").changed()
}

fn decode_tex(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR))
}

fn cached_tex(
    cache: &mut HashMap<i64, Option<TextureHandle>>,
    ctx: &egui::Context,
    key: i64,
    prefix: &str,
    load: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<TextureHandle> {
    cache
        .entry(key)
        .or_insert_with(|| load().and_then(|b| decode_tex(ctx, &format!("{prefix}{key}"), &b)))
        .clone()
}

fn rating_widget(ui: &mut Ui, r: &mut i64) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for i in 1..=5 {
            let star = if i <= *r { "★" } else { "☆" };
            if ui.add(egui::Button::new(RichText::new(star).size(18.0).color(Color32::GOLD)).frame(false)).clicked() {
                *r = if *r == i { 0 } else { i };
                changed = true;
            }
        }
    });
    changed
}

fn toggle(v: &mut Vec<i64>, id: i64) {
    if let Some(i) = v.iter().position(|x| *x == id) {
        v.remove(i);
    } else {
        v.push(id);
    }
}

fn stars(r: i64) -> String {
    (1..=5).map(|i| if i <= r { '★' } else { '☆' }).collect()
}

/// Actor portrait as stored in the catalog: fits 320x400, JPEG.
pub fn portrait_jpeg(img: image::DynamicImage) -> Result<Vec<u8>> {
    let img = img.thumbnail(320, 400).to_rgb8();
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut buf, image::ImageFormat::Jpeg)?;
    Ok(buf.into_inner())
}

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn human_size(b: i64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

/// Opens a file or URL with the system's default application.
fn open_default(path: &str) {
    #[cfg(windows)]
    let program = "explorer";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let program = "xdg-open";
    let _ = std::process::Command::new(program).arg(path).spawn();
}

/// Opens a video in the system default player, from `t` seconds when the player is a known one.
#[cfg_attr(test, allow(dead_code))]
fn open_external(path: &str, t: f64) {
    #[cfg(windows)]
    if t > 0.0 {
        let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        if let Some((exe, args)) = default_player_exe(&ext).and_then(|exe| external_args(&exe, path, t).map(|a| (exe, a))) {
            if std::process::Command::new(exe).args(args).spawn().is_ok() {
                return;
            }
        }
    }
    #[cfg(not(windows))]
    let _ = t;
    open_default(path);
}

/// Command-line arguments that start `exe` (a known player) at `t` seconds; `None` for other programs.
fn external_args(exe: &Path, path: &str, t: f64) -> Option<Vec<String>> {
    let stem = exe.file_stem()?.to_string_lossy().to_lowercase();
    let secs = format!("{t:.3}");
    let args = match stem.as_str() {
        "vlc" => vec![format!("--start-time={secs}"), path.into()],
        "mpv" => vec![format!("--start={secs}"), path.into()],
        "mpc-hc" | "mpc-hc64" | "mpc-be" | "mpc-be64" => vec![path.into(), "/start".into(), format!("{}", (t * 1000.0).round() as i64)],
        "potplayer" | "potplayer64" | "potplayermini" | "potplayermini64" => {
            let s = t.max(0.0) as i64;
            vec![path.into(), format!("/seek={:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)]
        }
        _ => return None,
    };
    Some(args)
}

/// Program that opens `.ext` files (the user's default video player).
#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
fn default_player_exe(ext: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "shlwapi")]
    extern "system" {
        fn AssocQueryStringW(flags: u32, s: u32, assoc: *const u16, extra: *const u16, out: *mut u16, out_len: *mut u32) -> i32;
    }
    const ASSOCSTR_EXECUTABLE: u32 = 2;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (assoc, verb) = (wide(&format!(".{ext}")), wide("open"));
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: null-terminated inputs, `buf` holds `len` u16s.
    let hr = unsafe { AssocQueryStringW(0, ASSOCSTR_EXECUTABLE, assoc.as_ptr(), verb.as_ptr(), buf.as_mut_ptr(), &mut len) };
    if hr != 0 || len == 0 {
        return None;
    }
    buf.truncate(len as usize - 1);
    let exe = PathBuf::from(std::ffi::OsString::from_wide(&buf));
    exe.is_file().then_some(exe)
}

/// Opens the file manager with the file selected (Linux: just its folder).
fn show_in_folder(path: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    if let Some(dir) = Path::new(path).parent() {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

/// Recent catalogs, most recent first (first line = catalog opened on start-up).
fn config_file() -> Option<PathBuf> {
    if cfg!(test) {
        // Tests never touch the user's recent-catalog list; one file per test thread.
        let dir = format!("fvc_test_config_{}_{:?}", std::process::id(), std::thread::current().id());
        return Some(std::env::temp_dir().join(dir).join("last_catalog.txt"));
    }
    config_dir().map(|d| d.join("MineVerseStudio").join("last_catalog.txt"))
}

/// Per-user settings folder: %APPDATA%, ~/Library/Application Support, $XDG_CONFIG_HOME or ~/.config.
fn config_dir() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".config")))
    }
}

fn load_recent() -> Vec<PathBuf> {
    config_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect())
        .unwrap_or_default()
}

fn save_recent(list: &[PathBuf]) {
    if let Some(f) = config_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let text: Vec<String> = list.iter().map(|p| p.to_string_lossy().to_string()).collect();
        let _ = std::fs::write(f, text.join("\n"));
    }
}

/// `settings.json` next to the recent-catalog list.
fn settings_file() -> Option<PathBuf> {
    config_file().map(|f| f.with_file_name("settings.json"))
}

/// Window > Play in external player; off when the file is missing or unreadable.
fn load_settings() -> bool {
    settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["external_player"].as_bool())
        .unwrap_or(false)
}

fn save_settings(external_player: bool) {
    if let Some(f) = settings_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, serde_json::json!({ "external_player": external_player }).to_string());
    }
}

mod mcp_backend;
mod moments;
#[cfg(test)]
mod ui_tests;

use moments::{MomentList, MomentPopup, MomentTypesDlg};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_player_start_args() {
        let a = |exe: &str| external_args(Path::new(exe), "c:/v/a b.mp4", 3725.5);
        assert_eq!(a(r"C:\Program Files\VideoLAN\VLC\vlc.exe").unwrap(), ["--start-time=3725.500", "c:/v/a b.mp4"]);
        assert_eq!(a("mpv.exe").unwrap(), ["--start=3725.500", "c:/v/a b.mp4"]);
        assert_eq!(a("mpc-hc64.exe").unwrap(), ["c:/v/a b.mp4", "/start", "3725500"]);
        assert_eq!(a("MPC-BE.exe").unwrap(), ["c:/v/a b.mp4", "/start", "3725500"]);
        assert_eq!(a("PotPlayerMini64.exe").unwrap(), ["c:/v/a b.mp4", "/seek=01:02:05"]);
        assert_eq!(a("Microsoft.Media.Player.exe"), None);
        assert_eq!(a(""), None);
    }

    #[test]
    fn settings_round_trip() {
        assert!(!load_settings());
        save_settings(true);
        assert!(load_settings());
        std::fs::write(settings_file().unwrap(), "not json").unwrap();
        assert!(!load_settings());
    }

    #[test]
    fn time_fmt() {
        assert_eq!(fmt_time(3725.0), "01:02:05");
        assert_eq!(fmt_time(-1.0), "00:00:00");
    }
}
