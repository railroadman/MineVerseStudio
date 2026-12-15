//! Catalog check (File > Find Duplicates and Missing Files): videos whose file is gone and
//! videos that look like copies of each other. File sizes stored in the catalog are refreshed on the way.

use crate::db::{Db, Filter, Video};
use anyhow::Result;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};

#[derive(Default)]
pub struct CatalogCheck {
    /// Cataloged videos whose file does not exist any more.
    pub missing: Vec<Video>,
    /// Groups (2+ videos) with the same file size, the same length (to the second) and the same sampled content.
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

/// Bytes read from the start, the middle and the end of a file by `sample_hash`.
const SAMPLE: u64 = 1 << 20;

/// Hash of the size and of 1 MB from the start, the middle and the end of the file (all of it when it is
/// at most 3 MB): cheap even for huge files on slow disks. `None` when the file cannot be read.
fn sample_hash(path: &str, size: u64) -> Option<u64> {
    let mut f = File::open(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    size.hash(&mut h);
    let mut buf = vec![0u8; SAMPLE as usize];
    let offsets: Vec<u64> = if size <= 3 * SAMPLE {
        vec![0]
    } else {
        vec![0, size / 2 - SAMPLE / 2, size - SAMPLE]
    };
    for off in offsets {
        f.seek(SeekFrom::Start(off)).ok()?;
        let want = SAMPLE.min(size - off) as usize;
        let mut got = 0;
        while got < want {
            let n = f.read(&mut buf[got..want]).ok()?;
            if n == 0 {
                break;
            }
            got += n;
        }
        buf[..got].hash(&mut h);
    }
    Some(h.finish())
}

/// Groups videos with equal size (> 0), equal rounded length and equal sampled content (files that cannot be
/// read are compared by size and length only); groups ordered by path of their first video.
pub fn duplicates(videos: Vec<Video>) -> Vec<Vec<Video>> {
    let mut groups: HashMap<(i64, i64), Vec<Video>> = HashMap::new();
    for v in videos.into_iter().filter(|v| v.file_size > 0) {
        groups.entry((v.file_size, v.length.round() as i64)).or_default().push(v);
    }
    let mut out: Vec<Vec<Video>> = Vec::new();
    for g in groups.into_values().filter(|g| g.len() > 1) {
        let mut by_content: HashMap<Option<u64>, Vec<Video>> = HashMap::new();
        for v in g {
            by_content.entry(sample_hash(&v.path, v.file_size as u64)).or_default().push(v);
        }
        out.extend(by_content.into_values().filter(|g| g.len() > 1));
    }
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
    fn same_size_but_different_content_is_not_a_duplicate() {
        let dir = std::env::temp_dir().join(format!("fvc_dupcontent_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut data = vec![7u8; 5 << 20];
        let (a, b, c) = (dir.join("a.mp4"), dir.join("b.mp4"), dir.join("c.mp4"));
        std::fs::write(&a, &data).unwrap();
        std::fs::write(&b, &data).unwrap();
        data[2_600_000] = 8; // inside the sampled middle megabyte
        std::fs::write(&c, &data).unwrap();
        let v = |id, p: &std::path::Path| Video {
            id,
            path: p.to_string_lossy().into_owned(),
            file_size: 5 << 20,
            length: 60.0,
            ..Default::default()
        };
        let g = duplicates(vec![v(1, &a), v(2, &b), v(3, &c)]);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].iter().map(|v| v.id).collect::<Vec<_>>(), vec![1, 2]);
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
