//! Catalog storage. Schema mirrors the original MineVerse Studio tables
//! (VideoFile, Thumbnail, Tags, TaggedVideos, TaggedThumbnails, Actor, Cast, Genre, Settings,
//! CompanionImage, ActorCompanionImage, CoverImages, Archive, ArchivedVideo).

use anyhow::Result;
use rusqlite::{ffi, params, params_from_iter, types::Value, Connection, DatabaseName, OptionalExtension};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS Settings (Key varchar(128) primary key, Value varchar(1024));
CREATE TABLE IF NOT EXISTS VideoFile(ID integer primary key autoincrement , VideoID integer, FilePath varchar (1024) unique, ServerPath varchar (1024) unique, LengthSeconds real , Title varchar (150) , Description varchar (500), IndexTime datetime, Rating integer, Genre integer, Link varchar (128), Image blob, SHA256 varchar (256), FileSize integer, Encrypted varchar (1024), IV varchar (16) );
CREATE TABLE IF NOT EXISTS Genre (ID integer primary key autoincrement , Title varchar (128) unique );
CREATE TABLE IF NOT EXISTS Thumbnail (ID integer primary key autoincrement, VideoFileID integer , Image blob , Width integer, Height integer, FrameTimeMS real, FrameNo integer, UNIQUE(VideoFileID,FrameNo) ON CONFLICT REPLACE  );
CREATE INDEX IF NOT EXISTS 'thumbnail_videofileid_idx' on 'Thumbnail' ('VideoFileID' ASC);
CREATE TABLE IF NOT EXISTS CompanionImage(ID integer primary key autoincrement, VideoFileID integer, Path varchar (256), ServerPath varchar (256), SHA256 varchar (1024), UNIQUE(VideoFileID, Path, ServerPath) ON CONFLICT REPLACE  );
CREATE TABLE IF NOT EXISTS ActorCompanionImage(ID integer primary key autoincrement, ActorID integer, Path varchar (256), ServerPath varchar (1024), UNIQUE(ActorID, Path, ServerPath) ON CONFLICT REPLACE  );
CREATE TABLE IF NOT EXISTS CoverImages( VideoFileID integer primary key, FrontCoverID integer, BackCoverID integer,  UNIQUE (VideoFileID) ON CONFLICT REPLACE  );
CREATE TABLE IF NOT EXISTS Archive(ID integer primary key autoincrement, Title varchar (150), Description varchar (500), DeviceID varchar (128), DeviceRoot varchar (1024)  );
CREATE TABLE IF NOT EXISTS ArchivedVideo(ID integer primary key autoincrement, ArchiveID integer, VideoFileID integer, ArchiveTime datetime);
CREATE TABLE IF NOT EXISTS Tags (ID integer primary key autoincrement, Name varchar(128) unique);
CREATE TABLE IF NOT EXISTS TaggedVideos ( ID integer primary key autoincrement, VideoFileID integer, TagID integer, UNIQUE(VideoFileID, TagID) ON CONFLICT REPLACE );
CREATE TABLE IF NOT EXISTS TaggedThumbnails ( ID integer primary key autoincrement, ThumbnailID integer, TagID integer, UNIQUE(ThumbnailID, TagID) ON CONFLICT REPLACE );
CREATE TABLE IF NOT EXISTS Actor (ID integer primary key autoincrement, FirstName varchar(128), LastName varchar(128), Bio varchar(4096), Image blob, Link varchar(256), GUID varchar(64));
CREATE TABLE IF NOT EXISTS "Cast" (ID integer primary key, VideoFileID integer, ActorID integer, UNIQUE(VideoFileID, ActorID) ON CONFLICT REPLACE );
CREATE TABLE IF NOT EXISTS ActorTags (ID integer primary key autoincrement, Name varchar(128) unique);
CREATE TABLE IF NOT EXISTS TaggedActors ( ID integer primary key autoincrement, ActorID integer, ActorTagID integer, UNIQUE(ActorID, ActorTagID) ON CONFLICT REPLACE );
CREATE TABLE IF NOT EXISTS VideoViews (VideoFileID integer primary key, Views integer not null default 0, LastViewed datetime);
CREATE TABLE IF NOT EXISTS MomentType (ID integer primary key autoincrement, Name varchar(128) unique not null, Color integer not null, Glyph varchar(16), Icon blob, SortOrder integer not null default 0);
CREATE TABLE IF NOT EXISTS Moment (ID integer primary key autoincrement, VideoFileID integer not null, MomentTypeID integer not null, StartSeconds real not null, EndSeconds real not null, Comment varchar(1024), Image blob, Created datetime, CHECK (EndSeconds > StartSeconds));
CREATE INDEX IF NOT EXISTS MomentVideo ON Moment(VideoFileID);
"#;

pub struct Db {
    pub conn: Connection,
    /// SQLite filename / URI another thread (the indexer) opens to reach the same database.
    pub uri: String,
}

#[derive(Clone, Debug, Default)]
pub struct Video {
    pub id: i64,
    pub title: String,
    pub path: String,
    pub length: f64,
    pub description: String,
    pub rating: i64,
    pub genre: Option<i64>,
    pub link: String,
    pub index_time: String,
    pub file_size: i64,
    /// Times playback was started (clone-only `VideoViews` table; the original has no view count).
    pub views: i64,
    /// Last playback start, "" = never.
    pub last_viewed: String,
    /// Number of moments (clone-only `Moment` table).
    pub moments: i64,
    /// Frame size in pixels (clone-only `Width` / `Height` columns), 0 = unknown (indexed before they existed).
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug)]
pub struct Thumb {
    pub id: i64,
    pub time: f64,
    pub image: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Actor {
    pub id: i64,
    pub first: String,
    pub last: String,
    pub bio: String,
    pub link: String,
    /// Clone-only `Actor.Gender` column, picks the portrait placeholder.
    pub gender: Gender,
    /// Number of cataloged videos with this actor in the cast (read-only).
    pub videos: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Gender {
    #[default]
    NotSet,
    Male,
    Female,
}

impl Gender {
    fn from_db(v: Option<i64>) -> Gender {
        match v {
            Some(1) => Gender::Male,
            Some(2) => Gender::Female,
            _ => Gender::NotSet,
        }
    }

    fn to_db(self) -> i64 {
        match self {
            Gender::NotSet => 0,
            Gender::Male => 1,
            Gender::Female => 2,
        }
    }
}

impl Actor {
    pub fn name(&self) -> String {
        format!("{} {}", self.first, self.last).trim().to_string()
    }
}

#[derive(Clone, Debug)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

/// User-editable kind of moment (clone-only `MomentType` table), e.g. "Funny moment".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MomentType {
    pub id: i64,
    pub name: String,
    /// sRGB colour of the type's lanes and glyph.
    pub color: [u8; 3],
    /// Built-in icon (one emoji / symbol); an own image (`moment_type_icon`) replaces it.
    pub glyph: String,
    pub has_icon: bool,
    /// Position in lists and the 1–9 quick pick.
    pub order: i64,
}

/// Typed time interval of a video (clone-only `Moment` table); times in seconds, `end > start`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moment {
    pub id: i64,
    pub video_id: i64,
    pub type_id: i64,
    pub start: f64,
    pub end: f64,
    pub comment: String,
    pub has_image: bool,
    pub created: String,
}

/// A moment of the catalog-wide Moments list, with its video.
#[derive(Clone, Debug, PartialEq)]
pub struct MomentRow {
    pub moment: Moment,
    pub video_title: String,
    pub video_path: String,
}

/// Order of the catalog-wide Moments list.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MomentSort {
    /// Video title, then start time.
    #[default]
    Video,
    /// Type list order, then video and start.
    Type,
    Created,
    Length,
}

/// Criteria of the catalog-wide Moments list; text matches comment, video title or type name.
#[derive(Clone, Debug, Default)]
pub struct MomentQuery {
    pub text: String,
    /// Moments of any of these types; empty = all types.
    pub type_ids: Vec<i64>,
    pub sort: MomentSort,
    pub desc: bool,
}

/// Sortable columns of the Video Catalog details view.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum SortBy {
    Id,
    #[default]
    Title,
    Length,
    Path,
    Rating,
    Added,
    Size,
    Link,
    Views,
    Moments,
}

/// "AND Rating is:" comparison of the original Filter Videos dialog.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum RatingCmp {
    BelowOrEqual,
    Equal,
    #[default]
    AboveOrEqual,
}

/// Mirrors the original Filter Videos dialog: content fields are OR-ed,
/// genre / rating / keywords / cast are AND-ed with them.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub title: String,
    pub description: String,
    pub link: String,
    pub path: String,
    /// Keyword name contains this text (OR-ed with the content fields; set by Quick Search).
    pub keyword: String,
    /// Cast member first/last name contains this text (OR-ed with the content fields; set by Quick Search).
    pub actor: String,
    pub genre: Option<i64>,
    pub rating: i64,
    pub rating_cmp: RatingCmp,
    pub tag_ids: Vec<i64>,
    /// true = video must have all selected keywords, false = any of them.
    pub tags_all: bool,
    pub actor_ids: Vec<i64>,
    /// Videos having a moment of any of these types.
    pub moment_type_ids: Vec<i64>,
    pub sort: SortBy,
    pub desc: bool,
}

impl Filter {
    pub fn is_active(&self) -> bool {
        [&self.title, &self.description, &self.link, &self.path, &self.keyword, &self.actor].iter().any(|s| !s.trim().is_empty())
            || self.genre.is_some()
            || self.rating > 0
            || !self.tag_ids.is_empty()
            || !self.actor_ids.is_empty()
            || !self.moment_type_ids.is_empty()
    }

    /// Clears all criteria, keeps sorting.
    pub fn cleared(&self) -> Filter {
        Filter { sort: self.sort, desc: self.desc, ..Default::default() }
    }
}

/// Genres the original creates in every new catalog (VideoCatalogService.dll), in ID order.
const DEFAULT_GENRES: &[&str] = &[
    "Not set", "Action", "Adventure", "Animation", "Biography", "Comedy", "Crime", "Documentary", "Drama", "Family",
    "Fantasy", "Film-Noir", "Game-Show", "History", "Horror", "Music", "Musical", "Mystery", "News", "Reality-TV",
    "Romance", "Sci-Fi", "Sport", "Talk-Show", "Thriller", "War", "Western", "xxx",
];

/// Moment types of a new catalog: (name, glyph, colour).
const DEFAULT_MOMENT_TYPES: &[(&str, &str, [u8; 3])] = &[
    ("Funny moment", "😂", [0xff, 0xc1, 0x07]),
    ("Meme", "💬", [0x42, 0xa5, 0xf5]),
    ("Highlight", "⭐", [0x66, 0xbb, 0x6a]),
    ("Action", "🔥", [0xff, 0x57, 0x22]),
    ("Important", "❗", [0xe5, 0x39, 0x35]),
    ("Favorite", "❤", [0xec, 0x40, 0x7a]),
];

fn color_to_db(c: [u8; 3]) -> i64 {
    (c[0] as i64) << 16 | (c[1] as i64) << 8 | c[2] as i64
}

fn color_from_db(v: i64) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

const MOMENT_TYPE_COLS: &str = "ID, Name, Color, IFNULL(Glyph,''), Icon IS NOT NULL, SortOrder";

fn row_moment_type(r: &rusqlite::Row) -> rusqlite::Result<MomentType> {
    Ok(MomentType {
        id: r.get(0)?,
        name: r.get(1)?,
        color: color_from_db(r.get(2)?),
        glyph: r.get(3)?,
        has_icon: r.get(4)?,
        order: r.get(5)?,
    })
}

const MOMENT_COLS: &str =
    "Moment.ID, VideoFileID, MomentTypeID, StartSeconds, EndSeconds, IFNULL(Comment,''), Moment.Image IS NOT NULL, IFNULL(Created,'')";

fn row_moment(r: &rusqlite::Row) -> rusqlite::Result<Moment> {
    Ok(Moment {
        id: r.get(0)?,
        video_id: r.get(1)?,
        type_id: r.get(2)?,
        start: r.get(3)?,
        end: r.get(4)?,
        comment: r.get(5)?,
        has_image: r.get(6)?,
        created: r.get(7)?,
    })
}

pub fn check_interval(start: f64, end: f64) -> Result<()> {
    if !start.is_finite() || !end.is_finite() || start < 0.0 {
        anyhow::bail!("Moment start must be 0 or more seconds");
    }
    if end <= start {
        anyhow::bail!("Moment end must be after its start");
    }
    Ok(())
}

fn in_list(n: usize) -> String {
    vec!["?"; n].join(",")
}

const VIDEO_COLS: &str =
    "ID, IFNULL(Title,''), IFNULL(FilePath,''), IFNULL(LengthSeconds,0), IFNULL(Description,''), IFNULL(Rating,0), Genre, IFNULL(Link,''), IFNULL(IndexTime,''), IFNULL(FileSize,0), \
     IFNULL((SELECT Views FROM VideoViews WHERE VideoFileID = VideoFile.ID),0) AS ViewCount, \
     IFNULL((SELECT LastViewed FROM VideoViews WHERE VideoFileID = VideoFile.ID),''), \
     (SELECT COUNT(*) FROM Moment WHERE VideoFileID = VideoFile.ID) AS MomentCount, \
     IFNULL(Width,0), IFNULL(Height,0)";

fn row_video(r: &rusqlite::Row) -> rusqlite::Result<Video> {
    Ok(Video {
        id: r.get(0)?,
        title: r.get(1)?,
        path: r.get(2)?,
        length: r.get(3)?,
        description: r.get(4)?,
        rating: r.get(5)?,
        genre: r.get::<_, Option<i64>>(6)?.filter(|g| *g > 0),
        link: r.get(7)?,
        index_time: r.get(8)?,
        file_size: r.get(9)?,
        views: r.get(10)?,
        last_viewed: r.get(11)?,
        moments: r.get(12)?,
        width: r.get(13)?,
        height: r.get(14)?,
    })
}

fn row_actor(r: &rusqlite::Row) -> rusqlite::Result<Actor> {
    Ok(Actor {
        id: r.get(0)?,
        first: r.get(1)?,
        last: r.get(2)?,
        bio: r.get(3)?,
        link: r.get(4)?,
        gender: Gender::from_db(r.get(5)?),
        videos: r.get(6)?,
    })
}

const ACTOR_COLS: &str = "Actor.ID, IFNULL(FirstName,''), IFNULL(LastName,''), IFNULL(Bio,''), IFNULL(Link,''), Gender, \
     (SELECT COUNT(DISTINCT c.VideoFileID) FROM \"Cast\" c JOIN VideoFile v ON v.ID = c.VideoFileID WHERE c.ActorID = Actor.ID)";

/// `Actor.Gender` (clone-only column: 0 / NULL = not set, 1 = male, 2 = female).
fn migrate_actor_gender(conn: &Connection) -> Result<()> {
    let has: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('Actor') WHERE name = 'Gender'", [], |r| r.get(0))?;
    if has == 0 {
        conn.execute_batch("ALTER TABLE Actor ADD COLUMN Gender integer")?;
    }
    Ok(())
}

/// `VideoFile.Width` / `Height` (clone-only columns, filled by the indexer; NULL = unknown).
fn migrate_video_resolution(conn: &Connection) -> Result<()> {
    for col in ["Width", "Height"] {
        let has: i64 =
            conn.query_row("SELECT COUNT(*) FROM pragma_table_info('VideoFile') WHERE name = ?1", [col], |r| r.get(0))?;
        if has == 0 {
            conn.execute_batch(&format!("ALTER TABLE VideoFile ADD COLUMN {col} integer"))?;
        }
    }
    Ok(())
}

/// Older clone catalogs stored scene time as `TimeSeconds`; the original uses `FrameTimeMS` + `FrameNo`.
fn migrate_thumbnail(conn: &Connection) -> Result<()> {
    let old: bool = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('Thumbnail') WHERE name = 'TimeSeconds'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0;
    if old {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE Thumbnail_new (ID integer primary key autoincrement, VideoFileID integer , Image blob , Width integer, Height integer, FrameTimeMS real, FrameNo integer, UNIQUE(VideoFileID,FrameNo) ON CONFLICT REPLACE  );
             INSERT INTO Thumbnail_new (ID, VideoFileID, Image, Width, Height, FrameTimeMS, FrameNo)
               SELECT ID, VideoFileID, Image, Width, Height, TimeSeconds * 1000, CAST(ROUND(TimeSeconds * 1000) AS integer) FROM Thumbnail;
             DROP TABLE Thumbnail;
             ALTER TABLE Thumbnail_new RENAME TO Thumbnail;
             COMMIT;",
        )?;
    }
    Ok(())
}

impl Db {
    /// Plain (unencrypted) catalog file. The app keeps catalogs in memory (`load_memory`); tests use files.
    #[cfg(test)]
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?, path.to_string_lossy().into_owned())
    }

    /// Another connection to `Db::uri` (file path or shared in-memory catalog).
    pub fn open_uri(uri: &str) -> Result<Self> {
        Self::init(Connection::open(uri)?, uri.to_string())
    }

    /// Catalog kept only in memory (shared with the indexer thread via `uri`); the encrypted file
    /// is written from `image()`. `image` = plain SQLite file image, None = new empty catalog.
    pub fn load_memory(image: Option<&[u8]>) -> Result<Self> {
        let mut dst = Self::memdb()?;
        if let Some(img) = image {
            let mut src = Connection::open_in_memory()?;
            // sqlite3_deserialize takes ownership of a sqlite3_malloc'ed buffer.
            let data = unsafe {
                let ptr = ffi::sqlite3_malloc64(img.len().max(1) as u64) as *mut u8;
                let ptr = std::ptr::NonNull::new(ptr).ok_or_else(|| anyhow::anyhow!("out of memory"))?;
                std::ptr::copy_nonoverlapping(img.as_ptr(), ptr.as_ptr(), img.len());
                rusqlite::serialize::OwnedData::from_raw_nonnull(ptr, img.len())
            };
            src.deserialize(DatabaseName::Main, data, false)?;
            rusqlite::backup::Backup::new(&src, &mut dst.0)?.step(-1)?;
        }
        Self::init(dst.0, dst.1)
    }

    /// Copies a plain catalog file (incl. its WAL) into memory, see `load_memory`.
    pub fn load_memory_from_file(path: &Path) -> Result<Self> {
        let src = Connection::open(path)?;
        let mut image = src.serialize(DatabaseName::Main)?.to_vec();
        // Header bytes 18/19 = 2 mark a WAL database; memdb can't open those ("unable to open
        // database file"), so switch the in-memory copy back to a rollback journal.
        if image.len() > 19 && image[18] == 2 {
            image[18] = 1;
            image[19] = 1;
        }
        Self::load_memory(Some(&image))
    }

    /// New shared in-memory database (memdb VFS; a name starting with '/' is shared by all
    /// connections of this process).
    fn memdb() -> Result<(Connection, String)> {
        static N: AtomicU64 = AtomicU64::new(0);
        let uri = format!("file:/fvc-{}-{}?vfs=memdb", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let conn = Connection::open(&uri)?;
        // memdb caps databases at 1 GiB by default.
        let mut limit: i64 = 1 << 40;
        unsafe {
            ffi::sqlite3_file_control(conn.handle(), c"main".as_ptr(), ffi::SQLITE_FCNTL_SIZE_LIMIT, &mut limit as *mut i64 as *mut _);
        }
        Ok((conn, uri))
    }

    /// Plain SQLite image of the whole catalog (taken under a write lock, so the indexer can't change it meanwhile).
    /// Free pages (left by deleted rows) still hold the old data, e.g. scene images of removed videos;
    /// VACUUM drops them so the saved catalog shrinks and deleted data is really gone. It rewrites the
    /// whole catalog, so it runs only when over 10% of the pages are free.
    pub fn image(&self) -> Result<Vec<u8>> {
        let free: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        let total: i64 = self.conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        if free * 10 > total {
            // A failed VACUUM (indexer holding the lock too long) must not block saving.
            let _ = self.conn.execute_batch("VACUUM");
        }
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let r = self.conn.serialize(DatabaseName::Main).map(|d| d.to_vec());
        self.conn.execute_batch("COMMIT")?;
        Ok(r?)
    }

    fn init(conn: Connection, uri: String) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        if !uri.contains("vfs=memdb") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate_thumbnail(&conn)?;
        // Seeded only when the table is created, so a user who deleted all types keeps none.
        let new_moment_types: bool =
            conn.query_row("SELECT COUNT(*) = 0 FROM sqlite_master WHERE type = 'table' AND name = 'MomentType'", [], |r| r.get(0))?;
        conn.execute_batch(SCHEMA)?;
        migrate_actor_gender(&conn)?;
        migrate_video_resolution(&conn)?;
        if conn.query_row("SELECT COUNT(*) FROM Genre", [], |r| r.get::<_, i64>(0))? == 0 {
            for g in DEFAULT_GENRES {
                conn.execute("INSERT INTO Genre (Title) VALUES (?1)", [g])?;
            }
        }
        if new_moment_types {
            for (i, (name, glyph, color)) in DEFAULT_MOMENT_TYPES.iter().enumerate() {
                conn.execute(
                    "INSERT INTO MomentType (Name, Color, Glyph, SortOrder) VALUES (?1, ?2, ?3, ?4)",
                    params![name, color_to_db(*color), glyph, i as i64 + 1],
                )?;
            }
        }
        Ok(Self { conn, uri })
    }

    // ---- settings ----
    pub fn setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT Value FROM Settings WHERE Key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO Settings (Key, Value) VALUES (?1, ?2)", params![key, value])?;
        Ok(())
    }

    // ---- videos ----
    pub fn video_id_by_path(&self, path: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row("SELECT ID FROM VideoFile WHERE FilePath = ?1", [path], |r| r.get(0))
            .optional()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_video(
        &self,
        path: &str,
        title: &str,
        length: f64,
        genre: Option<i64>,
        rating: i64,
        file_size: i64,
        cover: Option<&[u8]>,
    ) -> Result<i64> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.conn.execute(
            "INSERT INTO VideoFile (FilePath, Title, LengthSeconds, Description, Genre, Rating, Link, Image, IndexTime, FileSize) \
             VALUES (?1, ?2, ?3, '', ?4, ?5, '', ?6, ?7, ?8)",
            params![path, title, length, genre, rating, cover, now, file_size],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn video(&self, id: i64) -> Result<Option<Video>> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {VIDEO_COLS} FROM VideoFile WHERE ID = ?1"), [id], row_video)
            .optional()?)
    }

    pub fn update_video(&self, v: &Video) -> Result<()> {
        self.conn.execute(
            "UPDATE VideoFile SET Title=?2, Description=?3, Rating=?4, Genre=?5, Link=?6 WHERE ID=?1",
            params![v.id, v.title, v.description, v.rating, v.genre, v.link],
        )?;
        Ok(())
    }

    pub fn delete_video(&self, id: i64) -> Result<()> {
        self.conn.execute_batch(&format!(
            "BEGIN;
             DELETE FROM TaggedThumbnails WHERE ThumbnailID IN (SELECT ID FROM Thumbnail WHERE VideoFileID = {id});
             DELETE FROM Thumbnail WHERE VideoFileID = {id};
             DELETE FROM TaggedVideos WHERE VideoFileID = {id};
             DELETE FROM \"Cast\" WHERE VideoFileID = {id};
             DELETE FROM VideoViews WHERE VideoFileID = {id};
             DELETE FROM Moment WHERE VideoFileID = {id};
             DELETE FROM VideoFile WHERE ID = {id};
             COMMIT;"
        ))?;
        Ok(())
    }

    /// Counts one playback start; returns (views, last viewed).
    pub fn add_view(&self, id: i64) -> Result<(i64, String)> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.conn.execute(
            "INSERT INTO VideoViews (VideoFileID, Views, LastViewed) VALUES (?1, 1, ?2) \
             ON CONFLICT(VideoFileID) DO UPDATE SET Views = Views + 1, LastViewed = ?2",
            params![id, now],
        )?;
        Ok((self.conn.query_row("SELECT Views FROM VideoViews WHERE VideoFileID = ?1", [id], |r| r.get(0))?, now))
    }

    pub fn set_file_size(&self, id: i64, size: i64) -> Result<()> {
        self.conn.execute("UPDATE VideoFile SET FileSize = ?2 WHERE ID = ?1", params![id, size])?;
        Ok(())
    }

    pub fn set_resolution(&self, id: i64, width: i64, height: i64) -> Result<()> {
        self.conn.execute("UPDATE VideoFile SET Width = ?2, Height = ?3 WHERE ID = ?1", params![id, width, height])?;
        Ok(())
    }

    /// (number of videos, total file size in bytes) of the whole catalog.
    pub fn totals(&self) -> Result<(i64, i64)> {
        Ok(self.conn.query_row("SELECT COUNT(*), IFNULL(SUM(FileSize),0) FROM VideoFile", [], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    pub fn video_cover(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT Image FROM VideoFile WHERE ID = ?1", [id], |r| r.get::<_, Option<Vec<u8>>>(0))
            .optional()?
            .flatten())
    }

    pub fn set_cover_from_thumb(&self, video_id: i64, thumb_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE VideoFile SET Image = (SELECT Image FROM Thumbnail WHERE ID = ?2) WHERE ID = ?1",
            params![video_id, thumb_id],
        )?;
        Ok(())
    }

    pub fn list_videos(&self, f: &Filter) -> Result<Vec<Video>> {
        let mut sql = format!("SELECT {VIDEO_COLS} FROM VideoFile WHERE 1=1");
        let mut p: Vec<Value> = Vec::new();
        let mut or = Vec::new();
        for (col, text) in [("Title", &f.title), ("Description", &f.description), ("Link", &f.link), ("FilePath", &f.path)] {
            let text = text.trim();
            if !text.is_empty() {
                or.push(format!("IFNULL({col},'') LIKE ?"));
                p.push(Value::Text(format!("%{text}%")));
            }
        }
        let keyword = f.keyword.trim();
        if !keyword.is_empty() {
            or.push(
                "EXISTS (SELECT 1 FROM TaggedVideos tv JOIN Tags t ON t.ID = tv.TagID WHERE tv.VideoFileID = VideoFile.ID AND t.Name LIKE ?)".into(),
            );
            p.push(Value::Text(format!("%{keyword}%")));
        }
        let actor = f.actor.trim();
        if !actor.is_empty() {
            or.push(
                "EXISTS (SELECT 1 FROM \"Cast\" c JOIN Actor a ON a.ID = c.ActorID WHERE c.VideoFileID = VideoFile.ID                  AND (IFNULL(a.FirstName,'') || ' ' || IFNULL(a.LastName,'')) LIKE ?)"
                    .into(),
            );
            p.push(Value::Text(format!("%{actor}%")));
        }
        if !or.is_empty() {
            sql.push_str(&format!(" AND ({})", or.join(" OR ")));
        }
        if let Some(g) = f.genre {
            sql.push_str(" AND Genre = ?");
            p.push(Value::Integer(g));
        }
        if f.rating > 0 {
            sql.push_str(match f.rating_cmp {
                RatingCmp::BelowOrEqual => " AND IFNULL(Rating,0) <= ?",
                RatingCmp::Equal => " AND IFNULL(Rating,0) = ?",
                RatingCmp::AboveOrEqual => " AND IFNULL(Rating,0) >= ?",
            });
            p.push(Value::Integer(f.rating));
        }
        if f.tags_all {
            for t in &f.tag_ids {
                sql.push_str(" AND EXISTS (SELECT 1 FROM TaggedVideos tv WHERE tv.VideoFileID = VideoFile.ID AND tv.TagID = ?)");
                p.push(Value::Integer(*t));
            }
        } else if !f.tag_ids.is_empty() {
            sql.push_str(&format!(
                " AND ID IN (SELECT VideoFileID FROM TaggedVideos WHERE TagID IN ({}))",
                in_list(f.tag_ids.len())
            ));
            p.extend(f.tag_ids.iter().map(|t| Value::Integer(*t)));
        }
        if !f.actor_ids.is_empty() {
            sql.push_str(&format!(
                " AND ID IN (SELECT VideoFileID FROM \"Cast\" WHERE ActorID IN ({}))",
                in_list(f.actor_ids.len())
            ));
            p.extend(f.actor_ids.iter().map(|a| Value::Integer(*a)));
        }
        if !f.moment_type_ids.is_empty() {
            sql.push_str(&format!(
                " AND ID IN (SELECT VideoFileID FROM Moment WHERE MomentTypeID IN ({}))",
                in_list(f.moment_type_ids.len())
            ));
            p.extend(f.moment_type_ids.iter().map(|t| Value::Integer(*t)));
        }
        let col = match f.sort {
            SortBy::Id => "ID",
            SortBy::Title => "Title COLLATE NOCASE",
            SortBy::Length => "LengthSeconds",
            SortBy::Path => "FilePath COLLATE NOCASE",
            SortBy::Rating => "Rating",
            SortBy::Added => "IndexTime",
            SortBy::Size => "FileSize",
            SortBy::Link => "Link COLLATE NOCASE",
            SortBy::Views => "ViewCount",
            SortBy::Moments => "MomentCount",
        };
        sql.push_str(&format!(" ORDER BY {col} {}, ID", if f.desc { "DESC" } else { "ASC" }));
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(p), row_video)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- thumbnails (video scenes) ----
    /// `time` in seconds. FrameNo (unique per video in the original) is set to the time in ms,
    /// since the clone does not track decoder frame indices.
    pub fn insert_thumb(&self, video_id: i64, time: f64, jpeg: &[u8], w: u32, h: u32) -> Result<i64> {
        let ms = time * 1000.0;
        self.conn.execute(
            "INSERT OR REPLACE INTO Thumbnail (VideoFileID, Image, Width, Height, FrameTimeMS, FrameNo) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![video_id, jpeg, w, h, ms, ms.round() as i64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn thumbs(&self, video_id: i64) -> Result<Vec<Thumb>> {
        let mut st = self.conn.prepare(
            "SELECT ID, IFNULL(FrameTimeMS,0) / 1000.0, Image FROM Thumbnail WHERE VideoFileID = ?1 ORDER BY FrameTimeMS",
        )?;
        let rows = st.query_map([video_id], |r| Ok(Thumb { id: r.get(0)?, time: r.get(1)?, image: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn thumb_image(&self, thumb_id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT Image FROM Thumbnail WHERE ID = ?1", [thumb_id], |r| r.get(0))
            .optional()?)
    }

    pub fn delete_thumb(&self, thumb_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM TaggedThumbnails WHERE ThumbnailID = ?1", [thumb_id])?;
        self.conn.execute("DELETE FROM Thumbnail WHERE ID = ?1", [thumb_id])?;
        Ok(())
    }

    // ---- tags ----
    pub fn all_tags(&self) -> Result<Vec<Tag>> {
        let mut st = self.conn.prepare("SELECT ID, Name FROM Tags ORDER BY Name COLLATE NOCASE")?;
        let rows = st.query_map([], |r| Ok(Tag { id: r.get(0)?, name: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn tag_id(&self, name: &str) -> Result<i64> {
        let name = name.trim();
        if let Some(id) = self
            .conn
            .query_row("SELECT ID FROM Tags WHERE Name = ?1 COLLATE NOCASE", [name], |r| r.get(0))
            .optional()?
        {
            return Ok(id);
        }
        self.conn.execute("INSERT INTO Tags (Name) VALUES (?1)", [name])?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn video_tags(&self, video_id: i64) -> Result<Vec<Tag>> {
        let mut st = self.conn.prepare(
            "SELECT Tags.ID, Tags.Name FROM Tags JOIN TaggedVideos ON TaggedVideos.TagID = Tags.ID \
             WHERE TaggedVideos.VideoFileID = ?1 ORDER BY Tags.Name COLLATE NOCASE",
        )?;
        let rows = st.query_map([video_id], |r| Ok(Tag { id: r.get(0)?, name: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_video_tag(&self, video_id: i64, name: &str) -> Result<()> {
        let tag = self.tag_id(name)?;
        self.conn
            .execute("INSERT INTO TaggedVideos (VideoFileID, TagID) VALUES (?1, ?2)", params![video_id, tag])?;
        Ok(())
    }

    pub fn remove_video_tag(&self, video_id: i64, tag_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM TaggedVideos WHERE VideoFileID = ?1 AND TagID = ?2", params![video_id, tag_id])?;
        Ok(())
    }

    /// (thumbnail id, tag name) for every tagged scene of a video.
    pub fn scene_tags_for_video(&self, video_id: i64) -> Result<Vec<(i64, String)>> {
        let mut st = self.conn.prepare(
            "SELECT Thumbnail.ID, Tags.Name FROM Thumbnail JOIN TaggedThumbnails ON Thumbnail.ID = TaggedThumbnails.ThumbnailID \
             JOIN Tags ON TaggedThumbnails.TagID = Tags.ID WHERE VideoFileID = ?1",
        )?;
        let rows = st.query_map([video_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_thumb_tag(&self, thumb_id: i64, name: &str) -> Result<()> {
        let tag = self.tag_id(name)?;
        self.conn
            .execute("INSERT INTO TaggedThumbnails (ThumbnailID, TagID) VALUES (?1, ?2)", params![thumb_id, tag])?;
        Ok(())
    }

    pub fn remove_thumb_tag(&self, thumb_id: i64, tag_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM TaggedThumbnails WHERE ThumbnailID = ?1 AND TagID = ?2", params![thumb_id, tag_id])?;
        Ok(())
    }

    // ---- genres ----
    pub fn genres(&self) -> Result<Vec<Tag>> {
        let mut st = self.conn.prepare("SELECT ID, Title FROM Genre ORDER BY ID")?;
        let rows = st.query_map([], |r| Ok(Tag { id: r.get(0)?, name: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn genre_id(&self, title: &str) -> Result<i64> {
        let title = title.trim();
        if let Some(id) = self
            .conn
            .query_row("SELECT ID FROM Genre WHERE Title = ?1 COLLATE NOCASE", [title], |r| r.get(0))
            .optional()?
        {
            return Ok(id);
        }
        self.conn.execute("INSERT INTO Genre (Title) VALUES (?1)", [title])?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_genre(&self, id: i64, title: &str) -> Result<()> {
        self.conn.execute("UPDATE Genre SET Title = ?2 WHERE ID = ?1", params![id, title.trim()])?;
        Ok(())
    }

    /// Deletes the genre; its videos fall back to "not set".
    pub fn delete_genre(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE VideoFile SET Genre = NULL WHERE Genre = ?1", [id])?;
        self.conn.execute("DELETE FROM Genre WHERE ID = ?1", [id])?;
        Ok(())
    }

    /// Adds the original's default genres that are missing; returns how many were added.
    pub fn add_default_genres(&self) -> Result<usize> {
        let mut n = 0;
        for g in DEFAULT_GENRES {
            n += self.conn.execute("INSERT OR IGNORE INTO Genre (Title) VALUES (?1)", [g])?;
        }
        Ok(n)
    }

    // ---- moment types ----
    pub fn moment_types(&self) -> Result<Vec<MomentType>> {
        let mut st = self.conn.prepare(&format!("SELECT {MOMENT_TYPE_COLS} FROM MomentType ORDER BY SortOrder, ID"))?;
        let rows = st.query_map([], row_moment_type)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn moment_type(&self, id: i64) -> Result<Option<MomentType>> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {MOMENT_TYPE_COLS} FROM MomentType WHERE ID = ?1"), [id], row_moment_type)
            .optional()?)
    }

    /// Trimmed, non-empty name not used by another type (case-insensitive).
    fn check_moment_type_name(&self, name: &str, id: i64) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            anyhow::bail!("Moment type name is empty");
        }
        let taken: bool = self.conn.query_row(
            "SELECT COUNT(*) > 0 FROM MomentType WHERE Name = ?1 COLLATE NOCASE AND ID <> ?2",
            params![name, id],
            |r| r.get(0),
        )?;
        if taken {
            anyhow::bail!("Moment type '{name}' already exists");
        }
        Ok(name.to_string())
    }

    /// Adds a type at the end of the list.
    pub fn insert_moment_type(&self, name: &str, color: [u8; 3], glyph: &str) -> Result<i64> {
        let name = self.check_moment_type_name(name, 0)?;
        self.conn.execute(
            "INSERT INTO MomentType (Name, Color, Glyph, SortOrder) VALUES (?1, ?2, ?3, (SELECT IFNULL(MAX(SortOrder),0) + 1 FROM MomentType))",
            params![name, color_to_db(color), glyph.trim()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Saves name, colour and glyph (order and icon have their own functions).
    pub fn update_moment_type(&self, t: &MomentType) -> Result<()> {
        let name = self.check_moment_type_name(&t.name, t.id)?;
        let n = self.conn.execute(
            "UPDATE MomentType SET Name = ?2, Color = ?3, Glyph = ?4 WHERE ID = ?1",
            params![t.id, name, color_to_db(t.color), t.glyph.trim()],
        )?;
        if n == 0 {
            anyhow::bail!("Moment type {} not found", t.id);
        }
        Ok(())
    }

    /// Refused while moments use the type.
    pub fn delete_moment_type(&self, id: i64) -> Result<()> {
        let t = self.moment_type(id)?.ok_or_else(|| anyhow::anyhow!("Moment type {id} not found"))?;
        let used: i64 = self.conn.query_row("SELECT COUNT(*) FROM Moment WHERE MomentTypeID = ?1", [id], |r| r.get(0))?;
        if used > 0 {
            anyhow::bail!("Type '{}' is used by {used} moments", t.name);
        }
        self.conn.execute("DELETE FROM MomentType WHERE ID = ?1", [id])?;
        Ok(())
    }

    /// Swaps the type with its neighbour: `up` = earlier in the list. No-op at either end.
    pub fn move_moment_type(&self, id: i64, up: bool) -> Result<()> {
        let mut ids: Vec<i64> = self.moment_types()?.iter().map(|t| t.id).collect();
        let i = ids.iter().position(|x| *x == id).ok_or_else(|| anyhow::anyhow!("Moment type {id} not found"))?;
        let j = if up { i.checked_sub(1) } else { Some(i + 1).filter(|j| *j < ids.len()) };
        let Some(j) = j else { return Ok(()) };
        ids.swap(i, j);
        for (n, id) in ids.iter().enumerate() {
            self.conn.execute("UPDATE MomentType SET SortOrder = ?2 WHERE ID = ?1", params![id, n as i64 + 1])?;
        }
        Ok(())
    }

    /// Own icon image (PNG) of a type, None = the glyph is shown.
    pub fn moment_type_icon(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT Icon FROM MomentType WHERE ID = ?1", [id], |r| r.get::<_, Option<Vec<u8>>>(0))
            .optional()?
            .flatten())
    }

    pub fn set_moment_type_icon(&self, id: i64, png: Option<&[u8]>) -> Result<()> {
        self.conn.execute("UPDATE MomentType SET Icon = ?2 WHERE ID = ?1", params![id, png])?;
        Ok(())
    }

    // ---- moments ----
    fn check_moment(&self, video_id: i64, type_id: i64, start: f64, end: f64) -> Result<()> {
        check_interval(start, end)?;
        if self.video(video_id)?.is_none() {
            anyhow::bail!("Video {video_id} not found");
        }
        if self.moment_type(type_id)?.is_none() {
            anyhow::bail!("Moment type {type_id} not found");
        }
        Ok(())
    }

    /// `image` = JPEG preview (player frame at the start), None = nearest scene is shown instead.
    pub fn insert_moment(&self, video_id: i64, type_id: i64, start: f64, end: f64, comment: &str, image: Option<&[u8]>) -> Result<i64> {
        self.check_moment(video_id, type_id, start, end)?;
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.conn.execute(
            "INSERT INTO Moment (VideoFileID, MomentTypeID, StartSeconds, EndSeconds, Comment, Image, Created) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![video_id, type_id, start, end, comment.trim(), image, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn moment(&self, id: i64) -> Result<Option<Moment>> {
        Ok(self.conn.query_row(&format!("SELECT {MOMENT_COLS} FROM Moment WHERE ID = ?1"), [id], row_moment).optional()?)
    }

    /// Saves type, interval and comment (video, preview and creation time stay).
    pub fn update_moment(&self, m: &Moment) -> Result<()> {
        let old = self.moment(m.id)?.ok_or_else(|| anyhow::anyhow!("Moment {} not found", m.id))?;
        self.check_moment(old.video_id, m.type_id, m.start, m.end)?;
        self.conn.execute(
            "UPDATE Moment SET MomentTypeID = ?2, StartSeconds = ?3, EndSeconds = ?4, Comment = ?5 WHERE ID = ?1",
            params![m.id, m.type_id, m.start, m.end, m.comment.trim()],
        )?;
        Ok(())
    }

    pub fn delete_moment(&self, id: i64) -> Result<()> {
        if self.conn.execute("DELETE FROM Moment WHERE ID = ?1", [id])? == 0 {
            anyhow::bail!("Moment {id} not found");
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn moment_image(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT Image FROM Moment WHERE ID = ?1", [id], |r| r.get::<_, Option<Vec<u8>>>(0))
            .optional()?
            .flatten())
    }

    /// Preview of a moment: its own image, else the scene of its video nearest to its start.
    pub fn moment_preview(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT COALESCE(m.Image, t.Image) FROM Moment m LEFT JOIN Thumbnail t ON t.VideoFileID = m.VideoFileID \
                 WHERE m.ID = ?1 ORDER BY ABS(IFNULL(t.FrameTimeMS,0) / 1000.0 - m.StartSeconds), t.ID LIMIT 1",
                [id],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Moments of a video by start time.
    pub fn moments_for_video(&self, video_id: i64) -> Result<Vec<Moment>> {
        let mut st =
            self.conn.prepare(&format!("SELECT {MOMENT_COLS} FROM Moment WHERE VideoFileID = ?1 ORDER BY StartSeconds, EndSeconds, ID"))?;
        let rows = st.query_map([video_id], row_moment)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Catalog-wide Moments list.
    pub fn search_moments(&self, q: &MomentQuery) -> Result<Vec<MomentRow>> {
        let mut sql = format!(
            "SELECT {MOMENT_COLS}, IFNULL(v.Title,''), IFNULL(v.FilePath,'') FROM Moment \
             JOIN VideoFile v ON v.ID = Moment.VideoFileID JOIN MomentType t ON t.ID = Moment.MomentTypeID WHERE 1=1"
        );
        let mut p: Vec<Value> = Vec::new();
        let text = q.text.trim();
        if !text.is_empty() {
            sql.push_str(" AND (IFNULL(Moment.Comment,'') LIKE ?1 OR IFNULL(v.Title,'') LIKE ?1 OR t.Name LIKE ?1)");
            p.push(Value::Text(format!("%{text}%")));
        }
        if !q.type_ids.is_empty() {
            sql.push_str(&format!(" AND Moment.MomentTypeID IN ({})", in_list(q.type_ids.len())));
            p.extend(q.type_ids.iter().map(|t| Value::Integer(*t)));
        }
        let dir = if q.desc { "DESC" } else { "ASC" };
        let by_video = "v.Title COLLATE NOCASE, v.ID, StartSeconds";
        let order = match q.sort {
            MomentSort::Video => format!("v.Title COLLATE NOCASE {dir}, v.ID {dir}, StartSeconds {dir}"),
            MomentSort::Type => format!("t.SortOrder {dir}, t.ID {dir}, {by_video}"),
            MomentSort::Created => format!("Moment.Created {dir}, Moment.ID {dir}"),
            MomentSort::Length => format!("EndSeconds - StartSeconds {dir}, {by_video}"),
        };
        sql.push_str(&format!(" ORDER BY {order}, Moment.ID"));
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(p), |r| {
            Ok(MomentRow { moment: row_moment(r)?, video_title: r.get(8)?, video_path: r.get(9)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- actors / cast ----
    pub fn actors(&self) -> Result<Vec<Actor>> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT {ACTOR_COLS} FROM Actor ORDER BY FirstName COLLATE NOCASE, LastName COLLATE NOCASE"))?;
        let rows = st.query_map([], row_actor)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn insert_actor(&self, first: &str, last: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO Actor (FirstName, LastName, Bio, Link, GUID) VALUES (?1, ?2, '', '', lower(hex(randomblob(16))))",
            params![first, last],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_actor(&self, a: &Actor) -> Result<()> {
        self.conn.execute(
            "UPDATE Actor SET FirstName=?2, LastName=?3, Bio=?4, Link=?5, Gender=?6 WHERE ID=?1",
            params![a.id, a.first, a.last, a.bio, a.link, a.gender.to_db()],
        )?;
        Ok(())
    }

    pub fn delete_actor(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM \"Cast\" WHERE ActorID = ?1", [id])?;
        self.conn.execute("DELETE FROM TaggedActors WHERE ActorID = ?1", [id])?;
        self.conn.execute("DELETE FROM Actor WHERE ID = ?1", [id])?;
        Ok(())
    }

    pub fn actor_image(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT Image FROM Actor WHERE ID = ?1", [id], |r| r.get::<_, Option<Vec<u8>>>(0))
            .optional()?
            .flatten())
    }

    pub fn set_actor_image(&self, id: i64, img: &[u8]) -> Result<()> {
        self.conn.execute("UPDATE Actor SET Image = ?2 WHERE ID = ?1", params![id, img])?;
        Ok(())
    }

    pub fn cast(&self, video_id: i64) -> Result<Vec<Actor>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {ACTOR_COLS} FROM Actor JOIN \"Cast\" ON Actor.ID = \"Cast\".ActorID WHERE \"Cast\".VideoFileID = ?1 \
             ORDER BY FirstName COLLATE NOCASE"
        ))?;
        let rows = st.query_map([video_id], row_actor)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_cast(&self, video_id: i64, actor_id: i64) -> Result<()> {
        self.conn
            .execute("INSERT INTO \"Cast\" (VideoFileID, ActorID) VALUES (?1, ?2)", params![video_id, actor_id])?;
        Ok(())
    }

    pub fn remove_cast(&self, video_id: i64, actor_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM \"Cast\" WHERE VideoFileID = ?1 AND ActorID = ?2", params![video_id, actor_id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_catalog_roundtrip() {
        let db = Db::load_memory(None).unwrap();
        db.insert_video("c:/a.mp4", "Alpha", 60.0, None, 3, 100, None).unwrap();
        // A second connection (the indexer) sees and writes the same in-memory catalog.
        let other = Db::open_uri(&db.uri).unwrap();
        other.insert_video("c:/b.mp4", "Beta", 60.0, None, 3, 100, None).unwrap();
        assert_eq!(db.list_videos(&Filter::default()).unwrap().len(), 2);

        let key = crate::crypt::Key::new("pw").unwrap();
        let enc = crate::crypt::encrypt(&key, &db.image().unwrap()).unwrap();
        let (_, image) = crate::crypt::decrypt("pw", &enc).unwrap();
        let loaded = Db::load_memory(Some(&image)).unwrap();
        assert_ne!(loaded.uri, db.uri);
        let titles: Vec<String> = loaded.list_videos(&Filter::default()).unwrap().into_iter().map(|v| v.title).collect();
        assert_eq!(titles, vec!["Alpha", "Beta"]);
    }

    fn temp_db() -> Db {
        let p = std::env::temp_dir().join(format!("fvc_test_{}_{}.fvc", std::process::id(), rand_suffix()));
        Db::open(&p).unwrap()
    }

    fn rand_suffix() -> u128 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    }

    #[test]
    fn video_tag_actor_filter() {
        let db = temp_db();
        let a = db.insert_video("c:/a.mp4", "Alpha", 60.0, None, 3, 100, None).unwrap();
        let b = db.insert_video("c:/b.mp4", "Beta", 120.0, None, 5, 200, None).unwrap();
        db.add_video_tag(a, "nature").unwrap();
        db.add_video_tag(a, "Nature").unwrap(); // same tag, case-insensitive
        assert_eq!(db.all_tags().unwrap().len(), 1);
        let actor = db.insert_actor("John", "Doe").unwrap();
        db.add_cast(b, actor).unwrap();

        assert_eq!(db.genres().unwrap()[0].name, "Not set");
        let nature = db.all_tags().unwrap()[0].id;
        let mut f = Filter { tag_ids: vec![nature], ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), vec![a]);
        f = Filter { title: "bet".into(), path: "a.mp4".into(), ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().len(), 2); // content fields are OR-ed
        f = Filter { rating: 4, ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap()[0].id, b);
        f.rating_cmp = RatingCmp::BelowOrEqual;
        assert_eq!(db.list_videos(&f).unwrap()[0].id, a);
        f = Filter { actor_ids: vec![actor], ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap()[0].id, b);
        f = Filter { keyword: "atur".into(), ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), vec![a]);
        f = Filter { actor: "john d".into(), ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), vec![b]);
        f = Filter { title: "alp".into(), actor: "doe".into(), ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().len(), 2); // keyword/actor text OR-ed with content fields
        f = Filter { sort: SortBy::Length, desc: true, ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap()[0].id, b);

        let t = db.insert_thumb(a, 10.0, &[1, 2, 3], 1, 1).unwrap();
        db.add_thumb_tag(t, "sunset").unwrap();
        assert_eq!(db.scene_tags_for_video(a).unwrap(), vec![(t, "sunset".to_string())]);
        db.delete_video(a).unwrap();
        assert!(db.thumbs(a).unwrap().is_empty());
        assert!(db.video(a).unwrap().is_none());
    }

    #[test]
    fn edit_genres_actors_tags_settings() {
        let db = Db::load_memory(None).unwrap();
        let v = db.insert_video("c:/a.mp4", "Alpha", 60.0, None, 0, 5, Some(&[9, 9])).unwrap();
        assert_eq!(db.video_id_by_path("c:/a.mp4").unwrap(), Some(v));
        assert_eq!(db.video_id_by_path("c:/none.mp4").unwrap(), None);
        assert_eq!(db.video_cover(v).unwrap(), Some(vec![9, 9]));

        // settings
        assert_eq!(db.setting("ThumbInterval"), None);
        db.set_setting("ThumbInterval", "30").unwrap();
        assert_eq!(db.setting("ThumbInterval").as_deref(), Some("30"));

        // video edit + genre filter
        let g = db.genre_id(" Drama ").unwrap();
        assert_eq!(db.genre_id("drama").unwrap(), g);
        let mut video = db.video(v).unwrap().unwrap();
        video.title = "Renamed".into();
        video.genre = Some(g);
        video.link = "http://x".into();
        db.update_video(&video).unwrap();
        let f = Filter { genre: Some(g), ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap()[0].title, "Renamed");
        db.rename_genre(g, " Tragedy ").unwrap();
        assert!(db.genres().unwrap().iter().any(|x| x.id == g && x.name == "Tragedy"));
        db.delete_genre(g).unwrap();
        assert_eq!(db.video(v).unwrap().unwrap().genre, None);
        assert_eq!(db.add_default_genres().unwrap(), 1); // only "Drama" was missing
        assert_eq!(db.add_default_genres().unwrap(), 0);

        // tags
        db.add_video_tag(v, "x").unwrap();
        let x = db.tag_id("X").unwrap();
        assert_eq!(db.video_tags(v).unwrap().len(), 1);
        db.remove_video_tag(v, x).unwrap();
        assert!(db.video_tags(v).unwrap().is_empty());
        let t = db.insert_thumb(v, 1.5, &[1], 1, 1).unwrap();
        assert_eq!(db.thumbs(v).unwrap()[0].time, 1.5);
        assert_eq!(db.thumb_image(t).unwrap(), Some(vec![1]));
        db.add_thumb_tag(t, "x").unwrap();
        db.remove_thumb_tag(t, x).unwrap();
        assert!(db.scene_tags_for_video(v).unwrap().is_empty());
        db.set_cover_from_thumb(v, t).unwrap();
        assert_eq!(db.video_cover(v).unwrap(), Some(vec![1]));
        db.delete_thumb(t).unwrap();
        assert_eq!(db.thumb_image(t).unwrap(), None);

        // actors / cast
        let a = db.insert_actor("Ann", "Lee").unwrap();
        assert_eq!((db.actors().unwrap()[0].gender, db.actors().unwrap()[0].videos), (Gender::NotSet, 0));
        let anna = Actor { id: a, first: "Anna".into(), last: "Lee".into(), bio: "b".into(), link: "l".into(), gender: Gender::Female, videos: 0 };
        db.update_actor(&anna).unwrap();
        assert_eq!(db.actors().unwrap()[0].name(), "Anna Lee");
        assert_eq!(db.actors().unwrap()[0].gender, Gender::Female);
        db.update_actor(&Actor { gender: Gender::Male, ..anna }).unwrap();
        assert_eq!(db.actors().unwrap()[0].gender, Gender::Male);
        assert_eq!(db.actor_image(a).unwrap(), None);
        db.set_actor_image(a, &[7]).unwrap();
        assert_eq!(db.actor_image(a).unwrap(), Some(vec![7]));
        db.add_cast(v, a).unwrap();
        assert_eq!(db.cast(v).unwrap().len(), 1);
        assert_eq!(db.actors().unwrap()[0].videos, 1);
        let w = db.insert_video("c:/w.mp4", "W", 1.0, None, 0, 1, None).unwrap();
        db.add_cast(w, a).unwrap();
        db.add_cast(w, a).unwrap(); // same pair again: still one video
        assert_eq!(db.cast(v).unwrap()[0].videos, 2);
        db.delete_video(w).unwrap();
        assert_eq!(db.actors().unwrap()[0].videos, 1);
        db.remove_cast(v, a).unwrap();
        assert!(db.cast(v).unwrap().is_empty());
        db.add_cast(v, a).unwrap();
        db.delete_actor(a).unwrap();
        assert!(db.cast(v).unwrap().is_empty());
        assert!(db.actors().unwrap().is_empty());
    }

    #[test]
    fn filter_state_and_sorting() {
        let mut f = Filter { sort: SortBy::Path, desc: true, ..Default::default() };
        assert!(!f.is_active());
        f.keyword = " k ".into();
        assert!(f.is_active());
        let c = f.cleared();
        assert!(!c.is_active());
        assert_eq!((c.sort, c.desc), (SortBy::Path, true));
        assert!(Filter { genre: Some(1), ..Default::default() }.is_active());
        assert!(Filter { rating: 1, ..Default::default() }.is_active());
        assert!(Filter { tag_ids: vec![1], ..Default::default() }.is_active());
        assert!(Filter { actor_ids: vec![1], ..Default::default() }.is_active());

        let db = Db::load_memory(None).unwrap();
        let a = db.insert_video("c:/b.mp4", "A", 1.0, None, 3, 1, None).unwrap();
        let b = db.insert_video("c:/a.mp4", "B", 2.0, None, 3, 2, None).unwrap();
        db.add_video_tag(a, "one").unwrap();
        db.add_video_tag(a, "two").unwrap();
        db.add_video_tag(b, "one").unwrap();
        let ids: Vec<i64> = db.all_tags().unwrap().iter().map(|t| t.id).collect();
        let f = Filter { tag_ids: ids.clone(), tags_all: true, ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), vec![a]);
        let f = Filter { tag_ids: ids, ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().len(), 2);
        let f = Filter { rating: 3, rating_cmp: RatingCmp::Equal, ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap().len(), 2);
        for (sort, first) in [
            (SortBy::Id, a),
            (SortBy::Title, a),
            (SortBy::Length, a),
            (SortBy::Path, b),
            (SortBy::Rating, a),
            (SortBy::Added, a),
            (SortBy::Size, a),
            (SortBy::Link, a),
            (SortBy::Views, a),
            (SortBy::Moments, a),
        ] {
            let f = Filter { sort, ..Default::default() };
            assert_eq!(db.list_videos(&f).unwrap()[0].id, first, "{sort:?}");
        }
    }

    #[test]
    fn videos_by_moment_types_and_count() {
        assert!(Filter { moment_type_ids: vec![1], ..Default::default() }.is_active());
        let db = Db::load_memory(None).unwrap();
        let a = db.insert_video("c:/a.mp4", "A", 100.0, None, 0, 1, None).unwrap();
        let b = db.insert_video("c:/b.mp4", "B", 100.0, None, 0, 1, None).unwrap();
        let c = db.insert_video("c:/c.mp4", "C", 100.0, None, 0, 1, None).unwrap();
        let ty = db.moment_types().unwrap();
        let (funny, meme, star) = (ty[0].id, ty[1].id, ty[2].id);
        db.insert_moment(a, funny, 1.0, 2.0, "", None).unwrap();
        db.insert_moment(b, meme, 1.0, 2.0, "", None).unwrap();
        db.insert_moment(b, meme, 3.0, 4.0, "", None).unwrap();
        let ids = |f: &Filter| db.list_videos(f).unwrap().iter().map(|v| v.id).collect::<Vec<_>>();
        assert_eq!(ids(&Filter { moment_type_ids: vec![funny], ..Default::default() }), vec![a]);
        assert_eq!(ids(&Filter { moment_type_ids: vec![funny, meme], ..Default::default() }), vec![a, b]);
        assert!(ids(&Filter { moment_type_ids: vec![star], ..Default::default() }).is_empty());
        assert_eq!(ids(&Filter { sort: SortBy::Moments, desc: true, ..Default::default() }), vec![b, a, c]);
        assert_eq!(db.video(b).unwrap().unwrap().moments, 2);
        assert_eq!(db.video(c).unwrap().unwrap().moments, 0);
    }

    #[test]
    fn plain_file_with_old_thumbnail_schema_loads_into_memory() {
        let p = std::env::temp_dir().join(format!("fvc_old_{}_{}.fvc", std::process::id(), rand_suffix()));
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(
                "CREATE TABLE Thumbnail (ID integer primary key autoincrement, VideoFileID integer, Image blob, Width integer, Height integer, TimeSeconds real);
                 INSERT INTO Thumbnail (VideoFileID, Image, Width, Height, TimeSeconds) VALUES (1, x'01', 1, 1, 2.5);",
            )
            .unwrap();
        }
        let db = Db::load_memory_from_file(&p).unwrap();
        assert!(db.uri.contains("vfs=memdb"));
        let t = db.thumbs(1).unwrap();
        assert_eq!((t.len(), t[0].time), (1, 2.5));
        assert_eq!(db.genres().unwrap().len(), DEFAULT_GENRES.len());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn views_are_counted() {
        let db = Db::load_memory(None).unwrap();
        let a = db.insert_video("c:/a.mp4", "A", 1.0, None, 0, 1, None).unwrap();
        let b = db.insert_video("c:/b.mp4", "B", 1.0, None, 0, 1, None).unwrap();
        let v = db.video(a).unwrap().unwrap();
        assert_eq!((v.views, v.last_viewed.as_str()), (0, ""));
        assert_eq!(db.add_view(b).unwrap().0, 1);
        let (n, when) = db.add_view(b).unwrap();
        assert_eq!(n, 2);
        let v = db.video(b).unwrap().unwrap();
        assert_eq!((v.views, v.last_viewed), (2, when));
        let f = Filter { sort: SortBy::Views, desc: true, ..Default::default() };
        assert_eq!(db.list_videos(&f).unwrap()[0].id, b);
        db.delete_video(b).unwrap();
        let left: i64 = db.conn.query_row("SELECT COUNT(*) FROM VideoViews", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    /// Removing a video from the catalog deletes every row tied to it, leaves other videos and
    /// shared lists (tags, actors) alone, never touches the video file on disk, and the saved
    /// catalog no longer contains its images.
    #[test]
    fn delete_video_removes_all_related_rows() {
        let file = std::env::temp_dir().join(format!("fvc_del_{}_{}.mp4", std::process::id(), rand_suffix()));
        std::fs::write(&file, b"video").unwrap();
        let path = file.to_string_lossy().to_string();

        // Big, recognizable images (overflow pages, like real JPEG scenes).
        let gone = |tag: &str| format!("DELETED-{tag}-").repeat(1000).into_bytes();
        let kept = |tag: &str| format!("KEPT-{tag}-").repeat(1000).into_bytes();
        let db = Db::load_memory(None).unwrap();
        let a = db.insert_video(&path, "A", 60.0, None, 3, 5, Some(&gone("cover"))).unwrap();
        let b = db.insert_video("c:/b.mp4", "B", 60.0, None, 3, 5, Some(&kept("cover"))).unwrap();
        let actor = db.insert_actor("Ann", "Lee").unwrap();
        let mut a_thumbs = Vec::new();
        for v in [a, b] {
            for t in [1.0, 2.0] {
                let img = if v == a { gone("scene") } else { kept("scene") };
                let th = db.insert_thumb(v, t, &img, 1, 1).unwrap();
                db.add_thumb_tag(th, "scene").unwrap();
                if v == a {
                    a_thumbs.push(th);
                }
            }
            db.add_video_tag(v, "tag").unwrap();
            db.add_cast(v, actor).unwrap();
            db.add_view(v).unwrap();
            let img = if v == a { gone("moment") } else { kept("moment") };
            db.insert_moment(v, db.moment_types().unwrap()[0].id, 1.0, 2.0, "", Some(&img)).unwrap();
        }

        db.delete_video(a).unwrap();

        let count = |sql: &str, id: i64| -> i64 { db.conn.query_row(sql, [id], |r| r.get(0)).unwrap() };
        let per_video = [
            "SELECT COUNT(*) FROM VideoFile WHERE ID = ?1",
            "SELECT COUNT(*) FROM Thumbnail WHERE VideoFileID = ?1",
            "SELECT COUNT(*) FROM TaggedVideos WHERE VideoFileID = ?1",
            "SELECT COUNT(*) FROM \"Cast\" WHERE VideoFileID = ?1",
            "SELECT COUNT(*) FROM VideoViews WHERE VideoFileID = ?1",
            "SELECT COUNT(*) FROM Moment WHERE VideoFileID = ?1",
        ];
        for sql in per_video {
            assert_eq!(count(sql, a), 0, "deleted video: {sql}");
        }
        for th in a_thumbs {
            assert_eq!(count("SELECT COUNT(*) FROM TaggedThumbnails WHERE ThumbnailID = ?1", th), 0);
        }
        // No orphans anywhere (rows pointing to a video or scene that no longer exists).
        let orphans: i64 = db
            .conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM Thumbnail WHERE VideoFileID NOT IN (SELECT ID FROM VideoFile)) \
                 + (SELECT COUNT(*) FROM TaggedVideos WHERE VideoFileID NOT IN (SELECT ID FROM VideoFile)) \
                 + (SELECT COUNT(*) FROM \"Cast\" WHERE VideoFileID NOT IN (SELECT ID FROM VideoFile)) \
                 + (SELECT COUNT(*) FROM VideoViews WHERE VideoFileID NOT IN (SELECT ID FROM VideoFile)) \
                 + (SELECT COUNT(*) FROM Moment WHERE VideoFileID NOT IN (SELECT ID FROM VideoFile)) \
                 + (SELECT COUNT(*) FROM TaggedThumbnails WHERE ThumbnailID NOT IN (SELECT ID FROM Thumbnail))",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(orphans, 0);

        // The other video keeps everything.
        for sql in per_video {
            assert!(count(sql, b) > 0, "kept video: {sql}");
        }
        assert_eq!(db.thumbs(b).unwrap().len(), 2);
        assert_eq!(db.scene_tags_for_video(b).unwrap().len(), 2);
        assert_eq!(db.video_cover(b).unwrap(), Some(kept("cover")));
        // Shared lists survive; the video file itself is untouched.
        assert_eq!(db.all_tags().unwrap().len(), 2);
        assert_eq!(db.actors().unwrap().len(), 1);
        assert_eq!(std::fs::read(&file).unwrap(), b"video");
        let _ = std::fs::remove_file(&file);

        // Half of the pages are free now, so saving vacuums: no bytes of the deleted video remain.
        let image = db.image().unwrap();
        let has = |needle: &[u8]| image.windows(needle.len()).any(|w| w == needle);
        assert!(!has(b"DELETED-"), "deleted images still in the saved catalog");
        assert!(has(b"KEPT-scene-") && has(b"KEPT-cover-") && has(b"KEPT-moment-"));
        let free: i64 = db.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0)).unwrap();
        assert_eq!(free, 0);
        let loaded = Db::load_memory(Some(&image)).unwrap();
        assert_eq!(loaded.thumbs(b).unwrap().len(), 2);
        assert!(loaded.video(a).unwrap().is_none());
    }

    #[test]
    fn moment_types_are_seeded_once_and_editable() {
        let db = Db::load_memory(None).unwrap();
        let types = db.moment_types().unwrap();
        assert_eq!(types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), DEFAULT_MOMENT_TYPES.iter().map(|t| t.0).collect::<Vec<_>>());
        assert_eq!((types[0].glyph.as_str(), types[0].color, types[0].has_icon), ("😂", [0xff, 0xc1, 0x07], false));

        // Deleting all types survives reopening: no re-seeding.
        for t in &types {
            db.delete_moment_type(t.id).unwrap();
        }
        let again = Db::load_memory(Some(&db.image().unwrap())).unwrap();
        assert!(again.moment_types().unwrap().is_empty());

        let a = again.insert_moment_type(" Fail ", [1, 2, 3], "💥").unwrap();
        let b = again.insert_moment_type("Win", [4, 5, 6], "").unwrap();
        assert_eq!(again.insert_moment_type("fail", [0, 0, 0], "").unwrap_err().to_string(), "Moment type 'fail' already exists");
        assert_eq!(again.insert_moment_type("  ", [0, 0, 0], "").unwrap_err().to_string(), "Moment type name is empty");
        let mut t = again.moment_type(a).unwrap().unwrap();
        assert_eq!((t.name.as_str(), t.color, t.glyph.as_str(), t.order), ("Fail", [1, 2, 3], "💥", 1));
        t.name = "Epic fail".into();
        t.color = [0xff, 0, 0x80];
        again.update_moment_type(&t).unwrap();
        assert_eq!(again.moment_type(a).unwrap().unwrap(), t);
        t.name = "WIN".into();
        assert!(again.update_moment_type(&t).is_err());
        assert_eq!(again.update_moment_type(&MomentType { id: 999, name: "X".into(), ..t.clone() }).unwrap_err().to_string(), "Moment type 999 not found");

        // order
        let names = |db: &Db| db.moment_types().unwrap().into_iter().map(|t| t.name).collect::<Vec<_>>();
        again.move_moment_type(b, true).unwrap();
        assert_eq!(names(&again), ["Win", "Epic fail"]);
        again.move_moment_type(b, true).unwrap(); // already first
        again.move_moment_type(a, false).unwrap(); // already last
        assert_eq!(names(&again), ["Win", "Epic fail"]);
        assert!(again.move_moment_type(999, true).is_err());

        // icon
        again.set_moment_type_icon(a, Some(&[1, 2])).unwrap();
        assert!(again.moment_type(a).unwrap().unwrap().has_icon);
        assert_eq!(again.moment_type_icon(a).unwrap(), Some(vec![1, 2]));
        again.set_moment_type_icon(a, None).unwrap();
        assert_eq!(again.moment_type_icon(a).unwrap(), None);
    }

    #[test]
    fn moments_crud_validation_and_type_in_use() {
        let db = Db::load_memory(None).unwrap();
        let v = db.insert_video("c:/a.mp4", "Alpha", 600.0, None, 0, 1, None).unwrap();
        let ty = db.moment_types().unwrap();
        let (funny, meme) = (ty[0].id, ty[1].id);

        let m = db.insert_moment(v, funny, 30.0, 40.5, " lol ", Some(&[7])).unwrap();
        let first = db.insert_moment(v, meme, 10.0, 12.0, "", None).unwrap();
        let ms = db.moments_for_video(v).unwrap();
        assert_eq!(ms.iter().map(|m| m.id).collect::<Vec<_>>(), vec![first, m]); // by start
        let got = db.moment(m).unwrap().unwrap();
        assert_eq!((got.type_id, got.start, got.end, got.comment.as_str(), got.has_image), (funny, 30.0, 40.5, "lol", true));
        assert!(!got.created.is_empty());
        assert_eq!(db.moment_image(m).unwrap(), Some(vec![7]));
        assert_eq!(db.moment_image(first).unwrap(), None);

        for (start, end, err) in [
            (5.0, 5.0, "Moment end must be after its start"),
            (5.0, 4.0, "Moment end must be after its start"),
            (-1.0, 4.0, "Moment start must be 0 or more seconds"),
            (f64::NAN, 4.0, "Moment start must be 0 or more seconds"),
        ] {
            assert_eq!(db.insert_moment(v, funny, start, end, "", None).unwrap_err().to_string(), err);
        }
        assert_eq!(db.insert_moment(999, funny, 1.0, 2.0, "", None).unwrap_err().to_string(), "Video 999 not found");
        assert_eq!(db.insert_moment(v, 999, 1.0, 2.0, "", None).unwrap_err().to_string(), "Moment type 999 not found");

        let edited = Moment { type_id: meme, start: 31.0, end: 35.0, comment: "edited".into(), ..got.clone() };
        db.update_moment(&edited).unwrap();
        assert_eq!(db.moment(m).unwrap().unwrap(), edited);
        assert!(db.update_moment(&Moment { end: 1.0, ..edited.clone() }).is_err());
        assert_eq!(db.update_moment(&Moment { id: 999, ..edited.clone() }).unwrap_err().to_string(), "Moment 999 not found");

        // A type with moments can't be deleted.
        assert_eq!(db.delete_moment_type(meme).unwrap_err().to_string(), "Type 'Meme' is used by 2 moments");
        assert_eq!(db.delete_moment_type(999).unwrap_err().to_string(), "Moment type 999 not found");
        db.delete_moment(first).unwrap();
        assert_eq!(db.delete_moment(first).unwrap_err().to_string(), format!("Moment {first} not found"));
        db.delete_moment(m).unwrap();
        db.delete_moment_type(meme).unwrap();
    }

    #[test]
    fn moment_preview_falls_back_to_nearest_scene() {
        let db = Db::load_memory(None).unwrap();
        let v = db.insert_video("c:/a.mp4", "Alpha", 600.0, None, 0, 1, None).unwrap();
        let funny = db.moment_types().unwrap()[0].id;
        let own = db.insert_moment(v, funny, 100.0, 110.0, "", Some(&[1])).unwrap();
        let other = db.insert_moment(v, funny, 100.0, 110.0, "", None).unwrap();
        assert_eq!(db.moment_preview(other).unwrap(), None); // no scenes yet
        db.insert_thumb(v, 0.0, &[2], 1, 1).unwrap();
        db.insert_thumb(v, 90.0, &[3], 1, 1).unwrap();
        db.insert_thumb(v, 120.0, &[4], 1, 1).unwrap();
        assert_eq!(db.moment_preview(own).unwrap(), Some(vec![1]));
        assert_eq!(db.moment_preview(other).unwrap(), Some(vec![3]));
        assert_eq!(db.moment_preview(999).unwrap(), None);
    }

    #[test]
    fn search_moments_text_types_sort() {
        let db = Db::load_memory(None).unwrap();
        let a = db.insert_video("c:/a.mp4", "Alpha", 600.0, None, 0, 1, None).unwrap();
        let b = db.insert_video("c:/b.mp4", "Beta", 600.0, None, 0, 1, None).unwrap();
        let ty = db.moment_types().unwrap();
        let (funny, meme) = (ty[0].id, ty[1].id);
        let m1 = db.insert_moment(b, funny, 5.0, 6.0, "cat jumps", None).unwrap();
        let m2 = db.insert_moment(a, meme, 50.0, 80.0, "", None).unwrap();
        let m3 = db.insert_moment(a, funny, 20.0, 22.0, "dog", None).unwrap();
        let ids = |q: MomentQuery| db.search_moments(&q).unwrap().into_iter().map(|r| r.moment.id).collect::<Vec<_>>();

        assert_eq!(ids(MomentQuery::default()), vec![m3, m2, m1]); // video title, then start
        assert_eq!(ids(MomentQuery { desc: true, ..Default::default() }), vec![m1, m2, m3]);
        assert_eq!(ids(MomentQuery { text: "CAT".into(), ..Default::default() }), vec![m1]); // comment
        assert_eq!(ids(MomentQuery { text: "alph".into(), ..Default::default() }), vec![m3, m2]); // video title
        assert_eq!(ids(MomentQuery { text: "meme".into(), ..Default::default() }), vec![m2]); // type name
        assert_eq!(ids(MomentQuery { type_ids: vec![funny], ..Default::default() }), vec![m3, m1]);
        assert_eq!(ids(MomentQuery { type_ids: vec![funny, meme], text: "dog".into(), ..Default::default() }), vec![m3]);
        assert_eq!(ids(MomentQuery { sort: MomentSort::Type, ..Default::default() }), vec![m3, m1, m2]);
        assert_eq!(ids(MomentQuery { sort: MomentSort::Length, desc: true, ..Default::default() }), vec![m2, m3, m1]);
        assert_eq!(ids(MomentQuery { sort: MomentSort::Created, ..Default::default() }), vec![m1, m2, m3]);
        let row = &db.search_moments(&MomentQuery { text: "cat".into(), ..Default::default() }).unwrap()[0];
        assert_eq!((row.video_title.as_str(), row.video_path.as_str()), ("Beta", "c:/b.mp4"));
    }

    /// Plain catalogs written by `Db::open` are in WAL mode; memdb can't open WAL databases.
    #[test]
    fn plain_wal_file_loads_into_memory() {
        let db = temp_db();
        db.insert_video("c:/x.mp4", "X", 1.0, None, 0, 10, None).unwrap();
        let p = std::path::PathBuf::from(&db.uri);
        let mem = Db::load_memory_from_file(&p).unwrap();
        assert_eq!(mem.list_videos(&Filter::default()).unwrap()[0].title, "X");
        mem.insert_video("c:/y.mp4", "Y", 1.0, None, 0, 10, None).unwrap();
        assert_eq!(Db::load_memory(Some(&mem.image().unwrap())).unwrap().totals().unwrap(), (2, 20));
        drop(db);
        let _ = std::fs::remove_file(&p);
    }
}
