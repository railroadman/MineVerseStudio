//! Catalog check (File > Find Duplicates and Missing Files): videos whose file is gone and
//! videos that look like copies of each other. File sizes stored in the catalog are refreshed on the way.

use crate::db::{Db, Filter, Video};
use anyhow::Result;
use std::collections::HashMap;

#[derive(Default)]
pub struct CatalogCheck {
    /// Cataloged videos whose file does not exist any more.
    pub missing: Vec<Video>,
    /// Groups (2+ videos) with the same file size and the same length (to the second).
    pub duplicates: Vec<Vec<Video>>,
    /// Videos whose stored file size was missing or out of date and has been updated.
    pub sizes_updated: usize,
}

pub fn check(db: &Db) -> Result<CatalogCheck> {
    let mut res = CatalogCheck::default();
    let mut present = Vec::new();
    for mut v in db.list_videos(&Filter::default())? {
        match std::fs::metadata(&v.path) {
            Ok(m) if m.is_file() => {
                let size = m.len() as i64;
                if size != v.file_size {
                    db.set_file_size(v.id, size)?;
                    v.file_size = size;
                    res.sizes_updated += 1;
                }
                present.push(v);
            }
            _ => res.missing.push(v),
        }
    }
    res.duplicates = duplicates(present);
    Ok(res)
}

/// Groups videos with equal size (> 0) and equal rounded length; groups ordered by path of their first video.
pub fn duplicates(videos: Vec<Video>) -> Vec<Vec<Video>> {
    let mut groups: HashMap<(i64, i64), Vec<Video>> = HashMap::new();
    for v in videos.into_iter().filter(|v| v.file_size > 0) {
        groups.entry((v.file_size, v.length.round() as i64)).or_default().push(v);
    }
    let mut out: Vec<Vec<Video>> = groups.into_values().filter(|g| g.len() > 1).collect();
    for g in &mut out {
        g.sort_by(|a, b| a.path.cmp(&b.path));
    }
    out.sort_by(|a, b| a[0].path.cmp(&b[0].path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_missing_and_duplicates() {
        let dir = std::env::temp_dir().join(format!("fvc_check_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.mp4"), dir.join("b.mp4"), dir.join("c.mp4"));
        std::fs::write(&a, [0u8; 10]).unwrap();
        std::fs::write(&b, [0u8; 10]).unwrap();
        std::fs::write(&c, [0u8; 20]).unwrap();
        let db = Db::load_memory(None).unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        // Stored size 0 (old catalog) is refreshed from disk.
        let ia = db.insert_video(&s(&a), "A", 60.0, None, 0, 0, None).unwrap();
        let ib = db.insert_video(&s(&b), "B", 60.2, None, 0, 10, None).unwrap();
        db.insert_video(&s(&c), "C", 60.0, None, 0, 20, None).unwrap();
        let gone = db.insert_video(&s(&dir.join("gone.mp4")), "Gone", 5.0, None, 0, 7, None).unwrap();

        let r = check(&db).unwrap();
        assert_eq!(r.sizes_updated, 1);
        assert_eq!(db.video(ia).unwrap().unwrap().file_size, 10);
        assert_eq!(r.missing.iter().map(|v| v.id).collect::<Vec<_>>(), vec![gone]);
        assert_eq!(r.duplicates.len(), 1);
        assert_eq!(r.duplicates[0].iter().map(|v| v.id).collect::<Vec<_>>(), vec![ia, ib]);
        assert_eq!(db.totals().unwrap(), (4, 10 + 10 + 20 + 7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicates_need_same_length_and_known_size() {
        let v = |id, size, length| Video { id, path: format!("p{id}"), file_size: size, length, ..Default::default() };
        assert!(duplicates(vec![v(1, 10, 60.0), v(2, 10, 90.0)]).is_empty());
        assert!(duplicates(vec![v(1, 0, 60.0), v(2, 0, 60.0)]).is_empty());
        assert_eq!(duplicates(vec![v(1, 10, 60.0), v(2, 10, 60.0), v(3, 10, 60.0)])[0].len(), 3);
    }
}
