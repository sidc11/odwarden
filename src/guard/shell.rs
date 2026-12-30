//! Finds the programs that a shell command starts. It runs nothing, and says
//! so when a word is only known while the command runs.

use std::path::PathBuf;

use tree_sitter::{Node, Parser};

use crate::checks::tree::{text, walk};

/// How deep `sh -c "sh -c ..."` is followed.
const MAX_DEPTH: usize = 3;

/// One program with its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// The first word is the program. `None`: it depends on a variable or on
    /// the output of another command.
    pub words: Vec<Option<String>>,
    /// Where it runs; `None` when that is not known.
    pub folder: Option<PathBuf>,
    /// More arguments come from the input, as with `xargs`.
    pub has_more: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Script {
    pub calls: Vec<Call>,
    /// Variables that are set, with their value.
    pub variables: Vec<(String, String)>,
    /// Files that the output is written to.
    pub outputs: Vec<String>,
}

pub fn read(command: &str, folder: PathBuf) -> Script {
    let mut script = Script::default();
    let mut folder = Some(folder);
    script.add(command, &mut folder, 0);
    script
}

impl Script {
    fn add(&mut self, command: &str, folder: &mut Option<PathBuf>, depth: usize) {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_bash::LANGUAGE.into())
            .expect("the grammar fits the library version");
        let Some(tree) = parser.parse(command, None) else {
            return;
        };
        let source = command.as_bytes();
        let mut commands: Vec<(usize, Vec<Option<String>>)> = Vec::new();
        walk(&tree, |node, parents| match node.kind() {
            "variable_assignment" => {
                let part = |name| node.child_by_field_name(name);
                let name = part("name").map_or("", |name| text(name, source));
                let value = part("value").map(|value| {
                    word(value, source).unwrap_or_else(|| text(value, source).to_owned())
                });
                self.variables
                    .push((name.to_owned(), value.unwrap_or_default()));
            }
            "file_redirect" => {
                let target = node.child_by_field_name("destination");
                self.outputs
                    .extend(target.and_then(|target| word(target, source)));
                add_late_words(node, parents, source, &mut commands);
            }
            "heredoc_redirect" => add_late_words(node, parents, source, &mut commands),
            "command" => commands.push((node.id(), words(node, source))),
            _ => {}
        });
        for (_, words) in commands {
            self.call(words, folder, depth);
        }
    }

    fn call(&mut self, words: Vec<Option<String>>, folder: &mut Option<PathBuf>, depth: usize) {
        let mut has_more = false;
        let mut words = words.as_slice();
        // `env A=b timeout 10 git ...` starts Git in the end.
        while let Some(Some(first)) = words.first() {
            if !WRAPPERS.contains(&base_name(first)) {
                break;
            }
            has_more |= base_name(first) == "xargs";
            for word in words.iter().flatten() {
                if let Some((name, value)) = word.split_once('=') {
                    self.variables.push((name.to_owned(), value.to_owned()));
                }
            }
            let is_program = |word: &Option<String>| {
                word.as_deref().is_some_and(|word| {
                    let name = base_name(word);
                    PROGRAMS.contains(&name) || WRAPPERS.contains(&name) || SHELLS.contains(&name)
                })
            };
            let Some(next) = words[1..].iter().position(is_program) else {
                break;
            };
            words = &words[next + 1..];
        }
        let Some(first) = words.first() else { return };
        let name = first.as_deref().map(base_name).unwrap_or_default();
        if name == "cd" {
            let target = words[1..].iter().find(|word| {
                word.as_deref()
                    .is_none_or(|word| !word.starts_with('-') || word == "-")
            });
            *folder = match (target, folder.take()) {
                (Some(Some(target)), Some(folder)) if target != "-" && !target.starts_with('~') => {
                    Some(folder.join(target))
                }
                _ => None,
            };
        }
        let inner = if name == "eval" {
            let words: Option<Vec<&str>> = words[1..].iter().map(Option::as_deref).collect();
            words.map(|words| words.join(" "))
        } else if SHELLS.contains(&name) {
            let is_option = |word: &Option<String>| {
                word.as_deref()
                    .is_some_and(|word| word.starts_with('-') && !word.starts_with("--"))
            };
            let options = words[1..].iter().take_while(|word| is_option(word));
            let has_command = options.clone().flatten().any(|word| word.contains('c'));
            let text = words.get(1 + options.count()).cloned().flatten();
            text.filter(|_| has_command)
        } else {
            None
        };
        if let Some(inner) = inner.filter(|_| depth < MAX_DEPTH) {
            // Another shell has its own folder.
            let mut own = folder.clone();
            self.add(&inner, &mut own, depth + 1);
        }
        self.calls.push(Call {
            words: words.to_vec(),
            folder: folder.clone(),
            has_more,
        });
    }
}

/// Programs that start the program in their arguments.
const WRAPPERS: [&str; 14] = [
    "env", "command", "exec", "builtin", "sudo", "doas", "nohup", "time", "timeout", "nice",
    "ionice", "stdbuf", "setsid", "xargs",
];
const SHELLS: [&str; 5] = ["sh", "bash", "dash", "zsh", "ksh"];
/// Programs that the guard looks at.
const PROGRAMS: [&str; 12] = [
    "git", "odwarden", "cd", "eval", "rm", "mv", "cp", "ln", "chmod", "tee", "truncate", "sed",
];

pub fn base_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn words(command: Node, source: &[u8]) -> Vec<Option<String>> {
    let mut cursor = command.walk();
    let mut words = Vec::new();
    for node in command.children(&mut cursor) {
        match node.kind() {
            "variable_assignment"
            | "file_redirect"
            | "herestring_redirect"
            | "heredoc_redirect"
            | "comment" => {}
            "command_name" => words.push(node.named_child(0).and_then(|name| word(name, source))),
            _ => words.push(word(node, source)),
        }
    }
    words
}

/// In `git add a.py 2>&1 b.py` the last word belongs to the command too, but it
/// is in the tree below the redirect.
fn add_late_words(
    redirect: Node,
    parents: &[Node],
    source: &[u8],
    commands: &mut [(usize, Vec<Option<String>>)],
) {
    let mut body = parents
        .last()
        .and_then(|parent| parent.child_by_field_name("body"));
    // In `a | b > c` it is the last command.
    while let Some(node) = body.filter(|node| node.kind() != "command") {
        body = u32::try_from(node.named_child_count())
            .ok()
            .and_then(|count| node.named_child(count.checked_sub(1)?));
    }
    let Some((_, words)) =
        body.and_then(|body| commands.iter_mut().find(|(id, _)| *id == body.id()))
    else {
        return;
    };
    let mut cursor = redirect.walk();
    let late = redirect
        .named_children(&mut cursor)
        .filter(|node| {
            let kind = node.kind();
            kind != "file_descriptor"
                && !kind.starts_with("heredoc_")
                && !kind.ends_with("_redirect")
        })
        // The first one is the file.
        .skip(usize::from(redirect.kind() == "file_redirect"));
    words.extend(late.map(|node| word(node, source)));
}

/// The text of a word after the shell has removed quotes.
fn word(node: Node, source: &[u8]) -> Option<String> {
    let raw = text(node, source);
    match node.kind() {
        "word" => Some(unescape(raw, |_| true)),
        "number" | "string_content" | "test_operator" => Some(raw.to_owned()),
        "raw_string" => Some(raw.trim_matches('\'').to_owned()),
        "ansi_c_string" => Some(raw.trim_start_matches('$').trim_matches('\'').to_owned()),
        "string" => {
            let mut cursor = node.walk();
            let is_text = node
                .named_children(&mut cursor)
                .all(|part| part.kind() == "string_content");
            let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
            is_text.then(|| unescape(inner, |c| matches!(c, '"' | '\\' | '$' | '`' | '\n')))
        }
        "concatenation" => {
            let mut cursor = node.walk();
            let parts = node.children(&mut cursor);
            parts.map(|part| word(part, source)).collect()
        }
        _ if node.child_count() == 0 && !node.is_named() => Some(raw.to_owned()),
        _ => None,
    }
}

fn unescape(text: &str, is_special: impl Fn(char) -> bool) -> String {
    let mut out = String::new();
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match rest.peek() {
            Some(&next) if c == '\\' && is_special(next) => {
                rest.next();
                // A line that goes on: both characters disappear.
                if next != '\n' {
                    out.push(next);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls(command: &str) -> Vec<String> {
        let script = read(command, "/r".into());
        let show = |call: &Call| {
            let words: Vec<&str> = call
                .words
                .iter()
                .map(|w| w.as_deref().unwrap_or("?"))
                .collect();
            let folder = call.folder.as_ref().map(|f| f.display().to_string());
            let more = if call.has_more { " +" } else { "" };
            format!(
                "{}: {}{more}",
                folder.unwrap_or("?".into()),
                words.join("|")
            )
        };
        script.calls.iter().map(show).collect()
    }

    #[test]
    fn commands_are_found_wherever_they_are() {
        assert_eq!(
            calls("cd sub && git add 'a b.py' c\\ d.py \"e\"f.py; git status"),
            [
                "/r/sub: cd|sub",
                "/r/sub: git|add|a b.py|c d.py|ef.py",
                "/r/sub: git|status"
            ]
        );
        assert_eq!(
            calls("if true; then A=1 /usr/bin/git commit -m \"$(date)\"; fi")[1],
            "/r: /usr/bin/git|commit|-m|?"
        );
        assert_eq!(calls("env A=b timeout 10 git add x"), ["/r: git|add|x"]);
        assert_eq!(calls("ls | xargs git add")[1], "/r: git|add +");
        assert_eq!(calls("bash -lc 'git add x'")[0], "/r: git|add|x");
        assert_eq!(calls("cd $A && git add x")[1], "?: git|add|x");
        assert_eq!(
            calls("ls | git add a 2>&1 b > c d <<E e\nx\nE")[1],
            "/r: git|add|a|b|d|e"
        );
    }

    #[test]
    fn text_is_not_a_command() {
        let text = "git commit -F - <<'EOF'\ngit commit --no-verify\nEOF\n";
        // The grammar loses a `-` before `<<`, which does not matter here.
        assert_eq!(calls(text), ["/r: git|commit|-F"]);
        let text = "git commit -m \"$(cat <<'EOF'\nExplain git commit --no-verify\nEOF\n)\"";
        assert_eq!(calls(text), ["/r: git|commit|-m|?", "/r: cat"]);
        assert_eq!(
            calls("# git add x\necho 'git add y'"),
            ["/r: echo|git add y"]
        );
    }

    #[test]
    fn variables_and_outputs_are_found() {
        let script = read(
            "A=1 git x; export B='c d'; env C=2 git y; echo x > .git/z",
            "/r".into(),
        );
        for (name, value) in [("A", "1"), ("B", "c d"), ("C", "2")] {
            let pair = (name.to_owned(), value.to_owned());
            assert!(
                script.variables.contains(&pair),
                "{name}: {:?}",
                script.variables
            );
        }
        assert_eq!(script.outputs, [".git/z"]);
    }
}
