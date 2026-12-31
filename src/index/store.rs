//! Reads the files of the index and remembers the result, so that the next
//! check only reads what changed. One file per folder with modules, in the
//! user's cache folder.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, DirBuilder, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{
    Facts, MANIFEST, Module, Origin, Source, Stamp, data, is_relevant, is_skipped, python,
};
use crate::git::Repo;

/// Changes when the content of the index changes; older files are ignored.
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-index-8");
/// Larger files are generated; reading them would delay a commit.
const MAX_SIZE: u64 = 10 * 1024 * 1024;

#[derive(Default)]
pub struct Found {
    pub modules: BTreeMap<String, Module>,
    pub files: usize,
    pub updated: usize,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    module: String,
    path: String,
    stamp: Stamp,
    facts: Facts,
}

/// Reads the sources, using the saved result for those that did not change.
pub fn update(name: &str, sources: impl FnOnce() -> Vec<Source>, repo: &Repo) -> Result<Found> {
    let file = cache_file(name);
    let (saved, sources) = std::thread::scope(|scope| {
        let saved = scope.spawn(|| file.as_deref().map(load).unwrap_or_default());
        let sources = sources();
        (saved.join().unwrap_or_default(), sources)
    });
    let count = saved.len();
    let mut saved: HashMap<(String, String), Entry> = saved
        .into_iter()
        .map(|entry| ((entry.module.clone(), entry.path.clone()), entry))
        .collect();
    let mut entries = Vec::with_capacity(sources.len());
    let mut changed = Vec::new();
    for source in sources {
        let key = (source.module.clone(), source.path.clone());
        match saved.remove(&key) {
            Some(entry) if entry.stamp == source.stamp => entries.push(entry),
            _ => changed.push(source),
        }
    }
    let updated = changed.len();
    if updated > 0 {
        entries.extend(read_all(changed, repo)?);
    }
    if (updated > 0 || entries.len() != count)
        && let Some(file) = &file
    {
        // Without a saved index the next check is slower, but not wrong.
        let _ = save(file, &entries);
    }
    let mut found = Found {
        files: entries.len(),
        updated,
        ..Found::default()
    };
    for entry in entries {
        let module = found.modules.entry(entry.module).or_default();
        module.files.insert(entry.path, entry.facts);
    }
    Ok(found)
}

pub fn forget(name: &str) {
    if let Some(file) = cache_file(name) {
        let _ = fs::remove_file(file);
    }
}

fn read_all(sources: Vec<Source>, repo: &Repo) -> Result<Vec<Entry>> {
    let ids: Vec<&str> = sources
        .iter()
        .filter_map(|source| match &source.origin {
            Origin::Git(id) => Some(id.as_str()),
            Origin::Disk(_) => None,
        })
        .collect();
    let blobs = repo.read_blobs(&ids, MAX_SIZE)?;
    let next = AtomicUsize::new(0);
    let entries = Mutex::new(Vec::with_capacity(sources.len()));
    let work = || {
        let mut own = Vec::new();
        while let Some(source) = sources.get(next.fetch_add(1, Ordering::Relaxed)) {
            let content = match &source.origin {
                Origin::Git(id) => blobs.get(id).cloned(),
                Origin::Disk(path) => fs::read(path).ok(),
            };
            own.push(Entry {
                module: source.module.clone(),
                path: source.path.clone(),
                stamp: source.stamp.clone(),
                facts: facts(source, content.as_deref()),
            });
        }
        entries.lock().expect("no reader panics").extend(own);
    };
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..threads.min(sources.len()) {
            // The parsers call themselves for nested code.
            std::thread::Builder::new()
                .stack_size(256 * 1024 * 1024)
                .spawn_scoped(scope, work)?;
        }
        Ok(())
    })?;
    Ok(entries.into_inner().expect("no reader panics"))
}

/// `None`, or text in another encoding: the file exists, but cannot be read.
fn facts(source: &Source, content: Option<&[u8]>) -> Facts {
    let text = content.and_then(|content| std::str::from_utf8(content).ok());
    let path = source.path.as_str();
    if path == MANIFEST {
        Facts::Manifest(data::manifest(text.unwrap_or("(")))
    } else if path.ends_with(".py") {
        Facts::Python(python::read(&source.module, path, text.unwrap_or("(")))
    } else if path.ends_with(".xml") {
        Facts::Data(data::xml(&source.module, text.unwrap_or("<")))
    } else {
        Facts::Data(text.map_or_else(
            || data::DataFile {
                broken: true,
                ..data::DataFile::default()
            },
            |text| data::csv(&source.module, path, text),
        ))
    }
}

/// The files of all modules in a folder.
pub fn on_disk(folder: &Path) -> Vec<Source> {
    let modules: Vec<(String, PathBuf)> = children(folder)
        .filter(|(_, path)| path.join(MANIFEST).is_file())
        .collect();
    let next = AtomicUsize::new(0);
    let sources = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from) {
            scope.spawn(|| {
                let mut own = Vec::new();
                while let Some((name, path)) = modules.get(next.fetch_add(1, Ordering::Relaxed)) {
                    walk(name, path, &mut own);
                }
                sources.lock().expect("no reader panics").extend(own);
            });
        }
    });
    sources.into_inner().expect("no reader panics")
}

fn walk(module: &str, root: &Path, sources: &mut Vec<Source>) {
    let mut todo = vec![(String::new(), root.to_path_buf())];
    while let Some((prefix, folder)) = todo.pop() {
        for (name, path) in children(&folder) {
            let inner = format!("{prefix}{name}");
            if is_relevant(&inner) {
                sources.extend(disk_source(module.to_owned(), inner, path));
            } else if !name.contains('.') && !is_skipped(&name) && path.is_dir() {
                todo.push((format!("{inner}/"), path));
            }
        }
    }
}

fn children(folder: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
}

pub fn disk_source(module: String, path: String, full: PathBuf) -> Option<Source> {
    let data = fs::metadata(&full).ok().filter(fs::Metadata::is_file)?;
    // The change time also notices a file that was replaced by an older one.
    let time = (
        data.mtime(),
        data.mtime_nsec(),
        data.ctime(),
        data.ctime_nsec(),
    );
    Some(Source {
        module,
        path,
        stamp: Stamp(hash(&time), data.len()),
        origin: Origin::Disk(full),
    })
}

/// The first half of an object id is more than enough to tell versions apart.
pub fn object_stamp(id: &str) -> Stamp {
    let part = |from: usize| {
        let digits = id.get(from..from + 16).unwrap_or_default();
        u64::from_str_radix(digits, 16).unwrap_or_default()
    };
    Stamp(part(0), part(16))
}

fn hash(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Everything in it can be made again.
pub fn cache_folder() -> Option<PathBuf> {
    let absolute = |name: &str| {
        let path = PathBuf::from(std::env::var_os(name)?);
        path.is_absolute().then_some(path)
    };
    let folder = absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?;
    Some(folder.join("odwarden"))
}

fn cache_file(name: &str) -> Option<PathBuf> {
    Some(cache_folder()?.join(format!("index/{:016x}.bin", hash(&name))))
}

/// An unreadable or outdated file counts as empty.
fn load(file: &Path) -> Vec<Entry> {
    let content = fs::read(file).unwrap_or_default();
    let Ok((version, rest)) = postcard::take_from_bytes::<&str>(&content) else {
        return Vec::new();
    };
    if version != VERSION {
        return Vec::new();
    }
    postcard::from_bytes(rest).unwrap_or_default()
}

/// Names come from private code, so only the user may read them. The file is
/// replaced in one step, because two checks can run at the same time.
fn save(file: &Path, entries: &[Entry]) -> Result<()> {
    let folder = file.parent().expect("the file is in a folder");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut content = postcard::to_stdvec(VERSION)?;
    content.extend(postcard::to_stdvec(entries)?);
    let written = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|mut out| out.write_all(&content))
        .and_then(|()| fs::rename(&temporary, file));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    Ok(written?)
}
