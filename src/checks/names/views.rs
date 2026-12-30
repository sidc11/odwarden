//! Fields and groups used in views.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use roxmltree::Node;

use crate::index::registry::Path;

use super::data::{line_of, regex, text_of};
use super::python::Lines;
use super::{Checker, FIELD, Use, removed};

/// Views that can be written inside a field.
const VIEWS: [&str; 7] = [
    "form", "list", "tree", "kanban", "graph", "calendar", "pivot",
];

/// `groups` on any element, also when an inherited view sets it.
pub fn groups(checker: &mut Checker, lines: &Lines, node: Node) {
    if let Some(groups) = node.attribute_node("groups") {
        checker.groups(groups.value(), line_of(lines, groups.range().start));
    }
    if is_set(node, "groups") {
        checker.groups(
            node.text().unwrap_or_default(),
            line_of(lines, node.range().start),
        );
    }
}

/// `<attribute name="...">value</attribute>`
fn is_set(node: Node, name: &str) -> bool {
    node.has_tag_name("attribute")
        && node.attribute("name") == Some(name)
        && node.text().is_some_and(|text| !text.trim().is_empty())
}

pub fn view(checker: &mut Checker, lines: &Lines, record: Node) {
    let field = |name: &str| {
        record
            .children()
            .find(|child| child.has_tag_name("field") && child.attribute("name") == Some(name))
    };
    let Some(arch) = field("arch").filter(|arch| arch.attribute("type") == Some("xml")) else {
        return;
    };
    if text_of(record, "type").is_some_and(|(kind, _)| kind == "qweb") {
        return;
    }
    let first = arch.first_element_child();
    if first.is_some_and(|node| node.has_tag_name("t") || node.has_tag_name("qweb")) {
        return;
    }
    old_syntax(checker, lines, arch);
    let Some((model, at)) = text_of(record, "model") else {
        return;
    };
    if checker.registry.fields(model).is_none() {
        checker.model(model, line_of(lines, at), Use::Required);
        return;
    }
    if field("inherit_id").is_some() {
        inherited(checker, lines, arch, model);
    } else {
        for node in arch.children().filter(Node::is_element) {
            nodes(checker, lines, node, model);
        }
    }
}

fn old_syntax(checker: &mut Checker, lines: &Lines, arch: Node) {
    static TREE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|/)tree(?:$|[/\[])"));
    for node in arch.descendants().filter(Node::is_element) {
        let line = line_of(lines, node.range().start);
        let changes = node.attribute("position").is_some();
        for name in ["attrs", "states"] {
            if let Some(attribute) = node.attribute_node(name).filter(|_| !changes) {
                let line = line_of(lines, attribute.range().start);
                removed::view_attribute(checker, name, line);
            }
            if is_set(node, name) {
                removed::view_attribute(checker, name, line);
            }
        }
        let is_tree = node.has_tag_name("tree")
            || node.has_tag_name("xpath")
                && node
                    .attribute("expr")
                    .is_some_and(|path| TREE.is_match(path));
        if is_tree {
            removed::tree_view(checker, line);
        }
    }
}

/// A view that is complete in itself: the model of every element is known.
fn nodes(checker: &mut Checker, lines: &Lines, node: Node, model: &str) {
    let mut inner = Some(model.to_owned());
    let line = |name: &str| {
        let attribute = node.attribute_node(name);
        line_of(lines, attribute.map_or(node.range(), |a| a.range()).start)
    };
    match node.tag_name().name() {
        "field" => {
            if let Some(name) = node.attribute("name") {
                inner = checker.field_path(model, name, line("name"), Use::Required);
                if let (Some(comodel), Some(domain)) = (&inner, node.attribute("domain")) {
                    checker.domain_text(comodel, domain, line("domain"), Use::Required);
                }
                if let Some(domain) = node.attribute("filter_domain") {
                    checker.domain_text(model, domain, line("filter_domain"), Use::Required);
                }
            }
        }
        "groupby" => {
            if let Some(name) = node.attribute("name") {
                inner = checker.field_path(model, name, line("name"), Use::Required);
            }
        }
        "filter" => filter(checker, node, model, &line),
        _ => {}
    }
    let is_field = matches!(node.tag_name().name(), "field" | "groupby");
    for child in node.children().filter(Node::is_element) {
        let is_view = VIEWS.contains(&child.tag_name().name());
        match &inner {
            Some(inner) if is_field && (is_view || node.has_tag_name("groupby")) => {
                nodes(checker, lines, child, inner);
            }
            _ if is_field => {}
            _ => nodes(checker, lines, child, model),
        }
    }
}

fn filter(checker: &mut Checker, node: Node, model: &str, line: &dyn Fn(&str) -> u32) {
    static GROUP_BY: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"["']group_by["']\s*:\s*["']([\w.]+)(?::\w+)?["']"#));
    if let Some(domain) = node.attribute("domain") {
        checker.domain_text(model, domain, line("domain"), Use::Required);
    }
    if let Some(date) = node.attribute("date") {
        checker.field_path(model, date, line("date"), Use::Required);
    }
    if let Some(found) = node
        .attribute("context")
        .and_then(|context| GROUP_BY.captures(context))
    {
        checker.field_path(model, &found[1], line("context"), Use::Required);
    }
}

/// A view that changes another one. Its elements can end up in the view of the
/// model, or in a list inside one of its fields. Only a field that exists in
/// none of those places is certainly wrong.
fn inherited(checker: &mut Checker, lines: &Lines, arch: Node, model: &str) {
    let mut models = BTreeSet::from([model.to_owned()]);
    let mut open = false;
    let mut last = models.clone();
    for _ in 0..2 {
        let mut next = BTreeSet::new();
        for name in &last {
            let Some(fields) = checker.registry.fields(name) else {
                continue;
            };
            open |= fields.open;
            for (field, info) in &fields.by_name {
                if matches!(info.kind, "One2many" | "Many2many" | "") {
                    let comodel = checker.registry.comodel(name, field);
                    next.extend(comodel.map(ToOwned::to_owned));
                }
            }
        }
        last = next.difference(&models).cloned().collect();
        models.extend(next);
    }
    let mut todo: Vec<Node> = arch.children().filter(Node::is_element).collect();
    while let Some(node) = todo.pop() {
        if node.has_tag_name("field")
            && let Some(name) = node.attribute_node("name")
        {
            let line = line_of(lines, name.range().start);
            let mut missing = 0;
            let mut target = None;
            for candidate in &models {
                match checker.registry.path(candidate, name.value()) {
                    Path::Missing { .. } => missing += 1,
                    Path::Found(found) => target = target.or(found.map(ToOwned::to_owned)),
                    Path::Unsure => {}
                }
            }
            if missing == models.len() {
                if open {
                    checker.doubt(FIELD, line);
                } else {
                    checker.unknown_field(name.value(), model, line, Use::Required);
                }
            }
            // A complete list or form inside a new field.
            if node.attribute("position").is_none() {
                let own = checker.registry.comodel(model, name.value());
                for child in node.children().filter(Node::is_element) {
                    if VIEWS.contains(&child.tag_name().name())
                        && let Some(comodel) = own
                    {
                        nodes(checker, lines, child, comodel);
                    }
                }
                continue;
            }
        }
        todo.extend(node.children().filter(Node::is_element));
    }
}
