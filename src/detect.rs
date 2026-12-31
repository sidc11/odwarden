//! Finds Odoo on this computer and the modules of a repository, for `odwarden
//! init` and `odwarden doctor`. It only looks at names and small text files, and
//! runs nothing.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;

use crate::config::SUPPORTED_ODOO;
use crate::git::{self, Repo};
use crate::index::MANIFEST;

/// How many folders below one with "odoo" in its name are searched, as in
/// `odoo/20/odoo`.
const DEPTH: usize = 2;
/// Folders in the home folder where people keep source code.
const CODE_FOLDERS: [&str; 9] = [
    "src",
    "code",
    "dev",
    "git",
    "work",
    "Work",
    "projects",
    "Projects",
    "workspace",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Odoo {
    /// The folder with `odoo/release.py`.
    pub path: PathBuf,
    /// Such as `20.0`.
    pub version: String,
}

impl Odoo {
    pub fn at(path: &Path) -> Option<Self> {
        static VERSION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?m)^version_info\s*=\s*\(\s*['"]?([\w~]+)['"]?\s*,\s*(\d+)"#)
                .expect("the pattern is valid")
        });
        let text = fs::read_to_string(path.join("odoo/release.py")).ok()?;
        let found = VERSION.captures(&text)?;
        Some(Self {
            path: path.canonicalize().ok()?,
            version: format!("{}.{}", &found[1], &found[2]),
        })
    }

    pub fn is_supported(&self) -> bool {
        self.version == SUPPORTED_ODOO
    }

    /// The folder with the modules of Odoo Enterprise, next to this source or in
    /// the settings of a server that uses it.
    pub fn enterprise(&self, root: &Path) -> Option<PathBuf> {
        let is_enterprise = |path: &PathBuf| path.join("web_enterprise").join(MANIFEST).is_file();
        let parent = self.path.parent()?;
        let mut near: Vec<PathBuf> = folders(parent)
            .filter(|path| name(path).contains("enterprise"))
            .collect();
        near.sort();
        near.into_iter()
            .chain(self.other_folders(root))
            .find(is_enterprise)
            .and_then(|path| path.canonicalize().ok())
    }

    /// Module folders from the settings of servers that use this source.
    fn other_folders(&self, root: &Path) -> Vec<PathBuf> {
        let near = [&self.path, self.path.parent().unwrap_or(&self.path)];
        let near = near.into_iter().map(|folder| folder.join("odoo.conf"));
        let mut found = Vec::new();
        for file in near.chain(settings_files(root)) {
            let paths = addons_path(&file);
            let own = |path: &PathBuf| {
                path.canonicalize()
                    .is_ok_and(|path| path.starts_with(&self.path))
            };
            if paths.iter().any(own) {
                found.extend(paths.into_iter().filter(|path| !own(path)));
            }
        }
        found
    }
}

/// Every Odoo source that is easy to find, the best one first.
pub fn odoo(root: &Path) -> Vec<Odoo> {
    let mut found = Vec::new();
    // What a server on this computer uses is the best guess.
    for file in settings_files(root) {
        for path in addons_path(&file) {
            // `<odoo>/addons` or `<odoo>/odoo/addons`.
            found.extend(path.ancestors().skip(1).take(2).filter_map(Odoo::at));
        }
    }
    for folder in root.ancestors() {
        found.extend(Odoo::at(folder));
        look_in(folder, &mut found);
    }
    if let Some(home) = std::env::home_dir() {
        look_in(&home, &mut found);
        for name in CODE_FOLDERS {
            look_in(&home.join(name), &mut found);
        }
    }
    look_in(Path::new("/opt"), &mut found);
    // The packages for Debian and Ubuntu.
    found.extend(Odoo::at(Path::new("/usr/lib/python3/dist-packages")));
    let mut seen = HashSet::new();
    found.retain(|odoo| seen.insert(odoo.path.clone()));
    // Keeps the order of those that are equally good.
    found.sort_by_key(|odoo| !odoo.is_supported());
    found
}

/// Searches the folders here that have "odoo" in their name.
fn look_in(folder: &Path, found: &mut Vec<Odoo>) {
    let mut inner: Vec<PathBuf> = folders(folder)
        .filter(|path| name(path).contains("odoo"))
        .collect();
    inner.sort();
    for path in inner {
        look(&path, DEPTH, found);
    }
}

fn look(folder: &Path, depth: usize, found: &mut Vec<Odoo>) {
    if let Some(odoo) = Odoo::at(folder) {
        found.push(odoo);
    } else if depth > 0 {
        let mut inner: Vec<PathBuf> = folders(folder).collect();
        inner.sort();
        for path in inner {
            look(&path, depth - 1, found);
        }
    }
}

/// The folders in this one, without hidden ones.
fn folders(folder: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|path| !name(path).starts_with('.') && path.is_dir())
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().to_lowercase()
}

/// Settings of Odoo servers that may belong to this repository.
fn settings_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = root.ancestors().map(|at| at.join("odoo.conf")).collect();
    files.extend(std::env::home_dir().map(|home| home.join(".odoorc")));
    files.push("/etc/odoo/odoo.conf".into());
    files
}

/// Only this one setting is read: the file also has passwords.
fn addons_path(file: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(file).unwrap_or_default();
    let value = text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == "addons_path").then_some(value)
    });
    let paths = value.unwrap_or_default().split(',').map(str::trim);
    paths
        .filter(|path| path.starts_with('/'))
        .map(PathBuf::from)
        .collect()
}

/// The modules of a repository.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Modules {
    pub count: usize,
    /// Folders with modules, relative to the repository.
    pub folders: Vec<PathBuf>,
    /// The Odoo version that most manifests name.
    pub version: Option<String>,
}

/// Finds the modules in the files that Git knows or would add. A copy of Odoo in
/// the repository does not count.
pub fn modules(repo: &Repo, odoo: Option<&Path>) -> Result<Modules> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"['"]version['"]\s*:\s*['"](\d+\.\d+)\.\d+\.\d+"#)
            .expect("the pattern is valid")
    });
    let root = repo.root.canonicalize()?;
    let odoo = odoo.and_then(|odoo| odoo.strip_prefix(&root).ok());
    let output = repo.git([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        &format!(":(glob)**/{MANIFEST}"),
    ])?;
    let all: BTreeSet<PathBuf> = git::paths(&output)
        .filter(|path| !odoo.is_some_and(|odoo| path.starts_with(odoo)))
        .filter(|path| repo.root.join(path).is_file())
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect();
    let mut found = Modules::default();
    let mut folders = BTreeSet::new();
    let mut versions: BTreeMap<String, usize> = BTreeMap::new();
    for module in &all {
        // A manifest in a module, for example in its tests, is no module.
        if module.ancestors().skip(1).any(|outer| all.contains(outer)) {
            continue;
        }
        found.count += 1;
        // A repository that is one module has no folder of its own around it.
        let folder = module.parent().unwrap_or(module);
        folders.insert(if folder.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            folder.to_path_buf()
        });
        let text = fs::read_to_string(repo.root.join(module).join(MANIFEST)).unwrap_or_default();
        if let Some(version) = VERSION.captures(&text) {
            *versions.entry(version[1].to_owned()).or_default() += 1;
        }
    }
    found.folders = folders.into_iter().collect();
    let most = versions.into_iter().max_by_key(|(_, count)| *count);
    found.version = most.map(|(version, _)| version);
    Ok(found)
}

/// Folders near the repository that have some of these modules, for a hint what
/// to add to the settings.
pub fn folders_with(
    root: &Path,
    odoo: Option<&Odoo>,
    wanted: &BTreeSet<&str>,
) -> BTreeMap<PathBuf, Vec<String>> {
    let mut places: Vec<PathBuf> = odoo
        .iter()
        .flat_map(|odoo| odoo.other_folders(root))
        .collect();
    let near = odoo.and_then(|odoo| odoo.path.parent());
    for parent in root.parent().into_iter().chain(near) {
        for folder in folders(parent) {
            places.extend(folders(&folder));
            places.push(folder);
        }
    }
    let mut found = BTreeMap::new();
    let mut left = wanted.clone();
    for place in places {
        let Ok(place) = place.canonicalize() else {
            continue;
        };
        let has = |module: &&&str| place.join(module).join(MANIFEST).is_file();
        let here: Vec<&str> = left.iter().filter(has).copied().collect();
        if !here.is_empty() {
            left.retain(|module| !here.contains(module));
            found.insert(place, here.into_iter().map(ToOwned::to_owned).collect());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(path: &Path, version: &str) {
        fs::create_dir_all(path.join("odoo")).unwrap();
        fs::create_dir_all(path.join("addons")).unwrap();
        let text = format!("RELEASE = 1\nversion_info = ({version}, FINAL, 0, '')\n");
        fs::write(path.join("odoo/release.py"), text).unwrap();
    }

    #[test]
    fn the_supported_version_comes_first() {
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let root = top.join("projects/shop");
        fs::create_dir_all(&root).unwrap();
        source(&top.join("odoo/17/odoo"), "17, 0, 0");
        source(&top.join("odoo/20/odoo"), "20, 0, 0");
        source(&top.join("odoo/master"), "'saas~20', 1, 0");
        let found = odoo(&root);
        let of = |version: &str| {
            let mut all = found.iter().filter(|odoo| odoo.path.starts_with(&top));
            all.position(|odoo| odoo.version == version)
        };
        assert_eq!(of("20.0"), Some(0), "{found:?}");
        assert!(of("17.0").is_some() && of("saas~20.1").is_some());
    }

    #[test]
    fn enterprise_is_found_next_to_odoo_or_in_the_settings_of_a_server() {
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        source(&top.join("odoo"), "20, 0, 0");
        let odoo = Odoo::at(&top.join("odoo")).unwrap();
        let root = top.join("repo");
        assert_eq!(odoo.enterprise(&root), None);
        let elsewhere = top.join("paid/addons");
        fs::create_dir_all(elsewhere.join("web_enterprise")).unwrap();
        fs::write(elsewhere.join("web_enterprise").join(MANIFEST), "{}").unwrap();
        let settings = format!(
            "[options]\ndb_password = x\naddons_path = {}, {}\n",
            top.join("odoo/addons").display(),
            elsewhere.display()
        );
        fs::write(top.join("odoo.conf"), settings).unwrap();
        assert_eq!(odoo.enterprise(&root), Some(elsewhere));
        let near = top.join("enterprise");
        fs::create_dir_all(near.join("web_enterprise")).unwrap();
        fs::write(near.join("web_enterprise").join(MANIFEST), "{}").unwrap();
        assert_eq!(odoo.enterprise(&root), Some(near.clone()));
        let wanted = BTreeSet::from(["web_enterprise", "nowhere"]);
        let found = folders_with(&root, Some(&odoo), &wanted);
        assert_eq!(found.values().next().unwrap(), &["web_enterprise"]);
    }
}
