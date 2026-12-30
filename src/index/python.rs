//! What a Python file defines: models, fields and methods, and what it imports.

use std::collections::{BTreeSet, HashMap};

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{Expr, Stmt, StmtClassDef, StmtImportFrom};
use serde::{Deserialize, Serialize};

use super::ast;
use super::data::{possible_id, quoted_ids};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PythonFile {
    pub models: Vec<Model>,
    /// Everything imported from modules, as `module.package.name`.
    pub imports: BTreeSet<String>,
    /// Words in code that creates XML ids; one of them may be the id.
    pub possible_ids: BTreeSet<String>,
    /// Data files that are mentioned, for example to load them from a hook.
    pub data_files: BTreeSet<String>,
    /// The file could not be read, so names may be missing.
    pub broken: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Model,
    Transient,
    Abstract,
}

/// One class that defines or extends a model.
#[derive(Debug, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub kind: Kind,
    pub inherit: Vec<String>,
    /// Models whose fields are available through a many2one field.
    pub inherits: Vec<String>,
    pub fields: Vec<Field>,
    pub methods: Vec<String>,
    /// Something is only known at runtime, so there can be more names.
    pub dynamic: bool,
}

impl Model {
    /// Whether this class creates the model, instead of extending it.
    pub fn is_new(&self) -> bool {
        !self.inherit.contains(&self.name)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    /// `Many2one`, `Char` and so on. Empty when it may not be a field.
    pub kind: String,
    pub comodel: Comodel,
    /// The path of a related field.
    pub related: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comodel {
    /// Not written here; another definition of the field has it.
    Unset,
    Named(String),
    /// Computed when Odoo runs.
    Dynamic,
}

/// Reads one file. `path` is relative to the folder of the module.
pub fn read(module: &str, path: &str, source: &str) -> PythonFile {
    let Ok(parsed) = ruff_python_parser::parse_module(source) else {
        return PythonFile {
            broken: true,
            ..PythonFile::default()
        };
    };
    let body = &parsed.syntax().body;
    let mut reader = Reader {
        module,
        package: package(path),
        constants: constants(body),
        creates_ids: ["xml_id", "xmlid", "ir.model.data"]
            .iter()
            .any(|word| source.contains(word)),
        file: PythonFile::default(),
    };
    reader.visit_body(body);
    reader.file
}

/// `models.sale` for `models/sale/order.py`, and also for its `__init__.py`.
fn package(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts
}

/// Names of the file that stand for one text or a list of texts.
pub fn constants(body: &[Stmt]) -> HashMap<&str, &Expr> {
    body.iter()
        .flat_map(ast::assignments)
        .filter(|(_, value)| ast::texts(value).is_some())
        .collect()
}

struct Reader<'a> {
    module: &'a str,
    package: Vec<&'a str>,
    constants: HashMap<&'a str, &'a Expr>,
    creates_ids: bool,
    file: PythonFile,
}

impl<'a> Visitor<'a> for Reader<'a> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::ClassDef(class) => {
                let model = model(class, &self.constants);
                self.file.models.extend(model);
            }
            Stmt::ImportFrom(import) => {
                self.file
                    .imports
                    .extend(imported(import, self.module, &self.package))
            }
            Stmt::Import(import) => {
                let names = import.names.iter();
                self.file.imports.extend(
                    names.filter_map(|name| name.name.strip_prefix("odoo.addons.").map(Into::into)),
                );
            }
            _ => {}
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        // `env.ref('sale.order')` uses an id and does not create it.
        if let Expr::Call(call) = expr
            && matches!(
                ast::last_name(&call.func),
                Some("ref" | "has_group" | "_for_xml_id" | "startswith" | "removeprefix")
            )
        {
            self.visit_expr(&call.func);
            for argument in call
                .arguments
                .args
                .iter()
                .filter(|part| ast::text(part).is_none())
            {
                self.visit_expr(argument);
            }
            return;
        }
        if let Some(text) = ast::text(expr) {
            if is_data_file(text) {
                self.file.data_files.insert(text.to_owned());
            } else if self.creates_ids {
                self.file.possible_ids.extend(possible_id(text));
                // `INSERT ... concat('code_', id)` in SQL.
                if text.contains("ir_model_data") {
                    self.file.possible_ids.extend(quoted_ids(text));
                }
            }
        }
        // `f'account_{code}'`
        if let Expr::FString(string) = expr
            && self.creates_ids
            && let Some(start) = string
                .value
                .elements()
                .next()
                .and_then(|part| part.as_literal())
        {
            let start = possible_id(&format!("{}{{", start.value));
            self.file.possible_ids.extend(start);
        }
        walk_expr(self, expr);
    }
}

pub fn is_data_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".xml", ".csv"].iter().any(|end| name.ends_with(end)) && !name.contains('\n')
}

/// The absolute names behind an import: `from . import a` in the package
/// `models` of `sale` gives `sale.models` and `sale.models.a`.
pub fn imported(import: &StmtImportFrom, module: &str, package: &[&str]) -> Vec<String> {
    let name = import.module.as_ref().map_or("", |name| name.as_str());
    let base = if import.level == 0 {
        if name == "odoo.addons" {
            let names = import.names.iter();
            return names.map(|alias| alias.name.to_string()).collect();
        }
        let Some(rest) = name.strip_prefix("odoo.addons.") else {
            return Vec::new();
        };
        rest.to_owned()
    } else {
        let up = import.level as usize - 1;
        let Some(kept) = package.len().checked_sub(up) else {
            return Vec::new();
        };
        let mut parts = vec![module];
        parts.extend(&package[..kept]);
        parts.extend((!name.is_empty()).then_some(name));
        parts.join(".")
    };
    let members = import.names.iter();
    let members = members.map(|alias| format!("{base}.{}", alias.name));
    members.chain([base.clone()]).collect()
}

/// The model that a class defines; `None` for every other class.
pub fn model(class: &StmtClassDef, constants: &HashMap<&str, &Expr>) -> Option<Model> {
    let bases = class.arguments.iter().flat_map(|arguments| &arguments.args);
    let kind = bases
        .filter_map(ast::last_name)
        .find_map(|name| match name {
            "Model" | "BaseModel" | "CachedModel" => Some(Kind::Model),
            "TransientModel" => Some(Kind::Transient),
            "AbstractModel" => Some(Kind::Abstract),
            _ => None,
        });
    let mut found = Model {
        name: String::new(),
        kind: kind.unwrap_or(Kind::Model),
        inherit: Vec::new(),
        inherits: Vec::new(),
        fields: Vec::new(),
        methods: Vec::new(),
        // A class that inherits from another class may get names from there.
        dynamic: kind.is_none(),
    };
    let mut own_name = None;
    let mut extends_one = false;
    let mut todo: Vec<&Stmt> = class.body.iter().rev().collect();
    while let Some(stmt) = todo.pop() {
        match stmt {
            Stmt::FunctionDef(function) => {
                found.methods.push(function.name.to_string());
                continue;
            }
            Stmt::If(branch) => {
                todo.extend(&branch.body);
                todo.extend(
                    branch
                        .elif_else_clauses
                        .iter()
                        .flat_map(|clause| &clause.body),
                );
                continue;
            }
            Stmt::For(_) | Stmt::While(_) | Stmt::With(_) | Stmt::Try(_) => {
                found.dynamic = true;
                continue;
            }
            _ => {}
        }
        for (name, value) in ast::assignments(stmt) {
            let value = constant(value, constants);
            match name {
                "_name" => own_name = Some(ast::text(value)?.to_owned()),
                "_inherit" => {
                    extends_one = ast::text(value).is_some();
                    match ast::texts(value) {
                        Some(names) => found.inherit = names.into_iter().map(Into::into).collect(),
                        None => found.dynamic = true,
                    }
                }
                "_inherits" => match value {
                    Expr::Dict(dict) => {
                        for item in &dict.items {
                            match item.key.as_ref().and_then(ast::text) {
                                Some(name) => found.inherits.push(name.to_owned()),
                                None => found.dynamic = true,
                            }
                        }
                    }
                    _ => found.dynamic = true,
                },
                "_register" => return None,
                _ if name.starts_with('_') => {}
                _ => found.fields.push(field(name, value)),
            }
        }
    }
    if kind.is_none() && own_name.is_none() && found.inherit.is_empty() {
        return None;
    }
    found.name = match own_name {
        Some(name) => name,
        None if extends_one => found.inherit[0].clone(),
        None if found.dynamic && found.inherit.is_empty() => return None,
        None => name_of_class(&class.name),
    };
    // `delegate=True` is the other way to write `_inherits`.
    found.inherits.extend(
        class
            .body
            .iter()
            .flat_map(ast::assignments)
            .filter_map(|(_, value)| {
                let (_, call) = ast::field_kind(value)?;
                let delegate = call.arguments.find_keyword("delegate")?;
                matches!(&delegate.value, Expr::BooleanLiteral(value) if value.value)
                    .then(|| call.arguments.find_argument_value("comodel_name", 0))
                    .flatten()
                    .and_then(ast::text)
                    .map(Into::into)
            }),
    );
    Some(found)
}

/// Follows a name that is defined at the top of the file.
pub fn constant<'a>(value: &'a Expr, constants: &HashMap<&str, &'a Expr>) -> &'a Expr {
    match value {
        Expr::Name(name) => constants.get(name.id.as_str()).copied().unwrap_or(value),
        _ => value,
    }
}

/// Without a `_name`, Odoo turns `SaleOrder` into `sale.order`.
fn name_of_class(name: &str) -> String {
    let mut out = String::new();
    let mut previous = '_';
    for letter in name.chars() {
        if letter.is_ascii_uppercase() && previous != '_' {
            out.push('.');
        }
        out.push(letter);
        previous = letter;
    }
    out.to_lowercase()
}

fn field(name: &str, value: &Expr) -> Field {
    let mut field = Field {
        name: name.to_owned(),
        kind: String::new(),
        comodel: Comodel::Unset,
        related: None,
    };
    let Some((kind, call)) = ast::field_kind(value) else {
        field.comodel = Comodel::Dynamic;
        return field;
    };
    kind.clone_into(&mut field.kind);
    let has_unpacking = call
        .arguments
        .keywords
        .iter()
        .any(|word| word.arg.is_none());
    if ast::is_relational(kind) {
        field.comodel = match call.arguments.find_argument_value("comodel_name", 0) {
            Some(value) => match ast::text(value) {
                Some(text) => Comodel::Named(text.to_owned()),
                None => Comodel::Dynamic,
            },
            None if has_unpacking => Comodel::Dynamic,
            None => Comodel::Unset,
        };
    }
    if let Some(related) = call.arguments.find_keyword("related") {
        match ast::text(&related.value) {
            Some(path) => field.related = Some(path.to_owned()),
            None => field.comodel = Comodel::Dynamic,
        }
    }
    field
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models(source: &str) -> Vec<Model> {
        read("sale", "models/a.py", source).models
    }

    #[test]
    fn models_and_fields_are_read() {
        let found = models(
            "BASE = ['mail.thread']\n\
             class Order(models.Model):\n    \
             _name = 'sale.order'\n    \
             _inherit = BASE\n    \
             _inherits = {'res.partner': 'partner_id'}\n    \
             partner_id = fields.Many2one('res.partner', required=True)\n    \
             country_id = fields.Many2one(related='partner_id.country_id')\n    \
             line_ids = fields.One2many(comodel_name=LINE)\n    \
             def action_confirm(self): pass\n",
        );
        let [order] = found.as_slice() else {
            panic!("{found:?}")
        };
        assert_eq!(order.name, "sale.order");
        assert!(order.is_new());
        assert_eq!(order.inherit, ["mail.thread"]);
        assert_eq!(order.inherits, ["res.partner"]);
        assert_eq!(order.methods, ["action_confirm"]);
        assert_eq!(
            order.fields[0].comodel,
            Comodel::Named("res.partner".to_owned())
        );
        assert_eq!(
            order.fields[1].related.as_deref(),
            Some("partner_id.country_id")
        );
        assert_eq!(order.fields[2].comodel, Comodel::Dynamic);
    }

    #[test]
    fn the_name_follows_the_rules_of_odoo() {
        let name = |body: &str| models(&format!("class ResPartner(models.Model):\n    {body}\n"));
        assert_eq!(name("_inherit = 'a.b'")[0].name, "a.b");
        assert!(!name("_inherit = 'a.b'")[0].is_new());
        assert_eq!(name("_inherit = ['a.b']")[0].name, "res.partner");
        assert_eq!(name("_name = _description = 'a.b'")[0].name, "a.b");
        assert_eq!(name("x = 1")[0].name, "res.partner");
        assert!(name("_name = PREFIX + 'x'").is_empty());
        assert!(models("class A(Thing):\n    x = 'a'\n").is_empty());
        assert!(models("class A(Thing):\n    _name = 'a'\n")[0].dynamic);
    }

    #[test]
    fn imports_are_absolute() {
        let file = read(
            "sale",
            "models/a.py",
            "from . import b\nfrom ..tools import c\nfrom odoo.addons.web.d import e\n\
             import odoo.addons.mail.f\nfrom odoo.addons import g\nimport os\n",
        );
        let found: Vec<&str> = file.imports.iter().map(String::as_str).collect();
        assert_eq!(
            found,
            [
                "g",
                "mail.f",
                "sale.models",
                "sale.models.b",
                "sale.tools",
                "sale.tools.c",
                "web.d",
                "web.d.e"
            ]
        );
    }
}
