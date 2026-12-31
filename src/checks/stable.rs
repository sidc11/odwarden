//! Optional rules for a change to a released version, from the official skill
//! `odoo-stable-policy`: no change of a public method, of the data model or of
//! existing XML ids, and no `.pot` files.
//!
//! The old and the new version of all changed files of a module are compared,
//! so something that only moved is not reported. New modules are free.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use ruff_python_ast::{Expr, ExprCall, Stmt, StmtClassDef, StmtFunctionDef};
use ruff_text_size::{Ranged, TextSize};

use super::{extension, line_at};
use crate::finding::Finding;
use crate::git::snapshot::{File, Snapshot};
use crate::index::python::{Kind, Model, constants, model};
use crate::index::registry::{Lookup, Registry};
use crate::index::{Facts, Index, MANIFEST, ast, data};

const SIGNATURE: &str = "stable/method-signature";
const DATA_MODEL: &str = "stable/data-model";
const XML_ID: &str = "stable/removed-xml-id";
const TEMPLATE: &str = "stable/translation-template";

/// What the changed files of one module define, in one version.
#[derive(Default)]
struct Version<'a> {
    /// By model and name.
    methods: BTreeMap<(String, String), Single<Item<'a, String>>>,
    /// The kind of the field; `None` when it is not certain that it has a column.
    fields: BTreeMap<(String, String), Single<Item<'a, Column>>>,
    /// Models with a table of their own that are created here.
    models: BTreeMap<String, Item<'a, ()>>,
    ids: BTreeMap<String, Item<'a, ()>>,
    /// A file could not be read, so something may be missing.
    is_broken: bool,
}

struct Item<'a, T> {
    value: T,
    path: &'a Path,
    /// The first line is 1.
    line: u32,
}

/// `None`: it is defined more than once, so it is not clear which one counts.
type Single<T> = Option<T>;

#[derive(Clone, Debug, PartialEq)]
enum Column {
    Yes(String),
    No,
    Unsure,
}

pub fn check(snapshot: &Snapshot, index: &Index) -> Vec<Finding> {
    let mut found = Vec::new();
    let files = snapshot.files.iter();
    let modules: BTreeSet<&str> = files
        .filter_map(|file| Some(index.locate(&file.path)?.0))
        .collect();
    for module in modules {
        check_module(module, snapshot, index, &mut found);
    }
    found
}

fn check_module(module: &str, snapshot: &Snapshot, index: &Index, found: &mut Vec<Finding>) {
    let inner = |path: &'_ Path| -> Option<String> {
        let (name, inner) = index.locate(path)?;
        (name == module).then(|| inner.to_owned())
    };
    let files: Vec<(&File, String)> = snapshot
        .files
        .iter()
        .filter_map(|file| Some((file, inner(&file.path)?)))
        .collect();
    let is_new = files
        .iter()
        .any(|(file, inner)| inner == MANIFEST && file.previous.is_none());
    if is_new {
        return;
    }
    let mut new = Version::default();
    let mut old = Version::default();
    for (file, inner) in &files {
        if extension(&file.path) == "pot" {
            found.push(Finding::fact(
                TEMPLATE,
                &file.path,
                first_change(file),
                "A `.pot` file is changed in a released version.".to_owned(),
                "Leave this file out. Odoo exports the terms by itself.",
            ));
        }
        new.read(module, inner, &file.path, &file.content);
    }
    let previous = files.iter().filter_map(|(file, _)| file.previous.as_ref());
    for before in previous.chain(&snapshot.deleted) {
        if let Some(inner) = inner(&before.path) {
            old.read(module, &inner, &before.path, &before.content);
        }
    }
    if old.is_broken || new.is_broken {
        return;
    }
    let changed: HashSet<&str> = files.iter().map(|(_, inner)| inner.as_str()).collect();
    let files: Vec<&File> = files.iter().map(|(file, _)| *file).collect();
    let registry = Registry::new(index, module);
    Comparison {
        old,
        new,
        files,
        changed,
        registry,
    }
    .run(found);
}

impl<'a> Version<'a> {
    fn read(&mut self, module: &str, inner: &str, path: &'a Path, content: &[u8]) {
        let is_skipped = inner.split('/').any(|part| {
            matches!(
                part,
                "tests" | "migrations" | "upgrades" | "demo" | "static" | "i18n"
            )
        });
        let Ok(source) = std::str::from_utf8(content) else {
            return;
        };
        match extension(path).as_str() {
            _ if is_skipped => {}
            "py" => self.read_python(path, source),
            kind @ ("xml" | "csv") => {
                let file = if kind == "xml" {
                    data::xml(module, source)
                } else {
                    data::csv(module, inner, source)
                };
                self.is_broken |= file.broken;
                for id in file.ids {
                    let name = id.strip_prefix(&format!("{module}.")).unwrap_or(&id);
                    let place = [format!("\"{name}\""), format!("'{name}'"), name.to_owned()]
                        .iter()
                        .find_map(|text| source.find(text));
                    let line = line_at(content, place.unwrap_or(0));
                    let item = Item {
                        value: (),
                        path,
                        line,
                    };
                    self.ids.insert(id, item);
                }
            }
            _ => {}
        }
    }

    fn read_python(&mut self, path: &'a Path, source: &str) {
        let Ok(parsed) = ruff_python_parser::parse_module(source) else {
            self.is_broken = true;
            return;
        };
        let body = &parsed.syntax().body;
        let constants = constants(body);
        let line = |start: TextSize| line_at(source.as_bytes(), start.to_usize());
        for stmt in body {
            let Stmt::ClassDef(class) = stmt else {
                continue;
            };
            let Some(model) = model(class, &constants) else {
                continue;
            };
            if model.is_new() && model.kind != Kind::Abstract {
                let item = Item {
                    value: (),
                    path,
                    line: line(class.name.start()),
                };
                self.models.insert(model.name.clone(), item);
            }
            self.read_class(class, &model, path, &line);
        }
    }

    fn read_class(
        &mut self,
        class: &StmtClassDef,
        model: &Model,
        path: &'a Path,
        line: &dyn Fn(TextSize) -> u32,
    ) {
        for stmt in &class.body {
            if let Stmt::FunctionDef(function) = stmt
                && !function.name.starts_with('_')
                && !is_private(function)
            {
                let item = Item {
                    value: signature(function),
                    path,
                    line: line(function.name.start()),
                };
                let key = (model.name.clone(), function.name.to_string());
                add(&mut self.methods, key, item);
            }
            for (name, value) in ast::assignments(stmt) {
                if name.starts_with('_') {
                    continue;
                }
                let value = ast::field_kind(value)
                    .map_or(Column::Unsure, |(kind, call)| column(kind, call));
                let item = Item {
                    value,
                    path,
                    line: line(stmt.start()),
                };
                add(
                    &mut self.fields,
                    (model.name.clone(), name.to_owned()),
                    item,
                );
            }
        }
    }
}

fn add<T>(map: &mut BTreeMap<(String, String), Single<T>>, key: (String, String), item: T) {
    map.entry(key)
        .and_modify(|known| *known = None)
        .or_insert(Some(item));
}

/// `@api.private`: nobody outside can call it.
fn is_private(function: &StmtFunctionDef) -> bool {
    let mut decorators = function.decorator_list.iter();
    decorators.any(|one| ast::last_name(&one.expression) == Some("private"))
}

/// The parameters as a caller sees them. A changed default value is no change.
fn signature(function: &StmtFunctionDef) -> String {
    let all = &function.parameters;
    let mut parts = Vec::new();
    let mut add = |list: &[ruff_python_ast::ParameterWithDefault]| {
        parts.extend(list.iter().map(|one| {
            let default = if one.default.is_some() { "=..." } else { "" };
            format!("{}{default}", one.parameter.name)
        }));
    };
    add(&all.posonlyargs);
    add(&all.args);
    let mut text = parts.join(", ");
    let mut join = |part: String| {
        if !text.is_empty() {
            text.push_str(", ");
        }
        text.push_str(&part);
    };
    match &all.vararg {
        Some(rest) => join(format!("*{}", rest.name)),
        None if !all.kwonlyargs.is_empty() => join("*".to_owned()),
        None => {}
    }
    for one in &all.kwonlyargs {
        let default = if one.default.is_some() { "=..." } else { "" };
        join(format!("{}{default}", one.parameter.name));
    }
    if let Some(rest) = &all.kwarg {
        join(format!("**{}", rest.name));
    }
    text
}

/// Whether this field is a column in the table of its model.
fn column(kind: &str, call: &ExprCall) -> Column {
    let words = &call.arguments;
    if words.keywords.iter().any(|word| word.arg.is_none()) {
        return Column::Unsure;
    }
    let is_true = |name: &str| match words.find_keyword(name).map(|word| &word.value) {
        None => None,
        Some(Expr::BooleanLiteral(value)) => Some(Ok(value.value)),
        Some(_) => Some(Err(())),
    };
    let is_computed = ["compute", "related"]
        .iter()
        .any(|name| words.find_keyword(name).is_some());
    match (is_true("store"), kind) {
        (Some(Err(())), _) => Column::Unsure,
        (_, "One2many") | (Some(Ok(false)), _) => Column::No,
        // Without its own column: the file is saved as an attachment.
        (_, "Binary" | "Image") if is_true("attachment") != Some(Ok(false)) => Column::No,
        (None, _) if is_computed => Column::No,
        _ => Column::Yes(kind.to_owned()),
    }
}

/// Kinds that PostgreSQL and Odoo convert without losing data.
fn family(kind: &str) -> &str {
    match kind {
        "Char" | "Text" | "Html" | "Selection" | "Reference" => "text",
        "Integer" | "Float" | "Monetary" | "Many2one" | "Many2oneReference" => "number",
        "Binary" | "Image" => "file",
        other => other,
    }
}

struct Comparison<'a> {
    old: Version<'a>,
    new: Version<'a>,
    files: Vec<&'a File>,
    /// Paths inside the module.
    changed: HashSet<&'a str>,
    registry: Registry<'a>,
}

impl Comparison<'_> {
    fn run(&self, found: &mut Vec<Finding>) {
        self.methods(found);
        self.models(found);
        self.fields(found);
        for (id, item) in &self.old.ids {
            if !self.new.ids.contains_key(id) && self.registry.xml_id(id) == Lookup::Missing {
                let message =
                    format!("The XML id `{id}` exists in a released version and is removed.");
                let fix = "Keep the record. Databases and other modules can refer to it.";
                found.extend(self.removed(XML_ID, item, message, fix));
            }
        }
    }

    fn methods(&self, found: &mut Vec<Finding>) {
        const FIX: &str = "Keep the method as it is. Put the new behaviour in another method, or \
                           use the context.";
        for ((model, name), old) in &self.old.methods {
            let Some(old) = old else { continue };
            match self.new.methods.get(&(model.clone(), name.clone())) {
                Some(Some(new)) if new.value != old.value => found.push(Finding::fact(
                    SIGNATURE,
                    new.path,
                    new.line,
                    format!(
                        "The public method `{name}` of `{model}` had the parameters `({})` in a \
                         released version and now has `({})`.",
                        old.value, new.value
                    ),
                    FIX,
                )),
                Some(_) => {}
                None if self.registry.may_have_method(model, name) => {}
                None if self.registry.is_complete() => {
                    let message = format!(
                        "The public method `{name}` of `{model}` exists in a released version and \
                         is removed."
                    );
                    found.extend(self.removed(SIGNATURE, old, message, FIX));
                }
                None => {}
            }
        }
    }

    fn models(&self, found: &mut Vec<Finding>) {
        for (name, item) in &self.new.models {
            let is_known = self.old.models.contains_key(name)
                || self.unchanged(name).any(Model::is_new)
                || !self.registry.is_complete();
            if !is_known {
                found.push(Finding::fact(
                    DATA_MODEL,
                    item.path,
                    item.line,
                    format!("The model `{name}` is new and needs a table in a released version."),
                    "Solve the problem without a new model. Databases that are not updated have no \
                     table for it.",
                ));
            }
        }
    }

    fn fields(&self, found: &mut Vec<Finding>) {
        const FIX: &str = "Solve the problem without this change. Databases that are not updated \
                           keep the old columns.";
        for ((model, name), new) in &self.new.fields {
            let Some(new) = new else { continue };
            let Column::Yes(kind) = &new.value else {
                continue;
            };
            let old = self.old.fields.get(&(model.clone(), name.clone()));
            let message = match old {
                Some(Some(old)) => match &old.value {
                    Column::Yes(before) if family(before) != family(kind) => format!(
                        "The field `{name}` of `{model}` was `{before}` in a released version and \
                         is now `{kind}`."
                    ),
                    Column::No => format!(
                        "The field `{name}` of `{model}` was not stored in a released version and \
                         now needs a column."
                    ),
                    _ => continue,
                },
                Some(None) => continue,
                None if self.is_new_model(model) || self.is_field_elsewhere(model, name) => {
                    continue;
                }
                None => format!(
                    "The stored field `{name}` of `{model}` is new and needs a column in a \
                     released version."
                ),
            };
            found.push(Finding::fact(DATA_MODEL, new.path, new.line, message, FIX));
        }
        for ((model, name), old) in &self.old.fields {
            let Some(old) = old else { continue };
            let is_kept = self.new.fields.contains_key(&(model.clone(), name.clone()));
            if matches!(old.value, Column::Yes(_))
                && !is_kept
                && !self.is_field_elsewhere(model, name)
            {
                let message = format!(
                    "The stored field `{name}` of `{model}` exists in a released version and is \
                     removed."
                );
                found.extend(self.removed(DATA_MODEL, old, message, FIX));
            }
        }
    }

    fn is_new_model(&self, name: &str) -> bool {
        self.new.models.contains_key(name) && !self.old.models.contains_key(name)
    }

    /// The classes of a model in files that did not change.
    fn unchanged(&self, name: &str) -> impl Iterator<Item = &Model> {
        let index = self.registry.index;
        let modules = self.registry.modules.iter();
        let files = modules.flat_map(|module| {
            let files = index
                .modules
                .get(*module)
                .into_iter()
                .flat_map(|m| &m.files);
            files.filter(|(path, _)| {
                *module != self.registry.module || !self.changed.contains(path.as_str())
            })
        });
        let models = files.flat_map(|(_, facts)| match facts {
            Facts::Python(file) => file.models.as_slice(),
            _ => &[],
        });
        models.filter(move |model| model.name == name)
    }

    /// Whether another class can define the field too. Also true when not
    /// everything is known.
    fn is_field_elsewhere(&self, model: &str, field: &str) -> bool {
        if !self.registry.is_complete() {
            return true;
        }
        let mut todo = vec![model.to_owned(), "base".to_owned()];
        let mut seen = HashSet::new();
        while let Some(name) = todo.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            for class in self.unchanged(&name) {
                if class.dynamic || class.fields.iter().any(|known| known.name == field) {
                    return true;
                }
                todo.extend(class.inherit.iter().cloned());
            }
            // Parents that a changed file names.
            let index = self.registry.index;
            let own = index.modules.get(self.registry.module);
            for class in own
                .into_iter()
                .flat_map(|m| m.python())
                .flat_map(|f| &f.models)
            {
                if class.name == name {
                    if class.dynamic {
                        return true;
                    }
                    todo.extend(class.inherit.iter().cloned());
                }
            }
        }
        false
    }

    /// A finding about something that is gone, at the place where it was.
    fn removed<T>(
        &self,
        rule: &'static str,
        item: &Item<T>,
        message: String,
        fix: &str,
    ) -> Option<Finding> {
        let before = |file: &&&File| {
            file.previous
                .as_ref()
                .is_some_and(|old| old.path == item.path)
        };
        let (file, line) = if let Some(file) = self.files.iter().find(before) {
            let hunks = file.hunks();
            let hunk = hunks
                .iter()
                .find(|hunk| hunk.before.contains(&(item.line - 1)));
            let line = hunk.map_or(1, |hunk| hunk.after.start + 1);
            let count = crate::git::snapshot::lines(&file.content).count();
            (
                file,
                line.min(u32::try_from(count).unwrap_or(u32::MAX)).max(1),
            )
        } else {
            // The whole file is gone, so the file that named it changed too.
            let is_list =
                |file: &&&File| file.path.ends_with(MANIFEST) || file.path.ends_with("__init__.py");
            let file = self.files.iter().find(is_list)?;
            (file, first_change(file))
        };
        Some(Finding::fact(rule, &file.path, line, message, fix))
    }
}

fn first_change(file: &File) -> u32 {
    let count = crate::git::snapshot::lines(&file.content).count();
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    let line = file.hunks().first().map_or(1, |hunk| hunk.after.start + 1);
    line.min(count).max(1)
}
