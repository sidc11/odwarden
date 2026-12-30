//! Template directives that no longer exist in Odoo 20.

use roxmltree::Node;

use crate::finding::Finding;
use crate::git::snapshot::File;

use super::{extension, line_at, syntax};

const RULE: &str = "template/t-raw";
const FIX: &str = "Use `t-out`. HTML that must not be escaped has to be a `Markup` value \
                   (`markup()` in JavaScript).";

pub fn check(file: &File) -> Vec<Finding> {
    let content = file.content.as_slice();
    if extension(&file.path) != "xml" || !contains(content, b"t-raw") {
        return Vec::new();
    }
    // `syntax` reports files that cannot be read.
    let Ok(text) = std::str::from_utf8(content) else {
        return Vec::new();
    };
    let body = text.trim_start_matches('\u{feff}');
    let Ok(document) = syntax::parse_xml(body) else {
        return Vec::new();
    };
    document
        .descendants()
        .filter_map(position)
        .map(|offset| line_at(body.as_bytes(), offset))
        .filter(|&line| file.is_changed(line))
        .map(|line| {
            let message = "`t-raw` does not exist in Odoo 20, so this content is not shown.";
            Finding::fact(RULE, &file.path, line, message.to_owned(), FIX)
        })
        .collect()
}

/// Where an element uses the directive, or sets it on an inherited view.
fn position(node: Node) -> Option<usize> {
    if let Some(attribute) = node.attributes().find(|a| a.name() == "t-raw") {
        return Some(attribute.range().start);
    }
    // Without a value, the inherited attribute is removed, which is correct.
    let sets_it = node.has_tag_name("attribute")
        && node.attribute("name") == Some("t-raw")
        && node.text().is_some_and(|text| !text.trim().is_empty());
    sets_it.then(|| node.range().start)
}

fn contains(content: &[u8], word: &[u8]) -> bool {
    content.windows(word.len()).any(|part| part == word)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(path: &str, content: &str) -> Vec<u32> {
        let file = File::new(path.into(), content.into(), None);
        check(&file).iter().map(|finding| finding.line).collect()
    }

    #[test]
    fn the_directive_is_found_on_its_own_line() {
        let own = "\u{feff}<templates>\n<t\n  t-raw=\"value\"/>\n</templates>";
        assert_eq!(found("a.xml", own), [3]);
        let inherited = "<odoo>\n<attribute name=\"t-raw\">value</attribute>\n</odoo>";
        assert_eq!(found("a.xml", inherited), [2]);
    }

    #[test]
    fn other_mentions_are_fine() {
        for xml in [
            "<t t-out=\"value\"/>",
            "<t t-att-raw-value=\"value\"/>",
            "<a><!-- <t t-raw=\"value\"/> --></a>",
            "<xpath expr=\"//t[@t-raw]\" position=\"replace\"/>",
            "<attribute name=\"t-raw\"/>",
            "<p>Write t-out, not t-raw=\"x\".</p>",
        ] {
            assert!(found("a.xml", xml).is_empty(), "{xml}");
        }
        assert!(found("a.md", "<t t-raw=\"value\"/>").is_empty());
    }
}
