//! Copies of the repository in a temporary folder. Nothing in the repository
//! itself changes, and links are left out.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use crate::ai::prompt;
use crate::checks::secrets;
use crate::git::Repo;
use crate::git::snapshot::{Listed, Scope, is_text, list_versions, tree};
use crate::policy::identity::digest;
use crate::rules::mapping;

/// Larger files are data and would only fill the disk.
const MAX_SIZE: u64 = 1024 * 1024;
const MAX_SIZE_OF_ALL: u64 = 10 * 1024 * 1024 * 1024;
/// Files that are read at the same time.
const GROUP: usize = 1000;

/// The files that the AI may read and search: code that Git knows, in the
/// version under review, without files that have a secret and with every value
/// hidden that looks like a password. Returns a fingerprint of the content.
pub fn for_review(repo: &Repo, scope: &Scope, folder: &Path) -> Result<String> {
    let mut files = list_versions(repo, scope)?;
    files.retain(|file| mapping::is_reviewed(&file.path));
    let mut parts: Vec<Vec<u8>> = Vec::new();
    write(repo, &files, MAX_SIZE, folder, |path, content| {
        if !is_text(&content) || secrets::is_in(&content) {
            return None;
        }
        let text = String::from_utf8_lossy(&content);
        let lines = text.lines().map(|line| prompt::show(path, line) + "\n");
        let shown = lines.collect::<String>().into_bytes();
        parts.push(digest([path.as_os_str().as_encoded_bytes(), &shown]).into());
        Some(shown)
    })?;
    Ok(digest(parts))
}

/// Everything in a commit, unchanged.
pub fn commit(repo: &Repo, revision: &str, folder: &Path) -> Result<()> {
    let files = tree(repo, revision)?;
    write(repo, &files, MAX_SIZE_OF_ALL, folder, |_, content| {
        Some(content)
    })
}

/// `change` gets every file and decides what is written.
fn write(
    repo: &Repo,
    files: &[Listed],
    max_size: u64,
    folder: &Path,
    mut change: impl FnMut(&Path, Vec<u8>) -> Option<Vec<u8>>,
) -> Result<()> {
    for group in files.chunks(GROUP) {
        let ids: Vec<&str> = group.iter().filter_map(|f| f.object.as_deref()).collect();
        let blobs = repo.read_blobs(&ids, max_size)?;
        for file in group {
            let content = match &file.object {
                Some(id) => blobs.get(id).cloned(),
                None => read(&repo.root.join(&file.path), max_size),
            };
            let Some(content) = content.and_then(|content| change(&file.path, content)) else {
                continue;
            };
            let target = folder.join(&file.path);
            fs::create_dir_all(target.parent().context("a file is in a folder")?)?;
            fs::write(&target, content)
                .with_context(|| format!("cannot write {}", target.display()))?;
        }
    }
    Ok(())
}

fn read(path: &Path, max_size: u64) -> Option<Vec<u8>> {
    let data = path.symlink_metadata().ok()?;
    (data.is_file() && data.len() <= max_size)
        .then(|| fs::read(path).ok())
        .flatten()
}
