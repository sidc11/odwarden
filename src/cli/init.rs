use std::fmt::Write;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};

use crate::agents::{self, Change};
use crate::config::{self, Config, FILE_NAME, ProviderKind, SUPPORTED_ODOO};
use crate::detect::{self, Modules, Odoo};
use crate::files;
use crate::git::Repo;
use crate::git::hooks::{HookFile, Installed, Kind};
use crate::report::printable;

use super::agents::{NOT_ON_PATH, is_on_path};
use super::{confirm, print};

#[derive(clap::Args)]
pub struct Args {
    /// Folder with the Odoo source code, when it is not found by itself
    #[arg(long, value_name = "PATH")]
    odoo: Option<PathBuf>,
    /// Do not add files for AI agents
    #[arg(long)]
    no_agents: bool,
    /// Make the changes without asking
    #[arg(long)]
    yes: bool,
}

/// One change: what the user sees, and how it is made.
struct Step {
    text: String,
    apply: Box<dyn FnOnce() -> Result<()>>,
}

/// What was found, and what follows from it.
#[derive(Default)]
struct Plan {
    found: String,
    steps: Vec<Step>,
    notes: Vec<String>,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let plan = plan(&repo, args)?;
    let mut out = plan.found;
    if plan.steps.is_empty() {
        out.push_str("\nEverything is set up already. Nothing was changed.\n");
    } else {
        out.push_str("\nOdWarden will make these changes:\n");
        for step in &plan.steps {
            let _ = writeln!(out, "  {}", step.text.replace('\n', "\n      "));
        }
    }
    for note in &plan.notes {
        let _ = writeln!(out, "\nNote: {note}");
    }
    print(&out)?;
    if plan.steps.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    if !args.yes && !confirm("\nMake these changes? [y/N] ")? {
        print("\nNothing was changed.")?;
        if !std::io::stdin().is_terminal() {
            print(" Add `--yes` to agree without a terminal.")?;
        }
        print("\n")?;
        return Ok(ExitCode::from(1));
    }
    for step in plan.steps {
        (step.apply)()?;
    }
    print(
        "\nDone. Commit the new files of the repository, so that your team has them too.\n\
         `odwarden doctor` checks that everything works, and `odwarden uninstall` takes it back.\n",
    )?;
    if !args.no_agents && !is_on_path() {
        print(NOT_ON_PATH)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn plan(repo: &Repo, args: &Args) -> Result<Plan> {
    let mut plan = Plan::default();
    let (config, _) = Config::load(&repo.root)?;
    let odoo = plan.find_odoo(repo, &config, args.odoo.as_deref())?;
    let modules = detect::modules(repo, odoo.as_ref().map(|odoo| odoo.path.as_path()))?;
    plan.describe_modules(&modules);
    plan.settings(repo, &config, odoo.as_ref(), &modules)?;
    plan.hook(repo)?;
    if !args.no_agents {
        plan.agents(repo)?;
    }
    if config.ai.provider == ProviderKind::ClaudeCode {
        plan.notes.push(
            "for the AI review, the changed code and a little code around it is sent to the AI \
             provider\nthrough your own Claude Code. To switch that off, write this in the \
             settings:\n  [ai]\n  provider = \"none\""
                .to_owned(),
        );
    }
    Ok(plan)
}

impl Plan {
    fn step(&mut self, text: String, apply: impl FnOnce() -> Result<()> + 'static) {
        let apply = Box::new(apply);
        self.steps.push(Step { text, apply });
    }

    /// The Odoo source from the option, the settings, or this computer.
    fn find_odoo(
        &mut self,
        repo: &Repo,
        config: &Config,
        given: Option<&Path>,
    ) -> Result<Option<Odoo>> {
        let set = config.odoo_folder(&repo.root);
        let odoo = if let Some(path) = given {
            let Some(odoo) = Odoo::at(path) else {
                bail!(
                    "{} has no Odoo source code (`odoo/release.py` is missing)",
                    path.display()
                );
            };
            if let Some(set) = set.filter(|set| *set != odoo.path) {
                bail!(
                    "`odoo_path` is already set to {}. Change it in the settings first",
                    set.display()
                );
            }
            Some(odoo)
        } else if let Some(set) = set {
            let odoo = Odoo::at(&set);
            if odoo.is_none() {
                self.notes.push(format!(
                    "`odoo_path` in your settings is {}, but the Odoo source is not there. Correct \
                     it in the settings.",
                    printable(&set.to_string_lossy())
                ));
            }
            odoo
        } else {
            let mut all = detect::odoo(&repo.root).into_iter();
            let best = all.next();
            let others: Vec<String> = all
                .filter(Odoo::is_supported)
                .map(|odoo| format!("\n  {}", printable(&odoo.path.to_string_lossy())))
                .collect();
            if !others.is_empty() {
                self.notes.push(format!(
                    "Odoo {SUPPORTED_ODOO} was also found here. Use `--odoo <path>` to choose:{}",
                    others.concat()
                ));
            }
            // Names of another version would give wrong results.
            let (best, other) = match best {
                Some(odoo) if odoo.is_supported() => (Some(odoo), None),
                other => (None, other),
            };
            if best.is_none() {
                let only = other.map_or_else(String::new, |odoo| {
                    format!(" (only Odoo {} was found)", odoo.version)
                });
                self.notes.push(format!(
                    "the source code of Odoo {SUPPORTED_ODOO} was not found{only}. Without it, names \
                     of models, fields\nand XML ids are not checked. Get it from \
                     https://github.com/odoo/odoo, then run\n`odwarden init --odoo <path>`."
                ));
            }
            best
        };
        if let Some(odoo) = &odoo {
            let path = printable(&odoo.path.to_string_lossy());
            let _ = writeln!(self.found, "Odoo {}: {path}", odoo.version);
            if !odoo.is_supported() {
                self.notes.push(format!(
                    "OdWarden has rules for Odoo {SUPPORTED_ODOO} only, but this source is Odoo {}.",
                    odoo.version
                ));
            }
        }
        Ok(odoo)
    }

    fn describe_modules(&mut self, modules: &Modules) {
        let folders: Vec<_> = modules
            .folders
            .iter()
            .map(|p| p.to_string_lossy())
            .collect();
        let _ = match modules.count {
            0 => writeln!(self.found, "Modules in this repository: none yet"),
            count => writeln!(
                self.found,
                "Modules in this repository: {count}, in {}",
                printable(&folders.join(", "))
            ),
        };
        if let Some(version) = modules.version.as_deref()
            && version != SUPPORTED_ODOO
        {
            self.notes.push(format!(
                "these modules are for Odoo {version}. OdWarden has rules for Odoo \
                 {SUPPORTED_ODOO} only, so some results can be wrong."
            ));
        }
    }

    /// Existing settings of the project are never changed. Paths of this computer
    /// go to the settings of the user.
    fn settings(
        &mut self,
        repo: &Repo,
        config: &Config,
        odoo: Option<&Odoo>,
        modules: &Modules,
    ) -> Result<()> {
        let root = repo.root.canonicalize()?;
        let project = repo.root.join(FILE_NAME);
        let is_new = project.symlink_metadata().is_err();
        let odoo = odoo.filter(|_| config.odoo_path.is_none());
        // A copy of Odoo in the repository has the same place for everybody.
        let inside = odoo.and_then(|odoo| odoo.path.strip_prefix(&root).ok());
        let inside = inside.filter(|_| is_new);
        if is_new {
            let mut settings = format!(
                "odoo_version = {}\naddons_paths = {}\n",
                quoted(modules.version.as_deref().unwrap_or(SUPPORTED_ODOO)),
                list(&modules.folders)
            );
            if let Some(path) = inside {
                let path = if path.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    path
                };
                let _ = writeln!(settings, "odoo_path = {}", quoted(&path.to_string_lossy()));
            }
            let text = format!(
                "# Settings of OdWarden for everybody who works in this repository. Paths of one\n\
                 # computer belong in ~/.config/odwarden/odwarden.toml.\n{settings}"
            );
            self.step(
                format!("create {FILE_NAME}\n{}", settings.trim_end()),
                move || files::replace(&project, text.as_bytes(), 0o644),
            );
        }
        let Some(odoo) = odoo.filter(|_| inside.is_none()) else {
            return Ok(());
        };
        let file = config::user_file().context("the home folder is not known")?;
        let old = config::read(&file)?;
        let mut new = format!("odoo_path = {}\n", quoted(&odoo.path.to_string_lossy()));
        if let Some(path) = odoo.enterprise(&root) {
            let known = config.module_folders(&repo.root);
            let has_paths = old.as_deref().is_some_and(config::has_addons_paths);
            if has_paths && !known.contains(&path) {
                self.notes.push(format!(
                    "Odoo Enterprise was found. Add its folder to `addons_paths` in {}:\n  {}",
                    file.display(),
                    quoted(&path.to_string_lossy())
                ));
            } else if !has_paths {
                let _ = writeln!(new, "addons_paths = {}", list(&[path]));
            }
        }
        let word = if old.is_some() { "change" } else { "create" };
        let text = format!(
            "{word} {}, for this computer only\n{}",
            file.display(),
            new.trim_end()
        );
        self.step(text, move || {
            // First in the file, because it can end with a table such as `[ai]`.
            let old = old.unwrap_or_default();
            let space = if old.is_empty() { "" } else { "\n" };
            // The file can be a link, for example to a folder with all settings.
            let file = file.canonicalize().unwrap_or(file);
            fs::create_dir_all(file.parent().context("the file has no folder")?)?;
            let mode = files::mode(&file).unwrap_or(0o644);
            files::replace(&file, format!("{new}{space}{old}").as_bytes(), mode)
        });
        Ok(())
    }

    fn hook(&mut self, repo: &Repo) -> Result<()> {
        let hook = HookFile::locate(repo, Kind::Commit)?;
        let program = std::env::current_exe()?;
        let next = hook.plan(&program)?;
        if next.kind == Installed::Unchanged {
            return Ok(());
        }
        let path = hook.path().display();
        if hook.is_shared() {
            self.notes.push(format!(
                "commits are not checked yet. Git uses a hooks folder that other repositories may \
                 use too:\n  {path}\nRun `odwarden hook install --shared` if all of them should be \
                 checked."
            ));
            return Ok(());
        }
        let text = match next.kind {
            Installed::New => format!("create {path}\nchecks every commit"),
            Installed::WithExisting => {
                format!("change {path}\nchecks every commit; your existing hook still runs first")
            }
            Installed::Refreshed | Installed::Unchanged => {
                format!("update {path}\nuses this version of OdWarden")
            }
        };
        self.step(text, move || hook.install(&program, false).map(|_| ()));
        Ok(())
    }

    fn agents(&mut self, repo: &Repo) -> Result<()> {
        for edit in agents::plan_install(&repo.root)? {
            match edit.change {
                Change::Unchanged => {}
                Change::KeptOther => self
                    .notes
                    .push(format!("{} is your own and stays as it is.", edit.file)),
                Change::Written => {
                    let word = if edit.is_new_file() {
                        "create"
                    } else {
                        "change"
                    };
                    let text = format!("{word} {}\n{}", edit.file, agents::purpose(edit.file));
                    let root = repo.root.clone();
                    self.step(text, move || edit.apply(&root));
                }
            }
        }
        Ok(())
    }
}

/// A text in a settings file.
fn quoted(text: &str) -> String {
    toml::Value::from(text).to_string()
}

fn list(paths: &[PathBuf]) -> String {
    if paths.is_empty() {
        return "[\".\"]".to_owned();
    }
    let paths: Vec<_> = paths
        .iter()
        .map(|path| quoted(&path.to_string_lossy()))
        .collect();
    format!("[{}]", paths.join(", "))
}
