//! Names that do not exist: models, fields and XML ids, and what a module needs
//! around them. AI-written code often contains such invented names.
//!
//! A finding needs proof: every module that this one depends on is known, and
//! the name is written directly in the code. Anything else is a [`Doubt`],
//! which only becomes a private hint for the AI review.

mod data;
mod module;
mod python;
mod removed;
mod views;

use std::collections::BTreeSet;
use std::path::PathBuf;

use ruff_python_ast::{Expr, Operator};
use ruff_text_size::{Ranged, TextRange};

use crate::finding::Finding;
use crate::git::snapshot::{File, Snapshot};
use crate::index::registry::{Lookup, Path, Registry};
use crate::index::suggest::closest;
use crate::index::{Index, ast};

use super::{extension, is_third_party};

const MODEL: &str = "odoo/unknown-model";
const FIELD: &str = "odoo/unknown-field";
const XML_ID: &str = "odoo/unknown-xml-id";
const DEPENDS: &str = "odoo/missing-depends";

/// A name that could not be checked for certain. Deliberately not a `Finding`.
pub struct Doubt {
    pub file: PathBuf,
    pub rule: &'static str,
    pub line: u32,
}

#[derive(Default)]
pub struct Names {
    pub findings: Vec<Finding>,
    pub doubts: Vec<Doubt>,
    /// Modules that are needed but not in the index.
    pub missing: BTreeSet<String>,
}

/// Whether this change contains anything the index is needed for.
pub fn needs_index(snapshot: &Snapshot) -> bool {
    snapshot.files.iter().any(is_relevant)
}

fn is_relevant(file: &File) -> bool {
    matches!(extension(&file.path).as_str(), "py" | "xml" | "csv" | "js")
        && !is_third_party(&file.path)
}

pub fn check(snapshot: &Snapshot, index: &Index) -> Names {
    let mut names = Names::default();
    let mut files: Vec<(&str, &str, &File)> = snapshot
        .files
        .iter()
        .filter(|file| is_relevant(file))
        .filter_map(|file| {
            let (module, path) = index.locate(&file.path)?;
            Some((module, path, file))
        })
        .collect();
    files.sort_by_key(|(module, ..)| *module);
    for group in files.chunk_by(|a, b| a.0 == b.0) {
        let registry = Registry::new(index, group[0].0);
        names
            .missing
            .extend(registry.missing.iter().map(|name| (*name).to_owned()));
        for (_, path, file) in group {
            let mut checker = Checker {
                registry: &registry,
                path,
                file,
                names: &mut names,
            };
            checker.run();
        }
    }
    names
}

/// Checks one file and collects the result.
struct Checker<'a, 'i> {
    registry: &'a Registry<'i>,
    /// Relative to the folder of the module.
    path: &'a str,
    file: &'a File,
    names: &'a mut Names,
}

/// How a name is used, which decides what is certain about it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Odoo reads this when it installs the module, so it must exist.
    Required,
    /// Code that may only run when another module is installed.
    Optional,
    /// The same, in a file that tests what is installed. The other module may
    /// not even be known here.
    Guarded,
}

impl Checker<'_, '_> {
    fn run(&mut self) {
        // `syntax` reports files that cannot be read.
        let Ok(source) = std::str::from_utf8(&self.file.content) else {
            return;
        };
        let source = source.trim_start_matches('\u{feff}');
        module::file_is_loaded(self);
        // Tests use wrong names on purpose, and migrations those of older versions.
        let skipped = ["tests", "migrations", "upgrades"];
        if self.path.split('/').any(|part| skipped.contains(&part)) {
            return;
        }
        match extension(&self.file.path).as_str() {
            "py" if self.path != crate::index::MANIFEST => python::check(self, source),
            "xml" => data::xml(self, source),
            "csv" => data::csv(self, source),
            "js" => module::javascript(self, source),
            _ => {}
        }
    }

    fn fact(&mut self, rule: &'static str, line: u32, message: String, fix: &str) {
        if self.file.is_changed(line) {
            let finding = Finding::fact(rule, &self.file.path, line, message, fix);
            self.names.findings.push(finding);
        }
    }

    fn doubt(&mut self, rule: &'static str, line: u32) {
        if self.file.is_changed(line) {
            self.names.doubts.push(Doubt {
                file: self.file.path.clone(),
                rule,
                line,
            });
        }
    }

    /// Reports a model that does not exist. Returns whether it does.
    fn model(&mut self, name: &str, line: u32, usage: Use) -> bool {
        match self.registry.model(name) {
            Lookup::Found => return true,
            Lookup::Unsure => self.doubt(MODEL, line),
            Lookup::Elsewhere(owner) => {
                self.elsewhere(&format!("Model `{name}`"), owner, line, usage);
            }
            Lookup::Missing => {
                let near = closest(name, self.registry.model_names());
                self.unknown(MODEL, &format!("Model `{name}`"), near, line);
            }
        }
        false
    }

    fn xml_id(&mut self, id: &str, line: u32, usage: Use) {
        let id = &crate::index::data::full_id(self.registry.module, id.trim());
        match self.registry.xml_id(id) {
            Lookup::Found => {}
            Lookup::Unsure => self.doubt(XML_ID, line),
            Lookup::Elsewhere(owner) => {
                self.elsewhere(&format!("XML id `{id}`"), owner, line, usage);
            }
            Lookup::Missing => {
                let (owner, name) = id.split_once('.').unwrap_or_default();
                // The right name with the wrong module is a common mistake.
                let moved = self.registry.modules.iter().find_map(|module| {
                    let mut ids = self.registry.xml_ids(module);
                    ids.find(|other| other.split_once('.').is_some_and(|(_, n)| n == name))
                });
                let near = moved.or_else(|| closest(id, self.registry.xml_ids(owner)));
                self.unknown(XML_ID, &format!("XML id `{id}`"), near, line);
            }
        }
    }

    /// Follows a path of fields and returns the model it leads to.
    fn field_path(&mut self, model: &str, path: &str, line: u32, usage: Use) -> Option<String> {
        match self.registry.path(model, path) {
            Path::Found(target) => return target.map(ToOwned::to_owned),
            Path::Unsure => self.doubt(FIELD, line),
            Path::Missing { model, field } => {
                // A model without records gets more fields where it is used.
                if self.registry.is_abstract(model) {
                    self.doubt(FIELD, line);
                } else {
                    self.unknown_field(&field, model, line, usage);
                }
            }
        }
        None
    }

    fn unknown_field(&mut self, field: &str, model: &str, line: u32, usage: Use) {
        if let Some(owner) = self.registry.field_elsewhere(model, field) {
            let what = format!("Field `{field}` on model `{model}`");
            return self.elsewhere(&what, owner, line, usage);
        }
        if usage == Use::Guarded {
            return self.doubt(FIELD, line);
        }
        let fields = self.registry.fields(model);
        let names = fields.iter().flat_map(|fields| fields.by_name.keys());
        let near = closest(field, names.copied());
        let what = format!("Field `{field}` on model `{model}`");
        self.unknown(FIELD, &what, near, line);
    }

    fn unknown(&mut self, rule: &'static str, what: &str, near: Option<&str>, line: u32) {
        let (message, fix) = match near {
            Some(near) => (
                format!("{what} does not exist. Did you mean `{near}`?"),
                format!("Use `{near}` if that is what you meant, or define the missing name."),
            ),
            None => (
                format!("{what} does not exist in this module or its dependencies."),
                "Use a name that exists, or define it.".to_owned(),
            ),
        };
        self.fact(rule, line, message, &fix);
    }

    fn elsewhere(&mut self, what: &str, owner: &str, line: u32, usage: Use) {
        if usage != Use::Required || self.registry.is_companion(owner) {
            return self.doubt(DEPENDS, line);
        }
        let module = self.registry.module;
        self.fact(
            DEPENDS,
            line,
            format!("{what} comes from module `{owner}`, but `{module}` does not depend on it."),
            &format!("Add `{owner}` to `depends` in the manifest, or do not use it."),
        );
    }

    /// Checks the field names in a domain that is written directly in the code.
    fn domain(&mut self, model: &str, value: &Expr, line: &dyn Fn(TextRange) -> u32, usage: Use) {
        match value {
            Expr::List(list) => {
                for leaf in &list.elts {
                    if let Some([name, operator, value]) = ast::elements(leaf) {
                        self.condition(model, [name, operator, value], line, usage);
                    }
                }
            }
            Expr::BinOp(both)
                if matches!(both.op, Operator::Add | Operator::BitAnd | Operator::BitOr) =>
            {
                self.domain(model, &both.left, line, usage);
                self.domain(model, &both.right, line, usage);
            }
            Expr::Call(call) if ast::last_name(&call.func) == Some("Domain") => {
                match &*call.arguments.args {
                    [domain] => self.domain(model, domain, line, usage),
                    [name, operator, value] => {
                        self.condition(model, [name, operator, value], line, usage)
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn condition(
        &mut self,
        model: &str,
        [name, operator, value]: [&Expr; 3],
        line: &dyn Fn(TextRange) -> u32,
        usage: Use,
    ) {
        let Some(path) = ast::text(name) else {
            return;
        };
        let target = self.field_path(model, path, line(name.range()), usage);
        if let Some(target) = target
            && matches!(
                ast::text(operator),
                Some("any" | "not any" | "any!" | "not any!")
            )
        {
            self.domain(&target, value, line, usage);
        }
    }

    /// The same for a domain inside a text, such as an XML attribute.
    fn domain_text(&mut self, model: &str, text: &str, line: u32, usage: Use) {
        if let Ok(parsed) = ruff_python_parser::parse_expression(text.trim()) {
            self.domain(model, &parsed.syntax().body, &|_| line, usage);
        }
    }

    /// A list such as `base.group_user,!base.group_portal`.
    fn groups(&mut self, groups: &str, line: u32) {
        for group in groups
            .split(',')
            .map(|group| group.trim().trim_start_matches(['!', '-']))
        {
            if !group.is_empty() {
                self.xml_id(group, line, Use::Required);
            }
        }
    }
}
