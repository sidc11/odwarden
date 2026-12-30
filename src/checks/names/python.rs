//! Names used in Python code.

use std::collections::HashMap;

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{Arguments, Expr, ExprCall, Stmt, StmtClassDef, StmtFunctionDef};
use ruff_text_size::{Ranged, TextRange};

use crate::index::ast;
use crate::index::python::{constant, constants, imported, model};

use super::{Checker, FIELD, MODEL, Use, XML_ID, module, removed};

/// Methods whose first argument is a domain.
const SEARCHES: [&str; 8] = [
    "search",
    "search_count",
    "search_fetch",
    "search_read",
    "filtered_domain",
    "_search",
    "_read_group",
    "read_group",
];

/// Methods that return records of the same model.
const SAME_MODEL: [&str; 13] = [
    "sudo",
    "with_context",
    "with_company",
    "with_user",
    "with_env",
    "with_prefetch",
    "browse",
    "exists",
    "search",
    "search_fetch",
    "filtered",
    "filtered_domain",
    "sorted",
];

/// Code that asks at runtime what is installed. The names in such a file may
/// belong to a module that is not known here, for example from Enterprise.
const ASKS_INSTALLED: [&str; 9] = [
    "ir.module.module",
    "_installed",
    " in self.env",
    " in request.env",
    "_fields",
    ".registry",
    "env.get(",
    "hasattr(",
    "except KeyError",
];

/// Where a line starts, to turn a position into a line number.
pub struct Lines(Vec<u32>);

impl Lines {
    pub fn new(source: &str) -> Self {
        let breaks = source
            .bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n');
        Self(
            breaks
                .map(|(at, _)| u32::try_from(at).unwrap_or(u32::MAX))
                .collect(),
        )
    }

    pub fn of(&self, range: TextRange) -> u32 {
        let start = range.start().to_u32();
        let before = self.0.partition_point(|&at| at < start);
        u32::try_from(before).unwrap_or(u32::MAX - 1) + 1
    }
}

pub fn check(checker: &mut Checker, source: &str) {
    let Ok(parsed) = ruff_python_parser::parse_module(source) else {
        return;
    };
    let body = &parsed.syntax().body;
    let mut visitor = Code {
        lines: Lines::new(source),
        constants: constants(body),
        asks_installed: ASKS_INSTALLED.iter().any(|word| source.contains(word)),
        checker,
        model: None,
        optional: 0,
    };
    visitor.visit_body(body);
}

struct Code<'a, 'c, 'r, 'i> {
    checker: &'c mut Checker<'r, 'i>,
    lines: Lines,
    constants: HashMap<&'a str, &'a Expr>,
    asks_installed: bool,
    /// The model whose class is being read.
    model: Option<String>,
    /// Inside a function, `try` or `if`: the code does not always run.
    optional: u32,
}

impl<'a> Visitor<'a> for Code<'a, '_, '_, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::ClassDef(class) => {
                let found = model(class, &self.constants);
                if let Some(found) = &found {
                    self.class(class, found);
                }
                let outer = std::mem::replace(&mut self.model, found.map(|found| found.name));
                walk_stmt(self, stmt);
                self.model = outer;
                return;
            }
            Stmt::FunctionDef(function) => {
                if self.model.is_some() && self.optional == 0 {
                    self.method(function);
                }
                return self.walk_optional(stmt);
            }
            Stmt::Try(_) | Stmt::If(_) => return self.walk_optional(stmt),
            Stmt::ImportFrom(import) => {
                let line = self.lines.of(import.range());
                if import.level == 0 {
                    let name = import.module.as_ref().map_or("", |name| name.as_str());
                    removed::python_import(self.checker, name, line);
                    for name in imported(import, "", &[]) {
                        self.module(&name, line);
                    }
                }
            }
            Stmt::Import(import) => {
                let line = self.lines.of(import.range());
                for alias in &import.names {
                    removed::python_import(self.checker, &alias.name, line);
                    if let Some(name) = alias.name.strip_prefix("odoo.addons.") {
                        self.module(name, line);
                    }
                }
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Subscript(subscript) if is_env(&subscript.value) => {
                // Other things are called `env` too, but their keys have no dots.
                if let Some(name) = ast::text(&subscript.slice).filter(|name| name.contains('.')) {
                    self.env_model(name, subscript.slice.range());
                }
            }
            Expr::Call(call) => self.call(call),
            _ => {}
        }
        walk_expr(self, expr);
    }
}

impl<'a> Code<'a, '_, '_, '_> {
    fn walk_optional(&mut self, stmt: &'a Stmt) {
        self.optional += 1;
        walk_stmt(self, stmt);
        self.optional -= 1;
    }

    /// An import from another module. Python also finds the file without
    /// `depends`, and Odoo itself does this for tools, so it proves nothing.
    fn module(&mut self, path: &str, line: u32) {
        let name = path.split('.').next().unwrap_or(path);
        module::used(self.checker, name, line, Use::Optional);
    }

    /// `env['name']`
    fn env_model(&mut self, name: &str, range: TextRange) {
        let line = self.lines.of(range);
        if self.asks_installed {
            if self.checker.registry.model(name) != crate::index::registry::Lookup::Found {
                self.checker.doubt(MODEL, line);
            }
            return;
        }
        self.checker.model(name, line, Use::Optional);
    }

    fn class(&mut self, class: &'a StmtClassDef, found: &crate::index::python::Model) {
        let line = self.lines.of(class.name.range());
        for (name, value) in class.body.iter().flat_map(ast::assignments) {
            let line_of_name = self.lines.of(value.range());
            let value = constant(value, &self.constants);
            match name {
                "_inherit" => {
                    let single = std::slice::from_ref(value);
                    for part in ast::elements(value).unwrap_or(single) {
                        if let Some(name) = ast::text(part) {
                            let line = self.lines.of(part.range());
                            self.checker.model(name, line, Use::Required);
                        } else {
                            self.checker.doubt(MODEL, self.lines.of(part.range()));
                        }
                    }
                }
                "_inherits" => {
                    let items = value.as_dict_expr().map(|dict| dict.items.as_slice());
                    for key in items
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|i| i.key.as_ref())
                    {
                        if let Some(name) = ast::text(key) {
                            let line = self.lines.of(key.range());
                            self.checker.model(name, line, Use::Required);
                        }
                    }
                }
                _ => {
                    removed::class_attribute(self.checker, name, line_of_name);
                    if let Some((kind, call)) = ast::field_kind(value) {
                        self.field(&found.name, name, kind, call);
                    }
                }
            }
        }
        module::access(self.checker, found, line);
    }

    fn field(&mut self, model: &str, name: &str, kind: &str, call: &ExprCall) {
        let arguments = &call.arguments;
        let keyword = |name: &str| {
            let value = &arguments.find_keyword(name)?.value;
            Some((ast::text(value)?, value.range()))
        };
        if let Some((path, range)) = keyword("related") {
            let line = self.lines.of(range);
            self.checker.field_path(model, path, line, Use::Required);
        }
        if let Some((groups, range)) = keyword("groups")
            && groups != "."
        {
            self.checker.groups(groups, self.lines.of(range));
        }
        if !ast::is_relational(kind) {
            return;
        }
        if let Some(value) = arguments.find_argument_value("comodel_name", 0) {
            let line = self.lines.of(value.range());
            match ast::text(value) {
                Some(comodel) => {
                    if !self.checker.model(comodel, line, Use::Required) {
                        return;
                    }
                }
                None => self.checker.doubt(MODEL, line),
            }
        }
        let Some(comodel) = self.checker.registry.comodel(model, name) else {
            return;
        };
        if kind == "One2many"
            && let Some(value) = arguments.find_argument_value("inverse_name", 1)
            && let Some(inverse) = ast::text(value)
        {
            let line = self.lines.of(value.range());
            self.checker
                .field_path(comodel, inverse, line, Use::Required);
        }
        if let Some(domain) = arguments.find_keyword("domain") {
            self.domain(comodel, &domain.value, Use::Required);
        }
    }

    fn domain(&mut self, model: &str, value: &Expr, usage: Use) {
        if let Some(text) = ast::text(value) {
            let line = self.lines.of(value.range());
            self.checker.domain_text(model, text, line, usage);
        } else {
            let lines = &self.lines;
            self.checker
                .domain(model, value, &|range| lines.of(range), usage);
        }
    }

    /// `@api.depends('partner_id.name')` and similar.
    fn method(&mut self, function: &StmtFunctionDef) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let line = self.lines.of(function.name.range());
        removed::method(self.checker, &function.name, &model, line);
        for decorator in &function.decorator_list {
            let (name, call) = match &decorator.expression {
                Expr::Call(call) => (&*call.func, Some(call)),
                other => (other, None),
            };
            let Expr::Attribute(attribute) = name else {
                continue;
            };
            if ast::last_name(&attribute.value) != Some("api") {
                continue;
            }
            let line = self.lines.of(attribute.range());
            removed::decorator(self.checker, &attribute.attr, line);
            if !matches!(attribute.attr.as_str(), "depends" | "constrains") {
                continue;
            }
            for argument in call.iter().flat_map(|call| &call.arguments.args) {
                let line = self.lines.of(argument.range());
                match ast::text(argument) {
                    Some(path) => {
                        self.checker.field_path(&model, path, line, Use::Required);
                    }
                    None => self.checker.doubt(FIELD, line),
                }
            }
        }
    }

    fn call(&mut self, call: &ExprCall) {
        let Expr::Attribute(function) = &*call.func else {
            return;
        };
        let name = function.attr.as_str();
        let first = call.arguments.args.first();
        match name {
            "ref" if is_env(&function.value) => {
                self.xml_id(first, is_optional_ref(&call.arguments));
            }
            "_for_xml_id" | "has_group" => self.xml_id(first, false),
            _ => {}
        }
        let Some(model) = self.receiver(&function.value) else {
            return;
        };
        let line = self.lines.of(function.attr.range());
        removed::call(self.checker, name, &model, line);
        if SEARCHES.contains(&name)
            && let Some(domain) = call.arguments.find_argument_value("domain", 0)
        {
            let usage = if self.asks_installed {
                Use::Guarded
            } else {
                Use::Optional
            };
            self.domain(&model, domain, usage);
        }
    }

    fn xml_id(&mut self, argument: Option<&Expr>, may_be_missing: bool) {
        let Some(argument) = argument else {
            return;
        };
        let line = self.lines.of(argument.range());
        match ast::text(argument) {
            Some(id) if id.contains('.') && !id.contains(char::is_whitespace) => {
                if !may_be_missing {
                    self.checker.xml_id(id, line, Use::Optional);
                }
            }
            Some(_) => {}
            None => self.checker.doubt(XML_ID, line),
        }
    }

    /// The model of the records in this expression, when it is written there.
    fn receiver(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name(name) if name.id == "self" => self.model.clone(),
            Expr::Subscript(subscript) if is_env(&subscript.value) => {
                ast::text(&subscript.slice).map(Into::into)
            }
            Expr::Call(call) => {
                let function = call.func.as_attribute_expr()?;
                SAME_MODEL
                    .contains(&function.attr.as_str())
                    .then(|| self.receiver(&function.value))?
            }
            _ => None,
        }
    }
}

fn is_env(expr: &Expr) -> bool {
    ast::last_name(expr) == Some("env")
}

/// `env.ref(id, raise_if_not_found=False)` may ask for something missing.
fn is_optional_ref(arguments: &Arguments) -> bool {
    let value = arguments.find_argument_value("raise_if_not_found", 1);
    value.is_some_and(|value| !matches!(value, Expr::BooleanLiteral(value) if value.value))
}
