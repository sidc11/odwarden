//! Writing files so that nobody ever sees half of one.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use anyhow::{Context, Result};

/// The permissions of a file that exists.
pub fn mode(path: &Path) -> Option<u32> {
    Some(fs::metadata(path).ok()?.permissions().mode() & 0o7777)
}

/// Replaces a file in one step, or creates it. A link is replaced by the file;
/// what it points to does not change.
pub fn replace(path: &Path, content: &[u8], mode: u32) -> Result<()> {
    let mut name = OsString::from(".");
    name.push(path.file_name().context("the file has no name")?);
    name.push(format!(".odwarden-{}", std::process::id()));
    let temporary = path.with_file_name(name);
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(content)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.with_context(|| format!("cannot write {}", path.display()))
}
