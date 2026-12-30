//! Names used in XML and CSV data files.

use std::sync::LazyLock;

use regex::Regex;
use roxmltree::Node;

use crate::checks::syntax::parse_xml;
use crate::index::data::{creates, csv_model, csv_rows, full_id, is_data};
use crate::index::registry::Lookup;

use super::python::Lines;
use super::{Checker, Use, removed, views};

pub fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("patterns are tested")
}

/// `ref('sale.order')` without a second argument, which can make it optional.
static REF: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?:^|[^\w.])ref\(\s*["']([\w.\-]+)["']\s*\)"#));
/// `%(sale.action)d`
static INSERTED: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^%])%\(([\w.\-]+)\)[ds]"));

/// The start of a node or attribute as a line number.
pub fn line_of(lines: &Lines, at: usize) -> u32 {
    let at = u32::try_from(at).unwrap_or(u32::MAX);
    lines.of(ruff_text_size::TextRange::empty(at.into()))
}

pub fn xml(checker: &mut Checker, source: &str) {
    // Odoo only reads the files in the manifest; code may load others in its
    // own way.
    if !is_listed(checker) {
        return;
    }
    let Ok(document) = parse_xml(source) else {
        return;
    };
    let root = document.root_element();
    if !is_data(root) {
        return;
    }
    let lines = Lines::new(source);
    let mut todo: Vec<Node> = vec![root];
    while let Some(node) = todo.pop() {
        match node.tag_name().name() {
            "odoo" | "openerp" | "data" => {
                todo.extend(node.children().filter(Node::is_element));
            }
            "record" => record(checker, &lines, node),
            "template" => template(checker, &lines, node),
            "menuitem" => menuitem(checker, &lines, node),
            "function" => {
                if let Some(model) = node.attribute_node("model") {
                    let line = line_of(&lines, model.range().start);
                    checker.model(model.value(), line, Use::Required);
                }
            }
            _ => {}
        }
    }
}

fn is_off(node: Node, attribute: &str) -> bool {
    node.attribute(attribute)
        .is_some_and(|value| matches!(value.to_lowercase().as_str(), "0" | "false" | "off"))
}

fn record(checker: &mut Checker, lines: &Lines, node: Node) {
    let Some(model) = node.attribute_node("model") else {
        return;
    };
    let line = line_of(lines, model.range().start);
    let name = model.value();
    if removed::access_model(checker, name, line) {
        return;
    }
    // Without `forcecreate`, a record with a missing reference is skipped.
    let may_be_skipped = is_off(node, "forcecreate");
    if let Some(id) = node.attribute_node("id") {
        let full = full_id(checker.registry.module, id.value());
        if !creates(checker.registry.module, &full, node) && !may_be_skipped {
            let line = line_of(lines, id.range().start);
            checker.xml_id(&full, line, Use::Required);
        }
    }
    if !checker.model(name, line, Use::Required) {
        return;
    }
    for field in node.children().filter(|child| child.has_tag_name("field")) {
        let Some(attribute) = field.attribute_node("name") else {
            continue;
        };
        let line = line_of(lines, attribute.range().start);
        // `name@fr` is a translation.
        if !attribute.value().contains('@') {
            checker.field_path(name, attribute.value(), line, Use::Required);
        }
        if !may_be_skipped {
            references(checker, lines, field);
        }
        // Records inside a one2many field.
        for child in field
            .children()
            .filter(|child| child.has_tag_name("record"))
        {
            record(checker, lines, child);
        }
    }
    match name {
        "ir.ui.view" => views::view(checker, lines, node),
        "ir.actions.act_window" => action(checker, lines, node),
        "ir.filters" | "ir.access" => {
            let model = text_of(node, "model_id").map(|(model, _)| model.to_owned());
            if let (Some(model), Some((domain, line))) = (model, text_of(node, "domain")) {
                checker.domain_text(&model, domain, line_of(lines, line), Use::Required);
            }
        }
        _ => {}
    }
}

/// The text of a field of a record, with its position.
pub fn text_of<'a>(record: Node<'a, '_>, name: &str) -> Option<(&'a str, usize)> {
    let field = record
        .children()
        .find(|child| child.has_tag_name("field") && child.attribute("name") == Some(name))?;
    Some((field.text()?.trim(), field.range().start))
}

fn action(checker: &mut Checker, lines: &Lines, node: Node) {
    if let Some((modes, at)) = text_of(node, "view_mode")
        && modes.split(',').any(|mode| mode == "tree")
    {
        removed::tree_view(checker, line_of(lines, at));
    }
    let Some((model, at)) = text_of(node, "res_model") else {
        return;
    };
    if checker.model(model, line_of(lines, at), Use::Required)
        && let Some((domain, at)) = text_of(node, "domain")
    {
        checker.domain_text(model, domain, line_of(lines, at), Use::Required);
    }
}

/// XML ids in `ref`, `eval` and `%(id)d` of a field.
fn references(checker: &mut Checker, lines: &Lines, field: Node) {
    if let Some(id) = field.attribute_node("ref")
        && !id.value().is_empty()
    {
        let line = line_of(lines, id.range().start);
        checker.xml_id(id.value(), line, Use::Required);
    }
    for name in ["eval", "search"] {
        if let Some(value) = field.attribute_node(name) {
            let line = line_of(lines, value.range().start);
            for found in REF.captures_iter(value.value()) {
                checker.xml_id(&found[1], line, Use::Required);
            }
        }
    }
    // Odoo replaces `%(id)d` only in fields with this type.
    if !matches!(field.attribute("type"), Some("xml" | "html")) {
        return;
    }
    inserted(checker, lines, field);
}

pub fn inserted(checker: &mut Checker, lines: &Lines, root: Node) {
    for node in root.descendants().filter(Node::is_element) {
        for attribute in node.attributes() {
            for found in INSERTED.captures_iter(attribute.value()) {
                let line = line_of(lines, attribute.range().start);
                checker.xml_id(&found[1], line, Use::Required);
            }
        }
        views::groups(checker, lines, node);
    }
}

fn template(checker: &mut Checker, lines: &Lines, node: Node) {
    if let Some(parent) = node.attribute_node("inherit_id")
        && !is_off(node, "forcecreate")
    {
        let line = line_of(lines, parent.range().start);
        checker.xml_id(parent.value(), line, Use::Required);
    }
    inserted(checker, lines, node);
}

fn menuitem(checker: &mut Checker, lines: &Lines, node: Node) {
    for name in ["parent", "action"] {
        if let Some(id) = node.attribute_node(name)
            && !id.value().is_empty()
        {
            let line = line_of(lines, id.range().start);
            checker.xml_id(id.value(), line, Use::Required);
        }
    }
    views::groups(checker, lines, node);
    for child in node
        .children()
        .filter(|child| child.has_tag_name("menuitem"))
    {
        menuitem(checker, lines, child);
    }
}

fn is_listed(checker: &Checker) -> bool {
    let registry = checker.registry;
    let manifest = registry.index.modules[registry.module].manifest();
    manifest.is_some_and(|manifest| manifest.data.iter().any(|file| file == checker.path))
}

pub fn csv(checker: &mut Checker, source: &str) {
    let model = csv_model(checker.path).to_owned();
    if model == "ir.model.access" || model == "ir.rule" {
        removed::access_model(checker, &model, 1);
        return;
    }
    if !is_listed(checker) {
        return;
    }
    let rows = csv_rows(source);
    let Some((header, rows)) = rows.split_first() else {
        return;
    };
    if !checker.model(&model, header.line, Use::Required) {
        return;
    }
    let mut references = Vec::new();
    for (at, column) in header.cells.iter().enumerate() {
        if column.contains('@') || column.is_empty() {
            continue;
        }
        let (path, by_id) = match column
            .strip_suffix("/id")
            .or_else(|| column.strip_suffix(":id"))
        {
            Some(path) => (path, true),
            None => (
                column.trim_end_matches("/.id").trim_end_matches(".id"),
                false,
            ),
        };
        if !path.is_empty() {
            checker.field_path(&model, &path.replace('/', "."), header.line, Use::Required);
        }
        if by_id {
            references.push(at);
        }
    }
    let position = |name: &str| header.cells.iter().position(|cell| cell == name);
    let access = (model == "ir.access").then(|| (position("model_id"), position("domain")));
    for row in rows {
        for id in references.iter().filter_map(|at| row.cells.get(*at)) {
            for id in id.split(',').filter(|id| !id.trim().is_empty()) {
                checker.xml_id(id, row.line, Use::Required);
            }
        }
        let Some((Some(model), domain)) = access else {
            continue;
        };
        let Some(name) = row.cells.get(model).filter(|name| name.contains('.')) else {
            continue;
        };
        if checker.registry.model(name) == Lookup::Found {
            if let Some(domain) = domain.and_then(|at| row.cells.get(at)) {
                checker.domain_text(name, domain, row.line, Use::Required);
            }
        } else {
            checker.model(name, row.line, Use::Required);
        }
    }
}
