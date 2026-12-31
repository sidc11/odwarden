//! Tells AI agents how to work with OdWarden: the guard in the settings of
//! Claude Code, a skill, and a part of `AGENTS.md`. Everything else in these
//! files belongs to the user and stays exactly as it is.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use jsonc_parser::cst::{CstArray, CstObject, CstRootNode};
use jsonc_parser::{ParseOptions, json};

use crate::files;

const SETTINGS: &str = ".claude/settings.json";
const SKILL: &str = ".claude/skills/odwarden/SKILL.md";
const AGENTS: &str = "AGENTS.md";

const GUARD: &str = "odwarden guard";
const EVENT: &str = "PreToolUse";
const BEGIN: &str = "<!-- >>> odwarden >>> -->\n";
const END: &str = "<!-- <<< odwarden <<< -->\n";
/// Shows that OdWarden wrote the skill and may replace it.
const OWN_SKILL: &str = "<!-- Written by `odwarden agents install`, which also replaces it. -->";

const RULES: &str = "\
1. Stage only the files of this task, then run `odwarden check --format md`. Give it up to five
   minutes, because an AI review can be part of it.
2. Exit code 0 means passed. Exit code 1 means blocked: fix the cause of every BLOCKER with the
   smallest change. The same list is in `.odwarden/report.md`. `odwarden explain <id>` explains
   one problem.
3. Stage the fix and check again. Do this at most 3 times. If it is still blocked, stop, and tell
   the user what is left and what you tried.
4. Exit code 2 means that OdWarden itself failed. Tell the user; do not work around it.

Never use `git commit --no-verify`, and never change `core.hooksPath` or the Git hook. Do not hide a
problem with an `odwarden: ignore` comment and do not run `odwarden wrong`. If you think that a
finding is wrong, explain why and let the user decide.
";

/// What each file is for, in a few words.
pub fn purpose(file: &str) -> &'static str {
    match file {
        SETTINGS => "stops Claude Code when it stages a proven problem or skips the check",
        SKILL => "tells Claude Code how to check and fix",
        _ => "tells other AI agents how to check and fix",
    }
}

/// What happened to a file.
#[derive(Debug, PartialEq)]
pub enum Change {
    Written,
    Unchanged,
    /// A skill with this name that the user wrote or changed.
    KeptOther,
}

/// What will happen to one file. Nothing is written before [`Edit::apply`].
pub struct Edit {
    pub file: &'static str,
    pub change: Change,
    old: Option<String>,
    new: String,
}

impl Edit {
    fn new(file: &'static str, old: Option<String>, new: String) -> Self {
        let change = if old.as_deref().unwrap_or_default() == new {
            Change::Unchanged
        } else {
            Change::Written
        };
        Self {
            file,
            change,
            old,
            new,
        }
    }

    fn kept(file: &'static str) -> Self {
        Self {
            file,
            change: Change::KeptOther,
            old: None,
            new: String::new(),
        }
    }

    pub fn is_new_file(&self) -> bool {
        self.old.is_none()
    }

    pub fn deletes_file(&self) -> bool {
        self.new.trim().is_empty()
    }

    pub fn apply(&self, root: &Path) -> Result<()> {
        if self.change == Change::Written {
            write(root, self.file, &self.new)?;
        }
        Ok(())
    }
}

/// Everything that can fail because of the content fails here, so that not only
/// half of it is installed.
pub fn plan_install(root: &Path) -> Result<Vec<Edit>> {
    let settings = read(root, SETTINGS)?;
    let new_settings = with_guard(settings.as_deref().unwrap_or_default())
        .with_context(|| format!("{SETTINGS} was not changed"))?;
    let agents = read(root, AGENTS)?;
    let new_agents = with_section(agents.as_deref().unwrap_or_default());
    let skill = read(root, SKILL)?;
    let is_other = skill.as_ref().is_some_and(|text| !text.contains(OWN_SKILL));
    Ok(vec![
        Edit::new(SETTINGS, settings, new_settings),
        if is_other {
            Edit::kept(SKILL)
        } else {
            Edit::new(SKILL, skill, skill_text())
        },
        Edit::new(AGENTS, agents, new_agents),
    ])
}

pub fn plan_uninstall(root: &Path) -> Result<Vec<Edit>> {
    let mut plan = Vec::new();
    if let Some(old) = read(root, SETTINGS)? {
        let new = without_guard(&old).with_context(|| format!("{SETTINGS} was not changed"))?;
        plan.push(Edit::new(SETTINGS, Some(old), new));
    }
    if let Some(old) = read(root, SKILL)? {
        plan.push(if old.contains(OWN_SKILL) {
            Edit::new(SKILL, Some(old), String::new())
        } else {
            Edit::kept(SKILL)
        });
    }
    if let Some(old) = read(root, AGENTS)? {
        let new = without_section(&old);
        plan.push(Edit::new(AGENTS, Some(old), new));
    }
    Ok(plan)
}

/// Whether the settings of Claude Code in this repository start the guard.
pub fn has_guard(root: &Path) -> bool {
    let text = read(root, SETTINGS).ok().flatten().unwrap_or_default();
    parse(&text)
        .is_ok_and(|json| groups(&json).is_some_and(|(_, groups)| !guards(&groups).is_empty()))
}

/// The real place of a file. Many projects link `AGENTS.md` to `CLAUDE.md`;
/// the link stays, but it must not lead out of the repository.
fn locate(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    // The nearest part that exists shows where a new file would be.
    let existing = path
        .ancestors()
        .find(|path| path.symlink_metadata().is_ok())
        .unwrap_or(root);
    let real = existing
        .canonicalize()
        .with_context(|| format!("{name} is a broken link"))?;
    if !real.starts_with(root.canonicalize()?) {
        bail!("{name} is a link to a place outside this repository");
    }
    let rest = path.strip_prefix(existing)?;
    Ok(if rest.as_os_str().is_empty() {
        real
    } else {
        real.join(rest)
    })
}

fn read(root: &Path, name: &str) -> Result<Option<String>> {
    let path = locate(root, name)?;
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).with_context(|| format!("cannot read {name}"))?;
    Ok(Some(text))
}

/// Writes the file, or deletes it when nothing is left.
fn write(root: &Path, name: &str, new: &str) -> Result<()> {
    let path = locate(root, name)?;
    if new.trim().is_empty() {
        fs::remove_file(&path).with_context(|| format!("cannot delete {name}"))?;
        // Folders only go away when they are empty.
        for folder in Path::new(name).ancestors().skip(1) {
            if folder.as_os_str().is_empty() || fs::remove_dir(root.join(folder)).is_err() {
                break;
            }
        }
        return Ok(());
    }
    let folder = path.parent().context("the file has no folder")?;
    fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
    let mode = files::mode(&path).unwrap_or(0o644);
    files::replace(&path, new.as_bytes(), mode)
}

fn skill_text() -> String {
    format!(
        "---\nname: odwarden\ndescription: Check Odoo code with OdWarden and fix what it finds. Use \
         after changing files of an Odoo module, before a commit, when `git add` or `git commit` \
         was stopped by OdWarden, or when asked to fix the OdWarden report.\n---\n\n{OWN_SKILL}\n\n\
         # Check, fix, check again\n\n{RULES}"
    )
}

fn section_text() -> String {
    format!(
        "{BEGIN}## Check Odoo code with OdWarden\n\nDo this after every change to an Odoo module, \
         and before a commit:\n\n{RULES}{END}"
    )
}

/// The parts before and after our section.
fn split(text: &str) -> Option<(&str, &str)> {
    let begin = text.find(BEGIN)?;
    let end = begin + text[begin..].find(END)? + END.len();
    Some((&text[..begin], &text[end..]))
}

fn with_section(text: &str) -> String {
    let own = section_text();
    if let Some((before, after)) = split(text) {
        return format!("{before}{own}{after}");
    }
    let space = match text {
        "" => "",
        text if text.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    format!("{text}{space}{own}")
}

fn without_section(text: &str) -> String {
    let Some((before, after)) = split(text) else {
        return text.to_owned();
    };
    // The empty line that `with_section` added.
    let before = match before.strip_suffix("\n\n") {
        Some(start) => format!("{start}\n"),
        None => before.to_owned(),
    };
    before + after
}

fn parse(text: &str) -> Result<CstRootNode> {
    CstRootNode::parse(text, &ParseOptions::default()).map_err(|error| anyhow!("{error}"))
}

/// The groups of hooks that run before a tool.
fn groups(root: &CstRootNode) -> Option<(CstObject, CstArray)> {
    let hooks = root.object_value()?.object_value("hooks")?;
    let groups = hooks.array_value(EVENT)?;
    Some((hooks, groups))
}

/// Our own entries: a group, its list of hooks, and the place in that list.
fn guards(groups: &CstArray) -> Vec<(CstObject, CstArray, CstObject)> {
    let mut found = Vec::new();
    for group in groups.elements().iter().filter_map(|node| node.as_object()) {
        let Some(hooks) = group.array_value("hooks") else {
            continue;
        };
        for hook in hooks.elements().iter().filter_map(|node| node.as_object()) {
            let command = hook.get("command").and_then(|command| command.value());
            let command = command.and_then(|command| command.as_string_lit());
            if command.is_some_and(|text| text.decoded_value().is_ok_and(|text| text == GUARD)) {
                found.push((group.clone(), hooks.clone(), hook));
            }
        }
    }
    found
}

fn with_guard(text: &str) -> Result<String> {
    let root = parse(text)?;
    if groups(&root).is_some_and(|(_, groups)| !guards(&groups).is_empty()) {
        return Ok(text.to_owned());
    }
    let unusual = |what: &str| anyhow!("{what} does not have the usual form");
    let object = root
        .object_value_or_create()
        .ok_or_else(|| unusual("the file"))?;
    let hooks = object
        .object_value_or_create("hooks")
        .ok_or_else(|| unusual("`hooks`"))?;
    let groups = hooks
        .array_value_or_create(EVENT)
        .ok_or_else(|| unusual(EVENT))?;
    groups.ensure_multiline();
    groups.append(json!({
        "matcher": "Bash",
        "hooks": [{ "type": "command", "command": GUARD, "timeout": 60 }]
    }));
    let mut new = root.to_string();
    if !new.ends_with('\n') && text.trim().is_empty() {
        new.push('\n');
    }
    Ok(new)
}

fn without_guard(text: &str) -> Result<String> {
    let root = parse(text)?;
    let Some((hooks, groups)) = groups(&root) else {
        return Ok(text.to_owned());
    };
    let own = guards(&groups);
    if own.is_empty() {
        return Ok(text.to_owned());
    }
    for (group, list, hook) in own {
        hook.remove();
        if list.elements().is_empty() {
            group.remove();
        }
    }
    if groups.elements().is_empty()
        && let Some(property) = hooks.get(EVENT)
    {
        property.remove();
    }
    let object = root.object_value();
    if hooks.properties().is_empty()
        && let Some(property) = object.as_ref().and_then(|object| object.get("hooks"))
    {
        property.remove();
    }
    let is_empty = object.is_some_and(|object| object.properties().is_empty());
    Ok(if is_empty {
        String::new()
    } else {
        root.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = r#"{
  // our settings
  "permissions": { "allow": ["Bash(ls:*)"],   "deny": [] },
  "hooks": {
    "PreToolUse": [
      { "matcher": "Edit", "hooks": [{ "type": "command", "command": "./own.sh" }] }
    ],
    "Stop": []
  },
  "z": 1, "a": 2
}
"#;

    #[test]
    fn settings_get_only_the_guard_and_come_back_exactly() {
        for text in [
            OWN,
            "{\n  \"model\": \"x\"\n}\n",
            "{\"hooks\": {\"Stop\": []}}",
        ] {
            let new = with_guard(text).unwrap();
            assert!(new.contains(r#""command": "odwarden guard""#), "{new}");
            // Every line of the user is still there, in the same order.
            let mut lines = new.lines().map(|line| line.trim_end_matches(','));
            for line in text.lines().filter(|_| text.lines().count() > 1) {
                let line = line.trim_end_matches(',');
                assert!(lines.any(|new| new == line), "{line}\n---\n{new}");
            }
            assert_eq!(with_guard(&new).unwrap(), new);
            let value = |text: &str| parse(text).unwrap().to_serde_value();
            assert_eq!(value(&without_guard(&new).unwrap()), value(text));
        }
        assert_eq!(without_guard(&with_guard(OWN).unwrap()).unwrap(), OWN);
        assert_eq!(without_guard(&with_guard("").unwrap()).unwrap(), "");
        assert_eq!(without_guard(OWN).unwrap(), OWN);
    }

    #[test]
    fn unusual_settings_are_not_changed() {
        for text in [
            "{",
            "[]",
            r#"{"hooks": []}"#,
            r#"{"hooks": {"PreToolUse": 1}}"#,
        ] {
            assert!(with_guard(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_section_is_added_once_and_removed_completely() {
        for text in ["", "# Own rules\n\nText\n", "# Own rules\r\n\r\nText\r\n"] {
            let new = with_section(text);
            assert!(new.starts_with(text) && new.contains("at most 3 times"));
            assert_eq!(with_section(&new), new);
            assert_eq!(without_section(&new), text);
            let old = new.replace("at most 3 times", "often") + "More of the user\n";
            assert_eq!(with_section(&old), new + "More of the user\n");
        }
    }
}
