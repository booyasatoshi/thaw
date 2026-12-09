//! Canonical paths for controller state, with legacy files moved before use.

use std::io;
use std::path::Path;
use std::sync::OnceLock;

pub(crate) struct StatePath {
    canonical: &'static str,
    legacy: &'static str,
    selected: OnceLock<&'static str>,
}

impl StatePath {
    const fn new(canonical: &'static str, legacy: &'static str) -> Self {
        Self { canonical, legacy, selected: OnceLock::new() }
    }

    /// Existing canonical entries win, including dangling symlinks. If a
    /// move fails, keep using the old path instead of resetting its state.
    pub(crate) fn path(&self) -> &'static str {
        self.selected.get_or_init(|| self.resolve())
    }

    fn resolve(&self) -> &'static str {
        match std::fs::symlink_metadata(self.canonical) {
            Ok(_) => {
                self.archive_legacy();
                return self.canonical;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                crate::logf!("state: cannot inspect {}: {error}", self.canonical);
                return self.canonical;
            }
        }
        match std::fs::symlink_metadata(self.legacy) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return self.canonical,
            Err(error) => {
                crate::logf!("state: cannot inspect {}: {error}", self.legacy);
                return self.legacy;
            }
        }
        match move_without_replacing(Path::new(self.legacy), Path::new(self.canonical)) {
            Ok(()) => {
                if let Some(parent) = Path::new(self.canonical).parent() {
                    if let Err(error) = std::fs::File::open(parent).and_then(|directory| directory.sync_all()) {
                        crate::logf!("state: cannot sync {}: {error}", parent.display());
                    }
                }
                self.canonical
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.archive_legacy();
                self.canonical
            }
            Err(error)
                if error.kind() == io::ErrorKind::NotFound && std::fs::symlink_metadata(self.canonical).is_ok() =>
            {
                self.canonical
            }
            Err(error) => {
                crate::logf!("state: keeping {} after migration failed: {error}", self.legacy);
                self.legacy
            }
        }
    }

    /// Keep conflicting older data out of the active legacy location: a
    /// deleted canonical marker must not be restored on the next startup.
    fn archive_legacy(&self) {
        match std::fs::symlink_metadata(self.legacy) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(error) => {
                crate::logf!("state: cannot inspect {}: {error}", self.legacy);
                return;
            }
        }
        for suffix in 0..100 {
            let archive = if suffix == 0 {
                format!("{}.legacy", self.canonical)
            } else {
                format!("{}.legacy.{suffix}", self.canonical)
            };
            match move_without_replacing(Path::new(self.legacy), Path::new(&archive)) {
                Ok(()) => return,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    crate::logf!("state: cannot archive {}: {error}", self.legacy);
                    return;
                }
            }
        }
        crate::logf!("state: cannot archive {}: too many existing archives", self.legacy);
    }
}

fn move_without_replacing(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let source_name = std::ffi::CString::new(source.as_os_str().as_bytes())?;
        let destination_name = std::ffi::CString::new(destination.as_os_str().as_bytes())?;
        // Use the syscall directly: the thermostat's libc predates renameat2.
        // RENAME_NOREPLACE also handles directories without a collision race.
        let result = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                source_name.as_ptr(),
                libc::AT_FDCWD,
                destination_name.as_ptr(),
                1u32,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL)) {
            return Err(error);
        }
    }
    // Older kernels can still move regular state files without overwriting
    // the destination. Directories remain at their legacy path if unsupported.
    std::fs::hard_link(source, destination)?;
    if let Err(error) = std::fs::remove_file(source) {
        crate::logf!("state: migrated {}, retaining its old link: {error}", source.display());
    }
    Ok(())
}

pub(crate) static NEST_DIAL: StatePath = StatePath::new("/media/data/thaw-nest-dial", "/media/data/fledge-nest-dial");
pub(crate) static THEME: StatePath = StatePath::new("/media/data/thaw-theme", "/media/data/fledge-theme");
pub(crate) static THEME_PENDING: StatePath =
    StatePath::new("/media/data/thaw-theme.pending", "/media/data/fledge-theme.pending");
pub(crate) static NO_ZOOM: StatePath = StatePath::new("/media/data/thaw-no-zoom", "/media/data/fledge-no-zoom");
pub(crate) static FOCUS: StatePath = StatePath::new("/media/data/thaw-focus", "/media/data/fledge-focus");
pub(crate) static BOOTS: StatePath = StatePath::new("/media/data/thaw-boots", "/media/data/fledge-boots");
pub(crate) static ARTWORK: StatePath = StatePath::new("/media/data/thaw-artwork", "/media/data/fledge-artwork");

/// Resolve state before any controller or health worker starts. Accessors
/// also resolve lazily, so alternate entrypoints retain the same migration.
pub(crate) fn migrate() {
    for state in [&NEST_DIAL, &THEME, &THEME_PENDING, &NO_ZOOM, &FOCUS, &BOOTS, &ARTWORK] {
        state.path();
    }
}
