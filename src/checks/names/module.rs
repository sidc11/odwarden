//! What a module needs around its code: dependencies, access rights, and files
//! that are really loaded.

use std::sync::LazyLock;

use regex::Regex;

use crate::git::snapshot::lines;
use crate::index::python::{Kind, Model};
use crate::index::{Facts, MANIFEST};

use super::{Checker, DEPENDS, Use};

const ACCESS: &str = "odoo/missing-access";
const NOT_LISTED: &str = "odoo/file-not-in-manifest";
const NOT_IMPORTED: &str = "odoo/file-not-imported";

/// Reports code of a module that is not a dependency.
pub fn used(checker: &mut Checker, name: &str, line: u32, usage: Use) {
    let registry = checker.registry;
    if name.is_empty() || name == registry.module || registry.modules.contains(name) {
        return;
    }
    if registry.is_complete() && registry.index.modules.contains_key(name) {
        checker.elsewhere("This import", name, line, usage);
    } else {
        checker.doubt(DEPENDS, line);
    }
}

/// `import { x } from "@sale/js/x"`
pub fn javascript(checker: &mut Checker, source: &str) {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(?:import\b|\}\s*from\b|export\b).*["']@([a-z][a-z0-9_]*)/[^"']+["']"#)
            .expect("pattern is tested")
    });
    if !checker.path.starts_with("static/src/") {
        return;
    }
    for (line, text) in (1..).zip(source.lines()) {
        if let Some(found) = IMPORT.captures(text)
            && &found[1] != "odoo"
        {
            used(checker, &found[1], line, Use::Required);
        }
    }
}

/// A new model that nobody may use.
pub fn access(checker: &mut Checker, model: &Model, line: u32) {
    let registry = checker.registry;
    if model.kind == Kind::Abstract
        || !model.is_new()
        || model.dynamic
        || registry.has_access(&model.name)
    {
        return;
    }
    // Odoo has models on purpose that only its own code uses. With an action,
    // users are meant to open it, and cannot.
    if !registry.is_complete() || !registry.is_shown(&model.name) {
        return checker.doubt(ACCESS, line);
    }
    checker.fact(
        ACCESS,
        line,
        format!(
            "Model `{}` has an action but no access rights, so users cannot open it.",
            model.name
        ),
        "Add a row for it to `security/ir.access.csv`.",
    );
}

/// A new file that Odoo never reads.
pub fn file_is_loaded(checker: &mut Checker) {
    let is_new = checker
        .file
        .previous
        .as_ref()
        .is_none_or(|previous| previous.path != checker.file.path);
    let path = checker.path;
    let module = &checker.registry.index.modules[checker.registry.module];
    // Only files of the index: it leaves out folders that Odoo reads itself.
    let Some(facts) = module.files.get(path) else {
        return;
    };
    let is_code = |line: &[u8]| {
        let line = line.trim_ascii();
        !line.is_empty() && !line.starts_with(b"#")
    };
    if !is_new || !lines(&checker.file.content).any(is_code) {
        return;
    }
    match facts {
        Facts::Data(_) if is_data_folder(path) => {
            let Some(manifest) = module.manifest().filter(|manifest| !manifest.broken) else {
                return;
            };
            let name = path.rsplit('/').next().unwrap_or(path);
            let listed = manifest.data.iter().any(|file| file == path)
                || manifest.mentioned.iter().any(|file| file.ends_with(name))
                || module
                    .python()
                    .any(|file| file.data_files.iter().any(|file| file.ends_with(name)));
            if !listed {
                checker.fact(
                    NOT_LISTED,
                    1,
                    format!("`{path}` is not in `data` of the manifest, so Odoo never loads it."),
                    "Add it to `data` (or `demo`) in `__manifest__.py`, after the files it uses.",
                );
            }
        }
        Facts::Python(_) if path != MANIFEST && path != "__init__.py" => {
            let own = checker.registry.module;
            let inner = path.trim_end_matches(".py").trim_end_matches("/__init__");
            let name = format!("{own}.{}", inner.replace('/', "."));
            let every = format!(
                "{}.*",
                name.rsplit_once('.').map_or(own, |(package, _)| package)
            );
            if !is_code_folder(path)
                || module.python().any(|file| {
                    file.broken || file.imports.contains(&name) || file.imports.contains(&every)
                })
            {
                return;
            }
            let (folder, stem) = inner.rsplit_once('/').unwrap_or(("", inner));
            let init = if folder.is_empty() {
                "__init__.py".to_owned()
            } else {
                format!("{folder}/__init__.py")
            };
            checker.fact(
                NOT_IMPORTED,
                1,
                format!("`{path}` is never imported, so Odoo does not load its code."),
                &format!("Add `from . import {stem}` to `{init}`."),
            );
        }
        _ => {}
    }
}

/// Folders whose data files Odoo only reads when the manifest lists them.
fn is_data_folder(path: &str) -> bool {
    match path.split_once('/') {
        // Files in deeper folders are often templates that code reads by name.
        Some((folder, rest)) => {
            !rest.contains('/')
                && matches!(
                    folder,
                    "data"
                        | "demo"
                        | "report"
                        | "reports"
                        | "security"
                        | "views"
                        | "wizard"
                        | "wizards"
                )
        }
        None => false,
    }
}

/// Folders with models, controllers and the like; others may hold scripts.
fn is_code_folder(path: &str) -> bool {
    path.split_once('/').is_some_and(|(folder, _)| {
        matches!(
            folder,
            "controllers" | "models" | "report" | "reports" | "wizard" | "wizards"
        )
    })
}
