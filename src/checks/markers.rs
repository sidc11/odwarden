//! Conflict markers that were left in a file after a merge.

use crate::finding::Finding;
use crate::git::snapshot::{File, lines};

use super::extension;

const RULE: &str = "git/merge-marker";
const FIX: &str = "Resolve the conflict and delete the marker lines.";

/// In these files a single leftover marker cannot be meant as text.
const CODE: [&str; 17] = [
    "py", "xml", "js", "ts", "css", "scss", "less", "html", "csv", "po", "pot", "json", "toml",
    "yml", "yaml", "sql", "sh",
];

pub fn check(file: &File) -> Vec<Finding> {
    find(file)
        .into_iter()
        .filter(|lines| lines.iter().any(|&line| file.is_changed(line)))
        .map(|lines| {
            let message = if lines.len() > 1 {
                "This merge conflict is not resolved."
            } else {
                "A merge conflict marker was left in the file."
            };
            Finding::fact(RULE, &file.path, lines[0], message.to_owned(), FIX)
        })
        .collect()
}

/// The marker lines of each conflict: a full one, or a single leftover marker.
fn find(file: &File) -> Vec<Vec<u32>> {
    let kind = extension(&file.path);
    let is_code = CODE.contains(&kind.as_str());
    let has_fences = kind == "md";
    let mut found = Vec::new();
    let mut open: Vec<u32> = Vec::new();
    let mut in_fence = false;

    for (number, line) in (1u32..).zip(lines(&file.content)) {
        // Documentation may show a conflict as an example in a code block.
        if has_fences && (line.starts_with(b"```") || line.starts_with(b"~~~")) {
            in_fence = !in_fence;
        }
        if in_fence {
            continue;
        }
        if line.starts_with(b"<<<<<<< ") {
            if let Some(&first) = open.first().filter(|_| is_code) {
                found.push(vec![first]);
            }
            open = vec![number];
        } else if line == b"=======" && open.len() == 1 {
            open.push(number);
        } else if line.starts_with(b">>>>>>> ") {
            if open.len() == 2 {
                open.push(number);
                found.push(std::mem::take(&mut open));
            } else if is_code {
                found.push(vec![number]);
            }
        }
    }
    if let Some(&first) = open.first().filter(|_| is_code) {
        found.push(vec![first]);
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::snapshot::Previous;

    const CONFLICT: &str = "a\n<<<<<<< HEAD\nb\n=======\nc\n>>>>>>> topic\n";

    fn found_lines(path: &str, content: &str) -> Vec<u32> {
        let file = File::new(path.into(), content.into(), None);
        check(&file).iter().map(|finding| finding.line).collect()
    }

    #[test]
    fn a_full_conflict_is_one_finding_in_any_text_file() {
        assert_eq!(found_lines("a.py", CONFLICT), [2]);
        assert_eq!(found_lines("notes.txt", CONFLICT), [2]);
        assert_eq!(found_lines("a.js", &CONFLICT.replace('\n', "\r\n")), [2]);
    }

    #[test]
    fn a_single_marker_counts_only_in_code() {
        assert_eq!(found_lines("a.xml", "<a>\n>>>>>>> topic\n</a>"), [2]);
        assert_eq!(found_lines("a.scss", "<<<<<<< HEAD\na {}\n"), [1]);
        assert!(found_lines("mail.txt", ">>>>>>> quoted\n").is_empty());
    }

    #[test]
    fn normal_text_is_not_a_conflict() {
        assert!(found_lines("a.rst", "Title\n=======\n\nText\n").is_empty());
        assert!(found_lines("a.py", "x = 1\n# =======\n>>> x\n").is_empty());
        assert!(found_lines("a.md", &format!("```\n{CONFLICT}```\n")).is_empty());
    }

    #[test]
    fn an_old_marker_is_not_reported_again() {
        let previous = Previous {
            path: "a.txt".into(),
            content: CONFLICT.into(),
        };
        let file = File::new(
            "a.txt".into(),
            format!("{CONFLICT}new\n").into(),
            Some(previous),
        );
        assert!(check(&file).is_empty());
    }
}
