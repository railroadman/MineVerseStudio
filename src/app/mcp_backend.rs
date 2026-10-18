//! MCP backend of the GUI: tools act on the open catalog and the UI state, then the UI is refreshed.
//! Saving stays with the GUI's own autosave / Save, so `save` just calls `save_catalog`.

use super::*;
use crate::mcp::{Backend, IndexStatus};
use anyhow::bail;

impl Backend for App {
    fn db(&self) -> Result<&Db> {
        self.db.as_ref().ok_or_else(|| anyhow!("No catalog open"))
    }

    fn catalog_path(&self) -> Option<PathBuf> {
        self.catalog.as_ref().map(|c| c.0.clone())
    }

    /// Brings the UI up to date with a change made by a tool.
    fn after_mutation(&mut self) -> Result<()> {
        self.covers.clear();
        self.portraits.clear();
        self.type_icons.clear();
        self.moment_previews.clear();
        // `Backend::db` explicitly: the inherent `App::db` returns `&Db` without Result.
        let (player_gone, selected) = {
            let db = Backend::db(self)?;
            let player_gone = match self.player_video {
                Some(id) => db.video(id)?.is_none(),
                None => false,
            };
            let selected = match self.selected {
                Some(id) => db.video(id)?.map(|_| id),
                None => None,
            };
            (player_gone, selected)
        };
        if player_gone {
            self.close_player();
        }
        match selected {
            // `show` keeps the multi-selection; `refresh_videos` drops removed videos from it.
            Some(id) => self.show(id),
            None => self.clear_selection(),
        }
        self.reload_lists();
        // Deleted moment types leave the filters (like the Moment Types dialog's Delete).
        let types: HashSet<i64> = self.moment_types.iter().map(|t| t.id).collect();
        for ids in [&mut self.filter.moment_type_ids, &mut self.filter_edit.moment_type_ids, &mut self.moment_list.query.type_ids] {
            ids.retain(|t| types.contains(t));
        }
        self.refresh_videos();
        self.reload_moments();
        Ok(())
    }

    fn save(&mut self) -> Result<()> {
        self.save_catalog()
    }

    fn index_start(&mut self, job: Job) -> Result<()> {
        if self.job.is_some() {
            bail!("Indexing is already running");
        }
        self.spawn_job(job);
        Ok(())
    }

    fn index_status(&mut self) -> IndexStatus {
        let log: Vec<String> = self.log.iter().rev().take(50).rev().cloned().collect();
        match &self.job {
            Some(j) => IndexStatus { running: true, current: j.current.clone(), progress: j.file_progress, log },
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

    fn select_video(&mut self, id: i64) -> Result<()> {
        self.tab = Tab::Catalog;
        self.select(id);
        Ok(())
    }

    fn play_video(&mut self, id: i64, time: f64) -> Result<()> {
        self.select(id);
        self.play(id, time);
        Ok(())
    }

    fn stop_player(&mut self) -> Result<()> {
        self.close_player();
        Ok(())
    }
}
