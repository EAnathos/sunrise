//! Protect prepared roots while the game or resource readers retain them.
use super::*;
use sunrise_assets::resource_source::ResourceSource;
type Pin = (PathBuf, Box<dyn Fn() -> bool + Send + Sync>);
static PINS: std::sync::Mutex<Vec<Pin>> = std::sync::Mutex::new(Vec::new());

/// Keep a root protected from pruning until the final token clone is dropped.
pub fn retain_root(path: &Path) -> std::sync::Arc<()> {
    let token = std::sync::Arc::new(());
    let weak = std::sync::Arc::downgrade(&token);
    register(path, Box::new(move || weak.strong_count() != 0));
    token
}
pub(super) fn retain_source(path: &Path, source: &ResourceSource) {
    register(path, Box::new(source.liveness()));
}
fn register(path: &Path, alive: Box<dyn Fn() -> bool + Send + Sync>) {
    PINS.lock().unwrap().push((path.to_owned(), alive));
}
fn protected(path: &Path) -> bool {
    let mut pins = PINS.lock().unwrap();
    pins.retain(|(_, alive)| alive());
    pins.iter().any(|(root, _)| root == path)
}

pub(super) struct StagingRoot(pub(super) PathBuf);
impl Drop for StagingRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Under the roots lock, remove proved-stale stamped roots other than the current candidate.
/// Game tokens and resource sources keep this process's readers protected.
/// A successful new build can also migrate the old single-root layout.
pub(super) fn prune_roots(roots: &Path, current: &Path, migrate_legacy: bool) {
    let Ok(entries) = fs::read_dir(roots) else {
        return;
    };
    let old_layout = migrate_legacy && roots.join(STAMP).exists();
    let now = std::time::SystemTime::now();
    let old = |meta: fs::Metadata| {
        meta.is_file()
            && meta
                .modified()
                .is_ok_and(|time| now.duration_since(time).is_ok_and(|age| age > KEEP_ROOTS))
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == current || protected(&path) {
            continue;
        }
        let name = entry.file_name();
        let is_root = name.len() == ROOT_NAME
            && name.as_encoded_bytes().iter().all(u8::is_ascii_hexdigit)
            && path.is_dir();
        if is_root {
            // Both the build and any later use must be proved old. A missing stamp,
            // future mtime, indeterminate metadata or linked directory is not proof.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir())
                || !fs::symlink_metadata(path.join(STAMP)).is_ok_and(old)
            {
                continue;
            }
            let unused = match fs::symlink_metadata(used_path(&path)) {
                Ok(meta) => old(meta),
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            };
            if !unused {
                continue;
            }
        } else if !old_layout || name == ROOTS_LOCK {
            // Only the old single root's files and folders, never the lock itself.
            continue;
        }
        let removed = match path.is_dir() {
            true => fs::remove_dir_all(&path).inspect(|_| {
                let _ = fs::remove_file(used_path(&path));
            }),
            false => fs::remove_file(&path),
        };
        if let Err(e) = removed {
            log::warn!(
                "Sunrise: an old mod content root stays: {}: {e}",
                path.display()
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_and_retained_readers_protect_stale_roots_until_both_release() {
        let scratch = tempfile::tempdir().unwrap();
        let old = scratch.path().join("0123456789abcdef");
        fs::create_dir(&old).unwrap();
        fs::File::create(old.join(STAMP))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - 2 * KEEP_ROOTS)
            .unwrap();
        let token = retain_root(&old);
        let source = ResourceSource::directory(old.clone());
        retain_source(&old, &source);
        let current = scratch.path().join("fedcba9876543210");
        prune_roots(scratch.path(), &current, false);
        assert!(old.is_dir());
        drop(token);
        prune_roots(scratch.path(), &current, false);
        assert!(old.is_dir());
        drop(source);
        prune_roots(scratch.path(), &current, false);
        assert!(!old.exists());
    }
    #[test]
    fn unsuccessful_staging_is_removed_but_previous_root_survives() {
        let scratch = tempfile::tempdir().unwrap();
        let old = scratch.path().join("old");
        fs::create_dir(&old).unwrap();
        let stage = scratch.path().join("candidate-tables");
        let failure = || -> Result<()> {
            let _stage = StagingRoot(stage.clone());
            fs::create_dir(&stage)?;
            fs::write(stage.join("partial.json"), b"{}")?;
            Err("handler refused".into())
        };
        assert!(failure().is_err());
        assert!(!stage.exists());
        assert!(old.exists());
    }
}
