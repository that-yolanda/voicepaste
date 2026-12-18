//! Durable file operations for upgrades: files that hold credentials are
//! created private, every step is flushed before the next one relies on it,
//! and nothing that already exists is overwritten.
//!
//! Accepted risk: Windows has no portable directory flush and `rename` there is
//! not write-through, so a power loss right after a step may lose its rename or
//! unlink. Interrupted processes are covered; power-loss ordering on Windows is
//! not.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Write `bytes` over `path` and flush the file through the same handle.
pub(super) fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Flush a file another handle wrote. Windows flushes only through a handle
/// opened for writing, so the file is reopened that way, without truncating.
pub(super) fn sync_file(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

/// Flush a directory's entries, so a created or renamed file survives a power
/// loss. Windows has no portable equivalent; its rename is already durable
/// enough for the files flushed before it.
pub(super) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// A new file only this user can read, failing when the name is taken.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("."))
}

/// `<stem>.<ext>`, then `<stem>.1.<ext>`, `<stem>.2.<ext>` and so on.
fn numbered(dir: &Path, stem: &str, ext: &str, number: usize) -> PathBuf {
    if number == 0 {
        dir.join(format!("{stem}.{ext}"))
    } else {
        dir.join(format!("{stem}.{number}.{ext}"))
    }
}

/// Replace `path` atomically: write a private sibling of its own, flush it,
/// rename it over `path` and flush the directory.
pub(super) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = parent(path);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let pid = std::process::id();
    let (staging, mut file) = (0..)
        .map(|n| dir.join(format!("{name}.upgrade-{pid}-{n}.tmp")))
        .find_map(|staging| match create_private(&staging) {
            Ok(file) => Some(Ok((staging, file))),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
            Err(error) => Some(Err(error)),
        })
        .expect("the range is unbounded")?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(&staging, path)) {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    sync_dir(dir)
}

/// Keep `bytes` as a new numbered file `<stem>.<ext>` in `dir`. A file that
/// already holds the same bytes is reused, after flushing it; one with other
/// contents is never touched.
pub(super) fn keep_copy(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    for number in 0.. {
        let path = numbered(dir, stem, ext, number);
        match create_private(&path) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                file.sync_all()?;
                sync_dir(dir)?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&path)? == bytes {
                    sync_file(&path)?;
                    sync_dir(dir)?;
                    return Ok(path);
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("the range is unbounded")
}

/// Move `path` to a new numbered name `<stem>.<ext>` beside it without ever
/// replacing a file: a hard link fails when the name is taken. The source is
/// removed only once the archive is on disk. An archive that already holds the
/// same bytes stands for an earlier, interrupted attempt.
pub(super) fn archive(path: &Path, stem: &str, ext: &str) -> io::Result<PathBuf> {
    let dir = parent(path);
    for number in 0.. {
        let target = numbered(dir, stem, ext, number);
        match fs::hard_link(path, &target) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&target)? != fs::read(path)? {
                    continue;
                }
                sync_file(&target)?;
            }
            Err(error) => return Err(error),
        }
        sync_dir(dir)?;
        fs::remove_file(path)?;
        sync_dir(dir)?;
        return Ok(target);
    }
    unreachable!("the range is unbounded")
}
