//! Syntax trees for finding code patterns. The parser accepts broken code, so
//! `syntax` decides whether a file is valid, not this module.

use std::path::Path;

use tree_sitter::{Node, Parser, Tree};

use super::extension;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Python,
    JavaScript,
}

impl Language {
    pub fn of(path: &Path) -> Option<Self> {
        match extension(path).as_str() {
            "py" => Some(Self::Python),
            "js" | "mjs" => Some(Self::JavaScript),
            _ => None,
        }
    }
}

pub fn parse(language: Language, content: &[u8]) -> Option<Tree> {
    let grammar = match language {
        Language::Python => tree_sitter_python::LANGUAGE,
        Language::JavaScript => tree_sitter_javascript::LANGUAGE,
    };
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.into())
        .expect("the grammars fit the library version");
    parser.parse(content, None)
}

/// Calls `visit` for every node, with its parents from the root down. It does
/// not call itself, so deeply nested code cannot exhaust the stack.
pub fn walk<'tree>(tree: &'tree Tree, mut visit: impl FnMut(Node<'tree>, &[Node<'tree>])) {
    let mut cursor = tree.walk();
    let mut parents = Vec::new();
    loop {
        let node = cursor.node();
        visit(node, &parents);
        if cursor.goto_first_child() {
            parents.push(node);
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            parents.pop();
        }
    }
}

/// The source of a node; empty when it is not UTF-8.
pub fn text<'a>(node: Node, content: &'a [u8]) -> &'a str {
    node.utf8_text(content).unwrap_or_default()
}

/// The source of a named part of a node; empty when there is none.
pub fn field<'a>(node: Node, name: &str, content: &'a [u8]) -> &'a str {
    node.child_by_field_name(name)
        .map_or("", |part| text(part, content))
}

/// First line of a node, counted from 1.
pub fn line(node: Node) -> u32 {
    u32::try_from(node.start_position().row).unwrap_or(u32::MAX - 1) + 1
}

/// The arguments of a call, without comments.
pub fn arguments<'tree>(call: Node<'tree>) -> Vec<Node<'tree>> {
    let Some(list) = call.child_by_field_name("arguments") else {
        return Vec::new();
    };
    // `f(x for x in y)` has the generator itself in place of a list.
    if list.kind() == "generator_expression" {
        return vec![list];
    }
    let mut cursor = list.walk();
    list.named_children(&mut cursor)
        .filter(|node| node.kind() != "comment")
        .collect()
}
