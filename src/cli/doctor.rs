use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;
use std::process::{Command, ExitCode};

use anyhow::Result;

use crate::agents;
use crate::ai::{claude_api, claude_code};
use crate::config::{self, Config, FILE_NAME, ProviderKind};
use crate::detect::{self, Odoo};
use crate::git::Repo;
use crate::git::hooks::{HookFile, Kind, Status};
use crate::git::snapshot::Scope;
use crate::index::Index;
use crate::index::registry::Registry;
use crate::report::printable;
use crate::rules::{Pack, update};

use super::agents::is_on_path;
use super::print;
use super::scan::program;

/// The lines of the result. Every problem says how to repair it.
#[derive(Default)]
struct Findings {
    out: String,
    problems: usize,
}

impl Findings {
    fn ok(&mut self, text: &str) {
        let _ = writeln!(self.out, "ok       {}", printable(text));
    }

    fn note(&mut self, text: &str) {
        let _ = writeln!(self.out, "note     {}", printable(text));
    }

    fn problem(&mut self, text: &str, fix: &str, details: &[String]) {
        self.problems += 1;
        let _ = writeln!(self.out, "PROBLEM  {}", printable(text));
        for line in details {
            let _ = writeln!(self.out, "         {}", printable(line));
        }
        for (index, line) in fix.lines().enumerate() {
            let start = if index == 0 { "Fix: " } else { "     " };
            let _ = writeln!(self.out, "         {start}{}", printable(line));
        }
    }
}

/// Checks everything that OdWarden needs. The exit code is 1 when there is a
/// problem.
pub fn run() -> Result<ExitCode> {
    let mut found = Findings::default();
    if let Some(repo) = git(&mut found) {
        hook(&repo, &mut found)?;
        match Config::load(&repo.root) {
            Ok((config, notices)) => {
                notices.iter().for_each(|notice| found.note(notice));
                claude(&config, &mut found);
                let odoo = odoo(&repo, &config, &mut found);
                rules(odoo.as_ref(), &mut found)?;
                modules(&repo, &config, odoo.as_ref(), &mut found)?;
            }
            Err(error) => found.problem(
                &format!("Settings: {error:#}"),
                "correct this file, then run `odwarden doctor` again",
                &[],
            ),
        }
    }
    let end = match found.problems {
        0 => "Everything works.".to_owned(),
        1 => "1 problem.".to_owned(),
        count => format!("{count} problems."),
    };
    print(&format!("{}\n{end}\n", found.out))?;
    Ok(ExitCode::from(u8::from(found.problems > 0)))
}

fn git(found: &mut Findings) -> Option<Repo> {
    let version = Command::new("git").arg("--version").output();
    let Some(version) = version.ok().filter(|output| output.status.success()) else {
        found.problem(
            "Git was not found",
            "install the package `git` of your Linux distribution",
            &[],
        );
        return None;
    };
    let version = String::from_utf8_lossy(&version.stdout);
    let version = version.trim().trim_start_matches("git version ");
    match Repo::discover() {
        Ok(repo) => {
            found.ok(&format!("Git {version}: {}", repo.root.display()));
            Some(repo)
        }
        Err(error) => {
            found.problem(
                &format!("Git {version}: {error:#}"),
                "go to the folder of your Odoo modules with `cd`; `git init` makes it a repository",
                &[],
            );
            None
        }
    }
}

fn hook(repo: &Repo, found: &mut Findings) -> Result<()> {
    let hook = HookFile::locate(repo, Kind::Commit)?;
    let path = hook.path().display();
    let fix = if hook.is_shared() {
        "`odwarden hook install --shared` checks all repositories that use this folder"
    } else {
        "run `odwarden hook install`"
    };
    match hook.status()? {
        Status::Installed => found.ok(&format!("Commit hook: {path}")),
        Status::NotExecutable => found.problem(
            &format!("Commit hook: Git skips it, because it is not executable: {path}"),
            fix,
            &[],
        ),
        Status::OtherHook => found.problem(
            &format!("Commit hook: only another one is installed: {path}"),
            &format!("{fix}; the other one keeps running"),
            &[],
        ),
        Status::Missing => found.problem("Commit hook: not installed", fix, &[]),
    }
    if agents::has_guard(&repo.root) {
        if is_on_path() {
            found.ok("Guard for Claude Code");
        } else {
            found.problem(
                "Guard for Claude Code: `odwarden` is not in PATH",
                &path_fix(),
                &[],
            );
        }
    }
    Ok(())
}

fn path_fix() -> String {
    let program = std::env::current_exe().unwrap_or_default();
    let folder = program.parent().unwrap_or(Path::new("")).display();
    format!("add this line to `~/.profile` and log in again:\nexport PATH=\"{folder}:$PATH\"")
}

fn claude(config: &Config, found: &mut Findings) {
    if config.ai.provider == ProviderKind::None {
        found.ok("AI review: switched off in the settings");
        return;
    }
    if config.ai.provider == ProviderKind::ClaudeApi {
        api(config, found);
        return;
    }
    let program = program();
    let without = "\nor write `provider = \"none\"` below `[ai]` in the settings; the local checks \
                   work without it";
    let Some(state) = claude_code::state(&program) else {
        found.problem(
            &format!(
                "AI review: `{}` was not found or cannot run",
                program.display()
            ),
            &format!("install Claude Code, see https://code.claude.com/docs{without}"),
            &[],
        );
        return;
    };
    let name = format!(
        "Claude Code {}",
        state.version.trim_end_matches(" (Claude Code)")
    );
    if !state.is_usable {
        found.problem(
            &format!("{name}: too old for the review"),
            "run `claude update`",
            &[],
        );
    } else if state.logged_in == Some(false) {
        found.problem(
            &format!("{name}: not logged in"),
            &format!("run `claude auth login`{without}"),
            &[],
        );
    } else if state.logged_in.is_none() {
        found.note(&format!(
            "{name}: it did not say whether you are logged in. Start `claude` once to see it"
        ));
    } else {
        found.ok(&format!("{name}, logged in, model {}", config.ai.model));
    }
}

/// Looks only at this computer: a question to the API would cost money.
fn api(config: &Config, found: &mut Findings) {
    let has_key = std::env::var_os(claude_api::KEY).is_some_and(|key| !key.is_empty());
    let has_curl = Command::new("curl").arg("--version").output().is_ok();
    if !has_curl {
        found.problem(
            "Claude API: the program `curl` was not found",
            "install the package `curl` of your Linux distribution",
            &[],
        );
    }
    if !has_key {
        found.problem(
            &format!("Claude API: the variable {} is not set", claude_api::KEY),
            "set it in your CI service as a secret variable, never in a file of the repository",
            &[],
        );
    }
    if has_curl && has_key {
        found.ok(&format!(
            "Claude API with a key, model {}, at most ${} for one check",
            config.ai.model,
            config.ai.max_cost_usd.unwrap_or_default()
        ));
    }
}

fn odoo(repo: &Repo, config: &Config, found: &mut Findings) -> Option<Odoo> {
    let Some(path) = config.odoo_folder(&repo.root) else {
        let fix = match detect::odoo(&repo.root)
            .into_iter()
            .find(Odoo::is_supported)
        {
            Some(odoo) => format!("run `odwarden init`; it uses {}", odoo.path.display()),
            None => format!(
                "get the source of Odoo {0}, then set its place:\n\
                 git clone --depth 1 --branch {0} https://github.com/odoo/odoo\n\
                 odwarden init --odoo odoo",
                config::SUPPORTED_ODOO
            ),
        };
        found.problem("Odoo source: not set, so names are not checked", &fix, &[]);
        return None;
    };
    let shown = path.display();
    let Some(odoo) = Odoo::at(&path) else {
        found.problem(
            &format!("Odoo source: `odoo/release.py` is not in {shown}"),
            "correct `odoo_path` in the settings, or remove it and run `odwarden init`",
            &[],
        );
        return None;
    };
    if odoo.is_supported() {
        found.ok(&format!("Odoo {}: {shown}", odoo.version));
    } else {
        found.problem(
            &format!("Odoo source: {shown} is Odoo {}", odoo.version),
            &format!(
                "set `odoo_path` to the source of Odoo {}",
                config::SUPPORTED_ODOO
            ),
            &[],
        );
    }
    Some(odoo)
}

fn rules(odoo: Option<&Odoo>, found: &mut Findings) -> Result<()> {
    let (pack, problem) = Pack::load()?;
    if let Some(problem) = problem {
        let folder = update::folder().unwrap_or_default();
        found.problem(
            &format!("Rules: {problem}"),
            &format!("delete {}", folder.display()),
            &[],
        );
        return Ok(());
    }
    found.ok(&format!("Rules: {}", pack.version()));
    let newer = odoo.and_then(|odoo| Some((odoo, update::from_odoo(&odoo.path).ok()?)));
    if let Some((odoo, new)) = newer
        && new.info.commit_time > pack.info.commit_time
        && update::difference(&pack, &new).is_some()
    {
        found.note(&format!(
            "newer rules are in your Odoo source: `odwarden rules update --from {}`",
            odoo.path.display()
        ));
    }
    Ok(())
}

/// Names can only be checked when every module that is needed is found.
fn modules(repo: &Repo, config: &Config, odoo: Option<&Odoo>, found: &mut Findings) -> Result<()> {
    let folders = config.module_folders(&repo.root);
    for folder in folders.iter().filter(|folder| !folder.is_dir()) {
        // A wrong `odoo_path` was reported already.
        let is_odoo = config
            .odoo_folder(&repo.root)
            .is_some_and(|odoo| folder.starts_with(odoo));
        if !is_odoo {
            found.problem(
                &format!("Folder not found: {}", folder.display()),
                "correct `addons_paths` in the settings",
                &[],
            );
        }
    }
    let index = Index::load(repo, config, &Scope::Working)?;
    let own: Vec<&str> = index.own_modules().collect();
    let mut needed: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for module in &own {
        for missing in Registry::new(&index, module).missing {
            needed.entry(missing).or_default().insert(*module);
        }
    }
    let count = format!(
        "Modules: {} known, {} of them in this repository",
        index.modules.len(),
        own.len()
    );
    if needed.is_empty() {
        found.ok(&count);
        return Ok(());
    }
    let mut unreadable = BTreeSet::new();
    let mut lines = Vec::new();
    for (missing, modules) in &needed {
        let state = if index.modules.contains_key(*missing) {
            unreadable.insert(*missing);
            "Not readable"
        } else {
            "Missing"
        };
        let modules: Vec<&str> = modules.iter().copied().collect();
        lines.push(format!(
            "{state}: `{missing}`, needed by {}",
            modules.join(", ")
        ));
    }
    let wanted = needed
        .keys()
        .copied()
        .filter(|name| !unreadable.contains(name))
        .collect();
    let fix = how_to_fix(repo, odoo, &wanted, &unreadable);
    found.problem(
        &format!("{count}. Names are not checked where one of these is needed:"),
        &fix,
        &lines,
    );
    Ok(())
}

fn how_to_fix(
    repo: &Repo,
    odoo: Option<&Odoo>,
    missing: &BTreeSet<&str>,
    unreadable: &BTreeSet<&str>,
) -> String {
    let mut fix = Vec::new();
    if !unreadable.is_empty() {
        fix.push("repair the syntax of the modules that are not readable".to_owned());
    }
    let user_file = config::user_file().unwrap_or_default();
    let user_file = user_file.display();
    let places = detect::folders_with(&repo.root, odoo, missing);
    if !places.is_empty() {
        let folders: Vec<String> = places.keys().map(|path| format!("{path:?}")).collect();
        fix.push(format!(
            "add these folders to `addons_paths` in {user_file}:\naddons_paths = [{}]",
            folders.join(", ")
        ));
    }
    let known: BTreeSet<&str> = places.values().flatten().map(String::as_str).collect();
    let left: Vec<&str> = missing.difference(&known).copied().collect();
    if !left.is_empty() {
        fix.push(if odoo.is_none() && left.contains(&"base") {
            "set the Odoo source first, see above".to_owned()
        } else {
            format!(
                "get {}, and add the folder around it to `addons_paths` in {user_file}, \
                 or in `{FILE_NAME}` if it is in this repository",
                left.join(", ")
            )
        });
    }
    fix.join("\n")
}

/// The note in a report when names could not be checked.
pub fn not_checked(missing: &BTreeSet<String>) -> String {
    const SHOWN: usize = 5;
    let names: Vec<&str> = missing.iter().take(SHOWN).map(String::as_str).collect();
    let more = match missing.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Names of models, fields and XML ids were not checked everywhere: module {}{more} is not \
         known. Run `odwarden doctor` to see what to set.",
        names.join(", ")
    )
}
