//! What manifests, XML and CSV files define.

use std::collections::BTreeSet;

use roxmltree::Node;
use ruff_python_ast::Expr;
use serde::{Deserialize, Serialize};

use super::ast;
use crate::checks::syntax::parse_xml;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub depends: Vec<String>,
    /// Odoo installs this module by itself when these are installed.
    pub installs_with: Option<Vec<String>>,
    /// Files in `data` and `demo`.
    pub data: Vec<String>,
    /// Every other XML or CSV file it mentions.
    pub mentioned: Vec<String>,
    pub broken: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DataFile {
    /// Ids this file creates, always as `module.name`.
    pub ids: BTreeSet<String>,
    /// Models that get an access row, written as in an XML id: `sale_order`.
    pub access: BTreeSet<String>,
    /// Models that users open with an action.
    pub shown: BTreeSet<String>,
    /// Words in `<function>` elements, which can create XML ids too.
    pub possible_ids: BTreeSet<String>,
    /// The file could not be read, so names may be missing.
    pub broken: bool,
}

pub fn manifest(source: &str) -> Manifest {
    let parsed = ruff_python_parser::parse_module(source);
    let body = parsed
        .as_ref()
        .map(|parsed| parsed.syntax().body.as_slice());
    let dict = body.unwrap_or_default().iter().find_map(|stmt| match stmt {
        ruff_python_ast::Stmt::Expr(stmt) => stmt.value.as_dict_expr(),
        _ => None,
    });
    let Some(dict) = dict else {
        return Manifest {
            broken: true,
            ..Manifest::default()
        };
    };
    let mut manifest = Manifest::default();
    let mut is_automatic = false;
    for item in &dict.items {
        let key = item.key.as_ref().and_then(ast::text).unwrap_or_default();
        let mut found = Vec::new();
        strings(&item.value, &mut found);
        match key {
            "depends" => manifest.depends = found,
            "auto_install" => match &item.value {
                Expr::BooleanLiteral(value) => is_automatic = value.value,
                Expr::List(_) | Expr::Tuple(_) | Expr::Set(_) => {
                    manifest.installs_with = Some(found);
                }
                _ => {}
            },
            "data" | "demo" => manifest.data.extend(found),
            _ => manifest.mentioned.extend(
                found
                    .into_iter()
                    .filter(|text| super::python::is_data_file(text)),
            ),
        }
    }
    if is_automatic {
        manifest.installs_with = Some(manifest.depends.clone());
    }
    manifest
}

fn strings(value: &Expr, found: &mut Vec<String>) {
    if let Some(text) = ast::text(value) {
        found.push(text.to_owned());
    } else if let Some(parts) = ast::elements(value) {
        parts.iter().for_each(|part| strings(part, found));
    } else if let Expr::Dict(dict) = value {
        dict.items
            .iter()
            .for_each(|item| strings(&item.value, found));
    }
}

/// `module.name` for `name`; an id with a module stays as it is.
pub fn full_id(module: &str, id: &str) -> String {
    if id.contains('.') {
        id.to_owned()
    } else {
        format!("{module}.{id}")
    }
}

pub fn xml(module: &str, source: &str) -> DataFile {
    let mut file = DataFile::default();
    let source = source.trim_start_matches('\u{feff}');
    if source.trim().is_empty() {
        return file;
    }
    let Ok(document) = parse_xml(source) else {
        file.broken = true;
        return file;
    };
    if !is_data(document.root_element()) {
        return file;
    }
    for node in document.descendants().filter(Node::is_element) {
        match node.tag_name().name() {
            "record" => {
                let field = |name: &str| {
                    node.children().find(|child| {
                        child.has_tag_name("field") && child.attribute("name") == Some(name)
                    })
                };
                match node.attribute("model") {
                    Some("ir.access") => {
                        let model = field("model_id");
                        file.access.extend(model.iter().flat_map(models_of_access));
                    }
                    Some("ir.actions.act_window") => {
                        let model = field("res_model").and_then(|node| node.text());
                        file.shown.extend(model.map(|name| name.trim().to_owned()));
                    }
                    _ => {}
                }
            }
            "template" | "menuitem" | "asset" => {}
            "function" => {
                let attributes = node.descendants().flat_map(|node| node.attributes());
                for value in attributes.map(|attribute| attribute.value()) {
                    file.possible_ids.extend(quoted_ids(value));
                }
                continue;
            }
            _ => continue,
        }
        let Some(id) = node.attribute("id").or_else(|| node.attribute("t-name")) else {
            continue;
        };
        let id = full_id(module, id);
        if creates(module, &id, node) {
            file.ids.insert(id);
        }
    }
    file
}

/// The same for every quoted word in a piece of code.
pub fn quoted_ids(code: &str) -> impl Iterator<Item = String> {
    let parts: Vec<&str> = code.split(['"', '\'']).collect();
    let words = (1..parts.len()).step_by(2);
    // `ref('sale.order')` uses an id and does not create it.
    let words = words.filter(|&at| !parts[at - 1].ends_with("ref("));
    let words: Vec<String> = words.filter_map(|at| possible_id(parts[at])).collect();
    words.into_iter()
}

/// A text in code that creates XML ids. `account_%s` becomes `account_*`.
pub fn possible_id(text: &str) -> Option<String> {
    let end = text.find(['%', '{']).unwrap_or(text.len());
    let word = &text[..end];
    let is_word = (3..128).contains(&word.len())
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'));
    let is_open = end < text.len() || word.ends_with('_');
    is_word.then(|| format!("{word}{}", if is_open { "*" } else { "" }))
}

/// An id of another module only updates its record, unless `forcecreate` is set.
/// Menus do not have this rule.
pub fn creates(module: &str, id: &str, node: Node) -> bool {
    if node.has_tag_name("menuitem") {
        return true;
    }
    id.split_once('.').is_some_and(|(owner, _)| owner == module)
        || node
            .attribute("forcecreate")
            .is_some_and(|value| !matches!(value.to_lowercase().as_str(), "0" | "false" | "off"))
}

/// Whether Odoo reads this as a data file, and not as a JavaScript template.
pub fn is_data(root: Node) -> bool {
    matches!(root.tag_name().name(), "odoo" | "openerp" | "data")
}

fn models_of_access(field: &Node) -> Vec<String> {
    let written = field
        .attribute("ref")
        .or_else(|| field.attribute("search"))
        .or_else(|| field.attribute("eval"))
        .or_else(|| field.text());
    written.map(models_in).unwrap_or_default()
}

/// Reads `sale.model_sale_order`, `sale.order` and `[('model', '=', 'sale.order')]`.
/// `sale.model_x` can also be the name of a model, so both meanings count.
fn models_in(written: &str) -> Vec<String> {
    let name = written.rsplit(['"', '\'']).nth(1).unwrap_or(written).trim();
    let id = name
        .strip_prefix("model_")
        .or_else(|| name.split_once(".model_").map(|(_, name)| name));
    let names = [Some(name), id].into_iter().flatten();
    names.filter(|name| !name.is_empty()).map(mangle).collect()
}

/// How a model name appears in an XML id.
pub fn mangle(model: &str) -> String {
    model.replace('.', "_")
}

pub fn csv(module: &str, path: &str, source: &str) -> DataFile {
    let mut file = DataFile::default();
    let rows = csv_rows(source);
    let Some((header, rows)) = rows.split_first() else {
        return file;
    };
    let column = |name: &str| header.cells.iter().position(|cell| cell == name);
    if let Some(at) = column("id") {
        let ids = rows.iter().filter_map(|row| row.cells.get(at));
        file.ids = ids
            .filter(|id| !id.is_empty())
            .map(|id| full_id(module, id))
            .collect();
    }
    if csv_model(path) == "ir.access" {
        let at = header
            .cells
            .iter()
            .position(|cell| matches!(cell.as_str(), "model_id" | "model_id/id" | "model_id:id"));
        file.access = rows
            .iter()
            .filter_map(|row| Some(models_in(row.cells.get(at?)?)))
            .flatten()
            .collect();
    }
    file
}

/// `res.partner` for `data/res.partner-extra.csv`.
pub fn csv_model(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
    name.split('-').next().unwrap_or(name)
}

pub struct Row {
    /// Line on which the row starts, counted from 1.
    pub line: u32,
    pub cells: Vec<String>,
}

/// Rows with at least one value. A quoted cell may contain line breaks.
pub fn csv_rows(source: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut letters = source.trim_start_matches('\u{feff}').chars().peekable();
    let (mut line, mut start, mut quoted) = (1, 1, false);
    let mut cell = String::new();
    let mut cells = Vec::new();
    loop {
        let letter = letters.next();
        if letter == Some('\n') {
            line += 1;
        }
        match letter {
            Some('"') if quoted && letters.peek() == Some(&'"') => {
                letters.next();
                cell.push('"');
            }
            Some('"') if quoted || cell.is_empty() => quoted = !quoted,
            Some(letter) if quoted => cell.push(letter),
            Some(',') => cells.push(std::mem::take(&mut cell)),
            Some('\r') => {}
            Some('\n') | None => {
                cells.push(std::mem::take(&mut cell));
                let cells = std::mem::take(&mut cells);
                if cells.iter().any(|cell| !cell.is_empty()) {
                    rows.push(Row { line: start, cells });
                }
                start = line;
                if letter.is_none() {
                    return rows;
                }
            }
            Some(letter) => cell.push(letter),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_are_read() {
        let found = manifest(
            "# Licence\n{'name': 'A', 'depends': ['sale'], 'data': ['a.xml'],\n\
             'demo': ['b.xml'], 'assets': {'web': [('include', 'c.xml')]}}",
        );
        assert_eq!(found.depends, ["sale"]);
        assert_eq!(found.data, ["a.xml", "b.xml"]);
        assert_eq!(found.mentioned, ["c.xml"]);
        assert!(manifest("{'name': ").broken);
    }

    #[test]
    fn ids_and_access_are_read_from_xml() {
        let found = xml(
            "sale",
            "<odoo><data><record id='a' model='ir.access'>\
             <field name='model_id' ref='model_sale_order'/></record>\
             <record id='web.b' model='x'/><record id='web.c' model='x' forcecreate='1'/>\
             <template id='d'/><menuitem id='e'><menuitem id='f'/></menuitem></data></odoo>",
        );
        let ids: Vec<&str> = found.ids.iter().map(String::as_str).collect();
        assert_eq!(ids, ["sale.a", "sale.d", "sale.e", "sale.f", "web.c"]);
        assert!(found.access.contains("sale_order"));
        assert!(
            xml("sale", "<templates><t t-name='x'/></templates>")
                .ids
                .is_empty()
        );
        assert!(xml("sale", "<odoo>").broken);
    }

    #[test]
    fn access_is_read_from_csv() {
        assert_eq!(models_in("a.model_b"), ["a_model_b", "b"]);
        for value in ["sale.order", "model_sale_order", "sale.model_sale_order"] {
            let source = format!("id,name,model_id\nx,\"a, \"\"b\"\"\",{value}\n");
            let found = csv("sale", "security/ir.access.csv", &source);
            assert!(found.access.contains("sale_order"), "{value}");
            assert!(found.ids.contains("sale.x"));
        }
    }

    #[test]
    fn rows_know_their_line() {
        let rows = csv_rows("a,b\n\n\"1\n2\",3\r\n4,5");
        let found: Vec<_> = rows.iter().map(|row| (row.line, row.cells.len())).collect();
        assert_eq!(found, [(1, 2), (3, 2), (5, 2)]);
        assert_eq!(rows[1].cells[0], "1\n2");
        assert_eq!(csv_model("data/res.partner-extra.csv"), "res.partner");
    }
}
