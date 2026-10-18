//! Exclusive lock of an open catalog: `<catalog>.fvc.lock` next to it, held while the catalog is open,
//! so the GUI and `fvc --mcp` never write the same file at once.

use anyhow::{anyhow, Result};
use std::fs::File;
use std::path::Path;

pub fn lock(catalog: &Path) -> Result<File> {
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(catalog.with_extension("fvc.lock"))?;
    f.try_lock().map_err(|_| anyhow!("Catalog is open in another Fast Video Cataloger process"))?;
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_fails_until_first_dropped() {
        let dir = std::env::temp_dir().join(format!("fvc_lock_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cat = dir.join("lock_test.fvc");
        let first = lock(&cat).unwrap();
        let err = lock(&cat).err().unwrap().to_string();
        assert_eq!(err, "Catalog is open in another Fast Video Cataloger process");
        drop(first);
        assert!(lock(&cat).is_ok());
    }
}
