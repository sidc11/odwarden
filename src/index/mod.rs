//! What exists in Odoo and in the user's modules: models, fields, XML ids and
//! dependencies. Checks look names up here and never read a file themselves.
//!
//! Modules of the repository are read in the same version as the code under
//! review, so from the Git index for a commit. All others are read from disk.

pub mod ast;
pub mod data;
pub mod python;
pub mod registry;
mod store;
pub mod suggest;

pub use store::cache_folder;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{Listed, Scope, list_versions};

use data::{DataFile, Manifest};
use python::PythonFile;

pub const MANIFEST: &str = "__manifest__.py";

pub struct Index {
    /// By name. Like Odoo, the first folder that has a module wins.
    pub modules: HashMap<String, Module>,
    /// Folders of the modules in this repository, relative to its root.
    own: BTreeMap<PathBuf, String>,
    pub stats: Stats,
}

#[derive(Debug, Default)]
pub struct Stats {
    pub files: usize,
    /// Files that were new or changed since the last time.
    pub updated: usize,
}

#[derive(Default)]
pub struct Module {
    /// By path relative to the folder of the module.
    pub files: BTreeMap<String, Facts>,
}

/// What one file defines.
#[derive(Debug, Serialize, Deserialize)]
pub enum Facts {
    Manifest(Manifest),
    Python(PythonFile),
    Data(DataFile),
}

impl Module {
    pub fn manifest(&self) -> Option<&Manifest> {
        match self.files.get(MANIFEST) {
            Some(Facts::Manifest(manifest)) => Some(manifest),
            _ => None,
        }
    }

    pub fn python(&self) -> impl Iterator<Item = &PythonFile> {
        self.files.values().filter_map(|facts| match facts {
            Facts::Python(file) => Some(file),
            _ => None,
        })
    }

    pub fn data(&self) -> impl Iterator<Item = &DataFile> {
        self.files.values().filter_map(|facts| match facts {
            Facts::Data(file) => Some(file),
            _ => None,
        })
    }

    /// Whether a file could not be read, so that names may be missing.
    fn is_broken(&self) -> bool {
        // Odoo does not read data files that are not in the manifest.
        let is_broken =
            |path: &String| matches!(self.files.get(path), Some(Facts::Data(file)) if file.broken);
        self.manifest()
            .is_none_or(|manifest| manifest.broken || manifest.data.iter().any(is_broken))
            || self.python().any(|file| file.broken)
    }
}

/// Identifies a version of a file: its Git object, or its time and size.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp(u64, u64);

/// A file that belongs in the index.
struct Source {
    module: String,
    /// Relative to the folder of the module.
    path: String,
    stamp: Stamp,
    origin: Origin,
}

enum Origin {
    Disk(PathBuf),
    Git(String),
}

impl Index {
    /// Reads all modules. Only files that changed since the last time are parsed.
    pub fn load(repo: &Repo, config: &Config, scope: &Scope) -> Result<Self> {
        let mut index = Self {
            modules: HashMap::new(),
            own: BTreeMap::new(),
            stats: Stats::default(),
        };
        let (own, sources) = own_modules(repo, scope)?;
        let kind = match scope {
            Scope::Staged | Scope::Base(_) => "git",
            Scope::Working | Scope::Files(_) | Scope::Module(_) => "disk",
        };
        index.own = own;
        let mut folders = config.module_folders(&repo.root);
        // Folders of this repository are read by Git, unless it does not track
        // them, such as a submodule.
        folders.retain(|folder| {
            let inside = folder.strip_prefix(&repo.root);
            !inside.is_ok_and(|path| index.own.keys().any(|own| own.starts_with(path)))
        });
        let name = saved_name(kind, repo);
        let found = std::thread::scope(|scope| {
            let read = |folder: &PathBuf| {
                store::update(&folder.to_string_lossy(), || store::on_disk(folder), repo)
            };
            let others: Vec<_> = folders
                .iter()
                .map(|folder| scope.spawn(move || read(folder)))
                .collect();
            let mut found = vec![store::update(&name, || sources, repo)];
            found.extend(others.into_iter().map(|other| {
                other
                    .join()
                    .unwrap_or_else(|_| Err(anyhow!("the index could not be read")))
            }));
            found
        });
        // In the order of the folders: the first one that has a module wins.
        for part in found {
            index.add(part?);
        }
        Ok(index)
    }

    /// Deletes what was saved about a temporary repository.
    pub fn forget(repo: &Repo) {
        for kind in ["git", "disk"] {
            store::forget(&saved_name(kind, repo));
        }
    }

    /// The modules of this repository.
    pub fn own_modules(&self) -> impl Iterator<Item = &str> {
        let names = self.own.values().map(String::as_str);
        names.filter(|name| self.modules.contains_key(*name))
    }

    fn add(&mut self, found: store::Found) {
        self.stats.files += found.files;
        self.stats.updated += found.updated;
        for (name, module) in found.modules {
            self.modules.entry(name).or_insert(module);
        }
    }

    /// The module that a file of the repository belongs to, and the path inside it.
    pub fn locate<'a>(&'a self, path: &'a Path) -> Option<(&'a str, &'a str)> {
        let folder = path
            .ancestors()
            .skip(1)
            .find(|folder| self.own.contains_key(*folder))?;
        let name = self.own.get(folder)?;
        // Missing when the files are tracked, but deleted from disk.
        self.modules.get(name)?;
        Some((name, path.strip_prefix(folder).ok()?.to_str()?))
    }
}

fn saved_name(kind: &str, repo: &Repo) -> String {
    format!("{kind}:{}", repo.root.display())
}

/// The modules of the repository and their files, in the version under review.
fn own_modules(repo: &Repo, scope: &Scope) -> Result<(BTreeMap<PathBuf, String>, Vec<Source>)> {
    let files = list_versions(repo, scope)?;
    let mut folders = BTreeMap::new();
    let mut names = BTreeSet::new();
    for file in &files {
        if file.path.file_name().is_some_and(|name| name == MANIFEST)
            && let Some(folder) = file.path.parent()
        {
            // A repository can be one module; it is then called like its folder.
            let name = folder.file_name().or_else(|| repo.root.file_name());
            let name = name.unwrap_or_default().to_string_lossy().into_owned();
            // With two modules of the same name it is not certain which one is used.
            if !names.insert(name.clone()) {
                folders.retain(|_, other| *other != name);
                continue;
            }
            folders.insert(folder.to_path_buf(), name);
        }
    }
    let mut sources = Vec::new();
    for Listed { path, object } in files {
        let folder = path.ancestors().skip(1).find(|f| folders.contains_key(*f));
        let Some((folder, inner)) = folder.and_then(|folder| {
            let inner = path.strip_prefix(folder).ok()?.to_str()?;
            is_relevant(inner).then(|| (folder, inner.to_owned()))
        }) else {
            continue;
        };
        let module = folders[folder].clone();
        let source = match object {
            Some(id) => Some(Source {
                module,
                path: inner,
                stamp: store::object_stamp(&id),
                origin: Origin::Git(id),
            }),
            None => store::disk_source(module, inner, repo.root.join(&path)),
        };
        sources.extend(source);
    }
    Ok((folders, sources))
}

/// Files that can define names. Tests may define wrong ones on purpose, and
/// `static` holds files for the browser.
fn is_relevant(path: &str) -> bool {
    let is_known = [".py", ".xml", ".csv"]
        .iter()
        .any(|end| path.ends_with(end));
    is_known && !path.split('/').any(is_skipped)
}

fn is_skipped(folder: &str) -> bool {
    matches!(
        folder,
        "static" | "i18n" | "node_modules" | "migrations" | "upgrades" | "__pycache__"
    )
}
