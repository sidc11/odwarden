//! Code outside the change that the review needs to see: other definitions of a
//! changed method, and the places that use a changed or removed name. A small,
//! limited selection, found with the index.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::Result;
use regex::Regex;
use ruff_python_ast::Stmt;
use ruff_text_size::{Ranged, TextRange};

use super::prompt::show;
use crate::checks::{extension, is_third_party, secrets};
use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{File, Listed, Scope, Snapshot, list_versions};
use crate::index::registry::Registry;
use crate::index::{Index, MANIFEST, ast, python};
use crate::report::printable;

const MAX_DEFINITIONS: usize = 6;
const MAX_PER_METHOD: usize = 2;
const MAX_METHOD_LINES: usize = 40;
const MAX_USERS: usize = 20;
const MAX_USERS_PER_NAME: usize = 4;
const MAX_SIZE: u64 = 1024 * 1024;

/// Names that are everywhere, so that a search says nothing.
const COMMON: [&str; 24] = [
    "active",
    "amount",
    "code",
    "company_id",
    "copy",
    "create",
    "currency_id",
    "date",
    "description",
    "display_name",
    "init",
    "line_ids",
    "name",
    "note",
    "partner_id",
    "product_id",
    "read",
    "search",
    "sequence",
    "state",
    "type",
    "unlink",
    "user_id",
    "write",
];

/// A piece of code that belongs to a changed file.
pub struct Related {
    pub because: PathBuf,
    pub text: String,
}

/// A method or field of a model in the change.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Name {
    model: String,
    name: String,
    is_method: bool,
    /// It was there before the change, and is not any more.
    is_removed: bool,
}

/// A definition in a Python file.
struct Definition {
    model: String,
    name: String,
    is_method: bool,
    range: TextRange,
}

pub fn find(
    repo: &Repo,
    config: &Config,
    scope: &Scope,
    snapshot: &Snapshot,
    index: &Index,
) -> Result<Vec<Related>> {
    let mut changed: Vec<(&File, Vec<Name>)> = Vec::new();
    for file in &snapshot.files {
        if extension(&file.path) == "py" && index.locate(&file.path).is_some() {
            changed.push((file, changed_names(file)));
        }
    }
    changed.retain(|(_, names)| !names.is_empty());
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    let own = OwnFiles::load(repo, scope)?;
    let mut related = Vec::new();
    let mut definitions = 0;
    let mut users = 0;
    for (file, names) in &changed {
        let (module, _) = index.locate(&file.path).expect("only files of a module");
        let registry = Registry::new(index, module);
        for name in names
            .iter()
            .filter(|name| name.is_method && !name.is_removed)
        {
            let limit = MAX_PER_METHOD.min(MAX_DEFINITIONS - definitions);
            for text in other_definitions(name, file, &registry, &own, repo, config, limit) {
                definitions += 1;
                related.push(Related {
                    because: file.path.clone(),
                    text,
                });
            }
        }
        for name in names {
            let limit = MAX_USERS_PER_NAME.min(MAX_USERS - users);
            let found = own.users(name, snapshot, limit);
            if !found.is_empty() {
                users += found.len();
                let state = if name.is_removed {
                    "removed"
                } else {
                    "changed"
                };
                related.push(Related {
                    because: file.path.clone(),
                    text: format!(
                        "\nLines that mention `{}`, which is {state} in {}:\n{}",
                        name.name,
                        printable(&file.path.to_string_lossy()),
                        found.concat()
                    ),
                });
            }
        }
    }
    Ok(related)
}

/// The methods and fields that this change touches or removes.
fn changed_names(file: &File) -> Vec<Name> {
    let new = String::from_utf8_lossy(&file.content);
    let definitions = definitions(&new);
    let numbers = LineNumbers::new(&new);
    let mut names: BTreeSet<Name> = definitions
        .iter()
        .filter(|found| {
            let (first, last) = numbers.of(found.range);
            (first..=last).any(|line| file.is_changed(line))
        })
        .map(|found| Name {
            model: found.model.clone(),
            name: found.name.clone(),
            is_method: found.is_method,
            is_removed: false,
        })
        .collect();
    if let Some(previous) = &file.previous {
        let known: HashSet<(&str, &str)> = definitions
            .iter()
            .map(|found| (found.model.as_str(), found.name.as_str()))
            .collect();
        let old = self::definitions(&String::from_utf8_lossy(&previous.content));
        let removed = old
            .into_iter()
            .filter(|found| !known.contains(&(found.model.as_str(), found.name.as_str())));
        names.extend(removed.map(|found| Name {
            model: found.model,
            name: found.name,
            is_method: found.is_method,
            is_removed: true,
        }));
    }
    let mut names: Vec<Name> = names.into_iter().collect();
    // A removed name can break code elsewhere, so it comes first.
    names.sort_by_key(|name| !name.is_removed);
    names
}

fn definitions(source: &str) -> Vec<Definition> {
    let Ok(parsed) = ruff_python_parser::parse_module(source) else {
        return Vec::new();
    };
    let body = &parsed.syntax().body;
    let constants = python::constants(body);
    let mut found = Vec::new();
    for class in body.iter().filter_map(Stmt::as_class_def_stmt) {
        let Some(model) = python::model(class, &constants) else {
            continue;
        };
        for stmt in &class.body {
            let mut add = |name: &str, is_method| {
                found.push(Definition {
                    model: model.name.clone(),
                    name: name.to_owned(),
                    is_method,
                    range: stmt.range(),
                });
            };
            if let Stmt::FunctionDef(function) = stmt {
                add(&function.name, true);
            }
            for (name, _) in
                ast::assignments(stmt).filter(|(_, value)| ast::field_kind(value).is_some())
            {
                add(name, false);
            }
        }
    }
    found
}

/// Finds the number of a line without counting from the start every time.
struct LineNumbers {
    /// Where each line break is.
    breaks: Vec<usize>,
}

impl LineNumbers {
    fn new(source: &str) -> Self {
        let bytes = source.bytes().enumerate();
        Self {
            breaks: bytes
                .filter(|(_, byte)| *byte == b'\n')
                .map(|(at, _)| at)
                .collect(),
        }
    }

    /// First and last line, counted from 1.
    fn of(&self, range: TextRange) -> (u32, u32) {
        let line = |offset: usize| {
            let before = self.breaks.partition_point(|at| *at < offset);
            u32::try_from(before + 1).unwrap_or(u32::MAX)
        };
        (line(range.start().to_usize()), line(range.end().to_usize()))
    }
}

/// The same method of the same model in other files. First those of this
/// repository, then the dependencies, then all other modules.
fn other_definitions(
    name: &Name,
    file: &File,
    registry: &Registry,
    own: &OwnFiles,
    repo: &Repo,
    config: &Config,
    limit: usize,
) -> Vec<String> {
    let index = registry.index;
    let own_modules: BTreeSet<&str> = index.own_modules().collect();
    let mut places: Vec<(u8, &str, &str)> = Vec::new();
    for (module, content) in &index.modules {
        let order = if own_modules.contains(module.as_str()) {
            0
        } else if registry.modules.contains(module.as_str()) {
            1
        } else {
            2
        };
        for (path, facts) in &content.files {
            if let crate::index::Facts::Python(python) = facts
                && !path.split('/').any(|part| part == "tests")
                && python
                    .models
                    .iter()
                    .any(|model| model.name == name.model && model.methods.contains(&name.name))
            {
                places.push((order, module, path));
            }
        }
    }
    places.sort_unstable();
    let folders = config.module_folders(&repo.root);
    let mut found = Vec::new();
    for (order, module, path) in places {
        if found.len() >= limit {
            break;
        }
        let shown = Path::new(module).join(path);
        let content = if order == 0 {
            // The path in the repository can have folders before the module.
            own.files
                .iter()
                .find(|(own, _)| **own != file.path && own.ends_with(&shown))
                .map(|(_, content)| content.clone())
        } else {
            let folder = folders
                .iter()
                .find(|folder| folder.join(module).join(MANIFEST).is_file());
            folder.and_then(|folder| std::fs::read(folder.join(&shown)).ok())
        };
        let Some(content) = content.filter(|content| !secrets::is_in(content)) else {
            continue;
        };
        found.extend(method_text(&content, name, &shown));
    }
    found
}

fn method_text(content: &[u8], name: &Name, path: &Path) -> Option<String> {
    let source = String::from_utf8_lossy(content);
    let found = definitions(&source)
        .into_iter()
        .find(|found| found.model == name.model && found.name == name.name)?;
    let (first, last) = LineNumbers::new(&source).of(found.range);
    let mut text = format!(
        "\n`{}` of `{}` in {}:\n",
        name.name,
        name.model,
        printable(&path.to_string_lossy())
    );
    let lines = source.lines().enumerate().skip(first as usize - 1);
    let count = (last - first + 1) as usize;
    for (number, line) in lines.take(count.min(MAX_METHOD_LINES)) {
        let _ = writeln!(text, "{:>6}   {}", number + 1, show(path, line));
    }
    if count > MAX_METHOD_LINES {
        text.push_str("   ...\n");
    }
    Some(text)
}

/// The code of the repository, in the version under review.
struct OwnFiles {
    files: BTreeMap<PathBuf, Vec<u8>>,
}

impl OwnFiles {
    fn load(repo: &Repo, scope: &Scope) -> Result<Self> {
        let mut listed = list_versions(repo, scope)?;
        listed.retain(|file| {
            matches!(extension(&file.path).as_str(), "py" | "xml" | "js")
                && !is_third_party(&file.path)
                && !file.path.iter().any(|part| part == "tests")
        });
        let ids: Vec<&str> = listed
            .iter()
            .filter_map(|file| file.object.as_deref())
            .collect();
        let blobs = repo.read_blobs(&ids, MAX_SIZE)?;
        let mut files = BTreeMap::new();
        for Listed { path, object } in listed {
            let content = match object {
                Some(id) => blobs.get(&id).cloned(),
                None => {
                    let full = repo.root.join(&path);
                    let size = full.symlink_metadata().ok().filter(|data| data.is_file());
                    size.filter(|data| data.len() <= MAX_SIZE)
                        .and_then(|_| std::fs::read(&full).ok())
                }
            };
            if let Some(content) = content {
                files.insert(path, content);
            }
        }
        Ok(Self { files })
    }

    /// Unchanged lines that contain this name.
    fn users(&self, name: &Name, snapshot: &Snapshot, limit: usize) -> Vec<String> {
        let word = name.name.as_str();
        if limit == 0 || word.len() < 4 || word.starts_with("__") || COMMON.contains(&word) {
            return Vec::new();
        }
        let pattern = Regex::new(&format!(r"\b{}\b", regex::escape(word))).expect("it is escaped");
        let definition = Regex::new(&format!(r"^\s*(?:def\s+)?{}\s*[(=]", regex::escape(word)))
            .expect("it is escaped");
        let mut found = Vec::new();
        for (path, content) in &self.files {
            let Ok(text) = std::str::from_utf8(content) else {
                continue;
            };
            if !text.contains(word) || secrets::is_in(content) {
                continue;
            }
            let changed = snapshot.files.iter().find(|file| file.path == *path);
            for (number, line) in (1u32..).zip(text.lines()) {
                if !pattern.is_match(line)
                    || definition.is_match(line)
                    || changed.is_some_and(|file| file.is_changed(number))
                {
                    continue;
                }
                let file = printable(&path.to_string_lossy());
                found.push(format!("{file}:{number}: {}\n", show(path, line.trim())));
                if found.len() == limit {
                    return found;
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::snapshot::Previous;

    #[test]
    fn changed_and_removed_names() {
        let old = "class A(models.Model):\n    _inherit = 'sale.order'\n    total = fields.Float()\n    \
                   def one(self):\n        return 1\n\n    def two(self):\n        return 2\n";
        let new = old
            .replace("return 1", "return 3")
            .replace("total", "sum_total")
            .replace("two", "second");
        let previous = Previous {
            path: "a.py".into(),
            content: old.into(),
        };
        let file = File::new("a.py".into(), new.into(), Some(previous));
        let found: Vec<String> = changed_names(&file)
            .iter()
            .map(|name| format!("{} {}", name.name, name.is_removed))
            .collect();
        assert_eq!(
            found,
            [
                "total true",
                "two true",
                "one false",
                "second false",
                "sum_total false"
            ]
        );
    }

    #[test]
    fn a_method_is_shown_with_its_line_numbers() {
        let code =
            "class A(models.Model):\n    _name = 'a'\n\n    def f(self):\n        return 1\n";
        let name = Name {
            model: "a".into(),
            name: "f".into(),
            is_method: true,
            is_removed: false,
        };
        assert_eq!(
            method_text(code.as_bytes(), &name, Path::new("m/a.py")).unwrap(),
            "\n`f` of `a` in m/a.py:\n     4       def f(self):\n     5           return 1\n"
        );
    }
}
