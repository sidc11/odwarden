//! Hints in JavaScript.

use tree_sitter::Node;

use crate::checks::tree::{self, Language, arguments, field, line, text};

use super::Match;

pub fn find(content: &[u8]) -> Vec<Match> {
    let Some(tree) = tree::parse(Language::JavaScript, content) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    tree::walk(&tree, |node, _| {
        let rule = match node.kind() {
            "assignment_expression" | "augmented_assignment_expression" => {
                let property = node
                    .child_by_field_name("left")
                    .map_or("", |left| field(left, "property", content));
                let value = node.child_by_field_name("right");
                (matches!(property, "innerHTML" | "outerHTML") && !value.is_some_and(is_fixed))
                    .then_some("security/markup")
            }
            "call_expression" => call(node, content),
            "new_expression" if field(node, "constructor", content) == "Function" => {
                Some("security/eval")
            }
            _ => None,
        };
        matches.extend(rule.map(|rule| Match::new(rule, line(node))));
    });
    matches
}

fn call(node: Node, content: &[u8]) -> Option<&'static str> {
    // markup`<b>${name}</b>` escapes its values, so it is safe.
    if node.child_by_field_name("arguments")?.kind() != "arguments" {
        return None;
    }
    let function = node.child_by_field_name("function")?;
    let name = match function.kind() {
        "member_expression" => field(function, "property", content),
        _ => text(function, content),
    };
    let html = match name {
        "eval" if function.kind() == "identifier" => return Some("security/eval"),
        "markup" => 0,
        "insertAdjacentHTML" => 1,
        _ => return None,
    };
    let html = arguments(node).get(html).copied()?;
    (!is_fixed(html)).then_some("security/markup")
}

/// A text without anything filled in.
fn is_fixed(node: Node) -> bool {
    let mut cursor = node.walk();
    match node.kind() {
        "string" => true,
        "template_string" => !node
            .named_children(&mut cursor)
            .any(|part| part.kind() == "template_substitution"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;

    #[test]
    fn each_rule_has_a_match_and_a_non_match() {
        for (rule, bad, good) in [
            ("security/markup", "a.innerHTML = b;", "a.innerHTML = '';"),
            (
                "security/markup",
                "a.outerHTML += b;",
                "a.textContent += b;",
            ),
            ("security/markup", "markup(a);", "markup`<b>${a}</b>`;"),
            (
                "security/markup",
                "markup(`<b>${a}</b>`);",
                "markup(`<b/>`);",
            ),
            (
                "security/markup",
                "a.insertAdjacentHTML('beforeend', b);",
                "a.insertAdjacentHTML('beforeend', '<br/>');",
            ),
            ("security/eval", "eval(a);", "a.eval(b);"),
            ("security/eval", "new Function(a);", "new Map(a);"),
        ] {
            assert_eq!(found("a.js", bad), [format!("1 {rule}")], "{bad}");
            assert!(found("a.js", good).is_empty(), "{good}");
        }
    }
}
