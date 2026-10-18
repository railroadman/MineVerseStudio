//! `Backend` without a window (`fvc --mcp <catalog>`). Owns the catalog in memory like the GUI does
//! and writes it encrypted after each change. Indexing runs on the same background thread as in the GUI.

use super::{Backend, IndexStatus};
use crate::crypt;
use crate::db::Db;
use crate::indexer::{self, Job, Msg};
use crate::lock;
use anyhow::{bail, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

struct Running {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    current: String,
    progress: f32,
}

pub struct Headless {
    db: Db,
    /// Catalog file, its key and the lock held while it is open. None = not backed by a file (tests).
    file: Option<(PathBuf, crypt::Key, File)>,
    job: Option<Running>,
    log: Vec<String>,
    /// Progress of the last finished job: 1.0 when done, the reached value when cancelled.
    last_progress: f32,
}

impl Headless {
    /// Opens an encrypted catalog. Plain SQLite catalogs are refused: open them once in the GUI.
    pub fn open(path: &Path, password: &str) -> Result<Headless> {
        let lock = lock::lock(path)?;
        let data = std::fs::read(path)?;
        if !crypt::is_encrypted(&data) {
            bail!("Catalog is not password protected; open it in the GUI once");
        }
        let (key, image) = crypt::decrypt(password, &data)?;
        let db = Db::load_memory(Some(&image))?;
        Ok(Headless { db, file: Some((path.to_path_buf(), key, lock)), job: None, log: Vec::new(), last_progress: 0.0 })
    }

    /// Catalog without a file: `save` does nothing.
    #[cfg(test)]
    pub fn from_db(db: Db) -> Headless {
        Headless { db, file: None, job: None, log: Vec::new(), last_progress: 0.0 }
    }

    /// Fake running indexing job fed by the returned sender.
    #[cfg(test)]
    pub fn fake_job(&mut self) -> std::sync::mpsc::Sender<Msg> {
        let (tx, rx) = channel();
        self.job = Some(Running { rx, cancel: Arc::new(AtomicBool::new(false)), current: String::new(), progress: 0.0 });
        tx
    }

    /// Handles one indexing message. Returns true when the job has finished.
    fn apply(&mut self, m: Msg) -> bool {
        let Some(job) = self.job.as_mut() else { return false };
        let mut finished = None;
        match m {
            Msg::File { index, total, path } => {
                job.progress = index as f32 / total.max(1) as f32;
                job.current = format!("{}/{}  {}", index + 1, total, path.display());
            }
            Msg::Frame { .. } => {}
            Msg::Added => self.log.push(format!("Added {}", job.current)),
            Msg::Skipped(p, why) => self.log.push(format!("Skipped {}: {why}", p.display())),
            Msg::Finished { added, cancelled } => finished = Some((added, cancelled)),
        }
        match finished {
            Some((added, cancelled)) => {
                self.last_progress = if cancelled { job.progress } else { 1.0 };
                self.job = None;
                let state = if cancelled { "cancelled" } else { "done" };
                self.log.push(format!("Indexing {state}: {added} video(s) added"));
                true
            }
            None => false,
        }
    }

    fn finish(&mut self) {
        if let Err(e) = self.save() {
            self.log.push(format!("Save failed: {e}"));
        }
    }

    /// Takes indexing messages that arrived since the last call.
    fn poll(&mut self) {
        loop {
            let Some(job) = &self.job else { break };
            let Ok(m) = job.rx.try_recv() else { break };
            if self.apply(m) {
                self.finish();
                break;
            }
        }
    }

    /// Stops a running indexing job (videos already added stay), waits for it and saves.
    pub fn shutdown(&mut self) -> Result<()> {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        loop {
            let Some(job) = &self.job else { break };
            let Ok(m) = job.rx.recv() else {
                self.job = None;
                break;
            };
            if self.apply(m) {
                break;
            }
        }
        self.save()
    }
}

impl Backend for Headless {
    fn db(&self) -> Result<&Db> {
        Ok(&self.db)
    }

    fn catalog_path(&self) -> Option<PathBuf> {
        self.file.as_ref().map(|f| f.0.clone())
    }

    /// Saves now, unless indexing is running: then `poll` saves when the job finishes.
    fn after_mutation(&mut self) -> Result<()> {
        if self.job.is_none() {
            self.save()
        } else {
            Ok(())
        }
    }

    /// Same write as `App::save_catalog`: encrypted image to a temp file, then replace.
    fn save(&mut self) -> Result<()> {
        let Some((path, key, _)) = &self.file else { return Ok(()) };
        let data = crypt::encrypt(key, &self.db.image()?)?;
        let tmp = path.with_extension("fvc.tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    fn index_start(&mut self, job: Job) -> Result<()> {
        if self.job.is_some() {
            bail!("Indexing is already running");
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.log.push(format!("Indexing {} file(s), one scene every {}s", job.files.len(), job.interval));
        indexer::spawn(self.db.uri.clone(), job, cancel.clone(), tx, || {});
        self.job = Some(Running { rx, cancel, current: String::new(), progress: 0.0 });
        self.last_progress = 0.0;
        Ok(())
    }

    fn index_status(&mut self) -> IndexStatus {
        self.poll();
        let log: Vec<String> = self.log.iter().rev().take(50).rev().cloned().collect();
        match &self.job {
            Some(j) => IndexStatus { running: true, current: j.current.clone(), progress: j.progress, log },
            None => IndexStatus { running: false, current: String::new(), progress: self.last_progress, log },
        }
    }

    fn index_cancel(&mut self) -> bool {
        match &self.job {
            Some(j) => {
                j.cancel.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }
}
