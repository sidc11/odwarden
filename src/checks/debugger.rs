//! Debugger stops that were forgotten in the code. A stop that is clearly meant
//! to be there, such as in a debug mode, is not a problem but a hint.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::bytes::Regex;
use tree_sitter::{Node, Tree};

use crate::finding::Finding;
use crate::git::snapshot::{File, lines};

use super::tree::{self, Language};
use super::{is_third_party, line_at};

const RULE: &str = "correctness/debugger";
const FIX: &str = "Delete this line.";
const DEBUGGERS: [&str; 4] = ["pdb", "ipdb", "pudb", "wdb"];

pub struct Stop {
    pub line: u32,
    /// Behind a debug condition, or marked as intended for a linter.
    pub deliberate: bool,
}

pub fn check(file: &File) -> Vec<Finding> {
    find(file)
        .into_iter()
        .filter(|stop| !stop.deliberate && file.is_changed(stop.line))
        .map(|stop| {
            let message = "A debugger stop was left in the code. It halts the program here.";
            Finding::fact(RULE, &file.path, stop.line, message.to_owned(), FIX)
        })
        .collect()
}

/// Every debugger stop, also in unchanged lines.
pub fn find(file: &File) -> Vec<Stop> {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:breakpoint|set_trace|debugger)\b").expect("pattern is tested")
    });
    let Some(language) = Language::of(&file.path) else {
        return Vec::new();
    };
    // Most files stop here, without being parsed.
    if is_third_party(&file.path) || !WORDS.is_match(&file.content) {
        return Vec::new();
    }
    // In code that is not fully understood, a match could be something else.
    let Some(tree) =
        tree::parse(language, &file.content).filter(|tree| !tree.root_node().has_error())
    else {
        return Vec::new();
    };
    let content = file.content.as_slice();
    let names = match language {
        Language::Python => Names::collect(&tree, content),
        Language::JavaScript => Names::default(),
    };
    let mut stops = Vec::new();
    tree::walk(&tree, |node, parents| {
        let is_stop = match language {
            Language::Python => node.kind() == "call" && names.is_stop(node, content),
            Language::JavaScript => node.kind() == "debugger_statement",
        };
        if is_stop {
            let line = tree::line(node);
            stops.push(Stop {
                line,
                deliberate: in_debug_mode(parents, content) || is_marked(content, line),
            });
        }
    });
    stops
}

/// What the names in a Python file stand for.
#[derive(Default)]
struct Names<'a> {
    /// Names of imported debugger modules.
    modules: HashSet<&'a str>,
    /// Names of an imported `set_trace`.
    functions: HashSet<&'a str>,
    /// The file has its own `breakpoint`.
    own_breakpoint: bool,
}

impl<'a> Names<'a> {
    fn collect(tree: &Tree, content: &'a [u8]) -> Self {
        let mut names = Self::default();
        tree::walk(tree, |node, parents| match node.kind() {
            "import_statement" => {
                for (name, alias) in imported(node, content) {
                    if DEBUGGERS.contains(&name) {
                        names.modules.insert(alias);
                    }
                }
            }
            "import_from_statement" => {
                let module = tree::field(node, "module_name", content);
                for (name, alias) in imported(node, content) {
                    if DEBUGGERS.contains(&module) && name == "set_trace" {
                        names.functions.insert(alias);
                    }
                }
            }
            "identifier" if tree::text(node, content) == "breakpoint" => {
                let parent = parents.last().expect("a name is never the root");
                let is_called =
                    parent.kind() == "call" && parent.child_by_field_name("function") == Some(node);
                let is_attribute = parent.kind() == "attribute"
                    && parent.child_by_field_name("attribute") == Some(node);
                names.own_breakpoint |= !is_called && !is_attribute;
            }
            _ => {}
        });
        names
    }

    fn is_stop(&self, call: Node, content: &[u8]) -> bool {
        let Some(function) = call.child_by_field_name("function") else {
            return false;
        };
        if function.kind() == "identifier" {
            let name = tree::text(function, content);
            return (name == "breakpoint" && !self.own_breakpoint) || self.functions.contains(name);
        }
        if tree::field(function, "attribute", content) != "set_trace" {
            return false;
        }
        let object = tree::field(function, "object", content);
        // The one-line form: `__import__('pdb').set_trace()`.
        let inline = object
            .strip_prefix("__import__(")
            .and_then(|rest| rest.strip_suffix(')'))
            .map(|name| name.trim_matches(['"', '\'', ' ']));
        self.modules.contains(object) || inline.is_some_and(|name| DEBUGGERS.contains(&name))
    }
}

/// The imported names, each with the name it gets in this file.
fn imported<'a>(statement: Node, content: &'a [u8]) -> Vec<(&'a str, &'a str)> {
    let mut cursor = statement.walk();
    statement
        .children_by_field_name("name", &mut cursor)
        .map(|node| {
            if node.kind() == "aliased_import" {
                let name = tree::field(node, "name", content);
                (name, tree::field(node, "alias", content))
            } else {
                (tree::text(node, content), tree::text(node, content))
            }
        })
        .collect()
}

/// Whether a condition or function around the stop is about debugging.
fn in_debug_mode(parents: &[Node], content: &[u8]) -> bool {
    parents.iter().any(|parent| {
        let part = match parent.kind() {
            "if_statement" | "elif_clause" | "while_statement" => "condition",
            "function_definition" | "function_declaration" | "method_definition" => "name",
            _ => return false,
        };
        let text = tree::field(*parent, part, content).to_lowercase();
        text.contains("debug")
    })
}

/// Whether a comment tells a linter that this stop is intended.
fn is_marked(content: &[u8], line: u32) -> bool {
    static WHOLE_FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"/\*\s*eslint-disable\s[^*]*no-debugger").expect("pattern is tested")
    });
    static SAME_LINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"eslint-disable-line|#\s*noqa").expect("pattern is tested"));
    static LINE_ABOVE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("eslint-disable-next-line").expect("pattern is tested"));
    let near = (1u32..)
        .zip(lines(content))
        .skip_while(|(number, _)| *number + 1 < line)
        .take_while(|(number, _)| *number <= line)
        .any(|(number, text)| {
            let mark = if number == line {
                &SAME_LINE
            } else {
                &LINE_ABOVE
            };
            mark.is_match(text)
        });
    near || WHOLE_FILE
        .find(content)
        .is_some_and(|found| line_at(content, found.start()) < line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(path: &str, content: &str) -> Vec<u32> {
        let file = File::new(path.into(), content.into(), None);
        check(&file).iter().map(|finding| finding.line).collect()
    }

    #[test]
    fn forgotten_stops_are_found() {
        for code in [
            "x = 1\nbreakpoint()\n",
            "import pdb\npdb.set_trace()\n",
            "import os\nimport ipdb as p; p.set_trace()\n",
            "from pudb import set_trace as stop\nstop()\n",
            "def f():\n    __import__('pdb').set_trace()\n",
            "import a  # noqa\nbreakpoint()\n",
        ] {
            assert_eq!(found("a.py", code), [2], "{code}");
        }
        assert_eq!(found("a.js", "f(() => {\n    debugger;\n});\n"), [2]);
    }

    #[test]
    fn other_uses_of_the_words_are_not_stops() {
        for code in [
            "# breakpoint()\nx = 'breakpoint()'\n",
            "import pdb\n",
            "self.breakpoint()\n",
            "def breakpoint():\n    pass\n\nbreakpoint()\n",
            "from .css import breakpoint\nbreakpoint()\n",
            "tracer.set_trace()\n",
            "set_trace()\n",
        ] {
            assert!(found("a.py", code).is_empty(), "{code}");
        }
        for code in [
            "// debugger;\nx = 'debugger;';\n",
            "x = { debugger: 1 }.debugger;\n",
            "x = `\ndebugger;\n`;\n",
        ] {
            assert!(found("a.js", code).is_empty(), "{code}");
        }
        assert!(found("a.txt", "debugger;\nbreakpoint()\n").is_empty());
        let library = "sale/static/lib/chart/chart.js";
        assert!(found(library, "debugger;\n").is_empty());
    }

    #[test]
    fn deliberate_stops_are_not_facts() {
        for (path, code) in [
            ("a.py", "def _debug_trace(self):\n    breakpoint()\n"),
            ("a.py", "if config['debug']:\n    breakpoint()\n"),
            ("a.py", "breakpoint()  # noqa: T100\n"),
            ("a.js", "if (this.debugMode) {\n    debugger;\n}\n"),
            (
                "a.js",
                "// eslint-disable-next-line no-debugger\ndebugger;\n",
            ),
            ("a.js", "/* eslint-disable no-debugger */\n\n\ndebugger;\n"),
        ] {
            assert!(found(path, code).is_empty(), "{code}");
            let file = File::new(path.into(), code.into(), None);
            assert_eq!(find(&file).len(), 1, "{code}");
        }
    }
}
