# OdWarden user manual

OdWarden checks your Odoo 20 code before each commit. It stops the commit when it finds a serious
problem, and it reports only problems that are confirmed.

This manual is for developers who use OdWarden in their own Odoo modules. It describes version 0.1.0.

> The pictures show a small sample module, `bookshop`. The answers of the AI, the token counts, the times and
> the costs in them are prepared examples. The output of the program is real. In your project a review by the AI takes
> longer: about 16 seconds for a small change.

## Contents

1. [What you need](#1-what-you-need)
2. [Install](#2-install)
3. [Set up your project](#3-set-up-your-project)
4. [Your first commit](#4-your-first-commit)
5. [The AI review](#5-the-ai-review)
6. [Repair a problem](#6-repair-a-problem)
7. [When a report is wrong or intended](#7-when-a-report-is-wrong-or-intended)
8. [Daily work](#8-daily-work)
9. [The dashboard](#9-the-dashboard)
10. [AI agents](#10-ai-agents)
11. [Try a module in a real Odoo](#11-try-a-module-in-a-real-odoo)
12. [Check pull requests](#12-check-pull-requests)
13. [Settings](#13-settings)
14. [Privacy](#14-privacy)
15. [When something does not work](#15-when-something-does-not-work)
16. [Remove OdWarden](#16-remove-odwarden)
17. [All commands](#17-all-commands)

## 1. What you need

| Needed | For what |
| --- | --- |
| Linux (x86_64 or arm64) and Git | Everything |
| The source code of Odoo 20 | To check names of models, fields and XML ids |
| [Claude Code](https://code.claude.com/docs), installed and logged in | The AI review. It uses your own account |

Without the last two, the other checks still work.

## 2. Install

The first version is not published yet. Until then, build it from the source code with
[Rust](https://rustup.rs) 1.98 or newer. In the folder of the OdWarden repository:

```
cargo install --path .
```

After the first version is published, this is enough:

```
uv tool install odwarden      # or: pipx install odwarden
```

Check that it works with `odwarden --version`.

## 3. Set up your project

Go to the Git repository with your modules and run:

```
cd ~/bookshop
odwarden init
```

`init` looks for Odoo on your computer, shows every change and asks first. Answer `y` to continue. Your own
hooks, settings and texts are kept.

![odwarden init lists the files it will create and asks before it makes them](images/terminal-init.png)

If Odoo is not found, say where it is: `odwarden init --odoo ~/odoo/20/odoo`.

Then check the installation:

```
odwarden doctor
```

![odwarden doctor shows ok for Git, the hook, Claude Code, Odoo, the rules and the modules](images/terminal-doctor.png)

Each line says `ok`, or `PROBLEM` with the way to repair it. Commit the new files `odwarden.toml`, `AGENTS.md` and
`.claude/`, so that your team has them too. Everybody in the team runs `odwarden init` once, because Git does not
copy hooks.

## 4. Your first commit

Work as always. The check starts by itself at `git commit`. Here a field has a wrong name:

![A commit is blocked because the field partner_ids does not exist on sale.order](images/terminal-blocked.png)

How to read the report:

| Part | Meaning |
| --- | --- |
| `BLOCKER` | The commit is stopped. A `WARNING` is shown, but does not stop it |
| `bookshop/models/sale_order.py:7` | The file and the line |
| `odoo/unknown-field` | The rule |
| `[8f93cc8b]` | The id of the problem. Use it with `explain` and `wrong` |
| `Fix:` | How to solve it |

For a longer explanation with an example, use the id or the rule:

![odwarden explain shows why it is a problem, what could go wrong, and a bad and a good example](images/terminal-explain.png)

Repair the line, stage the file and commit again:

![After the repair the file is staged and the commit passes](images/terminal-passed.png)

These checks run on your computer and need no internet. They find:

- secrets with a known format, such as private keys and GitHub tokens;
- Python and XML that cannot be parsed, and unresolved merge conflicts;
- a forgotten `breakpoint()`, `pdb.set_trace()` or `debugger`;
- models, fields and XML ids that do not exist, and modules missing from `depends`;
- new models without access rights, and new files that Odoo never loads;
- code that Odoo 20 removed, such as `attrs`, `<tree>`, `name_get` or `t-raw`.

Only your own changes are reported, not problems that were already in the file.

## 5. The AI review

When the local checks pass, the AI reviews the change with the official Odoo 20 rules: security, performance
and ORM, and guidelines and logic. A second question then tries to disprove each problem. You see only what is
confirmed.

![The AI review blocks a public route that reads any order, and warns about a query in a loop](images/terminal-ai.png)

`When:` describes how the code fails in practice. `Rule:` is the link to the official rule.

- Ctrl+C stops the review and the commit.
- If the AI cannot answer, the commit is allowed with a note. See `on_ai_error` in [Settings](#13-settings).
- The same code gives the same answer again without using tokens.
- `odwarden check --local` checks without AI.

A pass does not prove that the code has no problems. Keep testing and reviewing it.

## 6. Repair a problem

**Yourself:** edit the file, stage it and commit again.

**Together with Claude Code:** `odwarden fix` saves a restore point and opens Claude Code with the report. You
approve every edit. Then the code is checked again. Nothing is staged or committed.

![odwarden fix saves a restore point, lists the changed file and checks again](images/terminal-fix.png)

If you do not like the result, go back. Run `odwarden undo` a second time to take that back too;
`odwarden undo --list` shows all restore points.

![odwarden undo lists the file it will restore and asks first](images/terminal-undo.png)

**With another AI tool:** give it the file `.odwarden/report.md`. Every check writes the confirmed problems there
as a list of tasks. Git ignores this folder.

![The report file with one task: problem, place and fix](images/terminal-report.png)

## 7. When a report is wrong or intended

**The report is wrong.** Remove it with its id. It is not reported again until somebody changes that code. A
reason helps the AI with similar code.

![odwarden wrong removes a finding, the next check passes, and the list shows the mark](images/terminal-wrong.png)

`odwarden wrong <id> --undo` takes the mark away.

**The report is correct, but you want the code like this.** Write an exception on the same line or the line above.
The reason is required:

```python
# odwarden: ignore[correctness/debugger] started by hand in the shell, never by users
breakpoint()
```

The check then passes and names the exception:

![The check passes and lists the ignored line with its reason](images/terminal-exception.png)

## 8. Daily work

### Check before you commit

| Command | What it checks |
| --- | --- |
| `odwarden check` | What is staged |
| `odwarden check --working` | All changes since the last commit, and new files |
| `odwarden check --files <paths>` | Whole files or folders |
| `odwarden check --module <name>` | One whole module |
| `odwarden check --base main` | All commits of your branch |

Add `--deep` to let the AI also read other files of the project. It is slower and uses more tokens.

### Stage only good files

`odwarden add <paths>` works like `git add`, but stages the files only when they pass:

![odwarden add finds a syntax error and stages nothing](images/terminal-add.png)

### Commit with a summary

`odwarden commit -m "..."` checks, says what the commit does and which sensitive areas it touches, and then
commits:

![odwarden commit shows a warning, a summary of the commit, and commits](images/terminal-commit-ok.png)

### Commit without waiting

Start `odwarden watch` in a second terminal. It reviews what you stage while you continue. The commit then uses the
finished review. Ctrl+C ends it. It reviews everything you stage, so it can use more tokens.

![odwarden watch reviews a staged file in the background](images/terminal-watch.png)

### Commit messages in the format of Odoo

`odwarden message suggest` writes the tag and the module. You add the reason:

![odwarden message suggest writes IMP, the module name and a place for the reason](images/terminal-message.png)

`odwarden hook install --message` also checks the format at every commit.

## 9. The dashboard

```
odwarden dashboard
```

This opens your browser. Only your computer can reach the page, and only with the link of this start. Stop it with
Ctrl+C in the terminal.

### Overview

The number of scans, how many were blocked, the most common problems, and the tokens and cost per day. **Run scan** starts a
check from here. It never stages, commits or changes a file.

![The Overview page with totals, recent scans, common problems and charts](images/dashboard-overview.png)

The list at the top right switches between a light, a dark and the system theme:

![The Overview page in the dark theme](images/dashboard-dark.png)

### Scans

All scans, with filters for result, branch, project and date. Click the date of a scan to open it.

![The Scans page with filters and a list of scans](images/dashboard-scans.png)

| Result | Meaning |
| --- | --- |
| Blocked | At least one blocker. The commit was stopped |
| Warning | Confirmed problems that do not stop the commit |
| Passed | No confirmed problem |
| Stopped | Somebody ended the scan before it was finished |

### One scan

Each problem is shown below its line in the code.

![A blocked scan with the problem below the changed line](images/dashboard-scan.png)

- **Copy fix prompt** copies a text for your AI tool that asks it to repair this problem.
- **Copy fix prompt for all** does this for all problems of the scan.
- **Export as Markdown** saves the scan as a file.
- **Not a problem** removes a wrong report, the same as `odwarden wrong`:

![The form Not a problem with a field for the reason](images/dashboard-not-a-problem.png)

### AI calls

Every question to the AI, with its tokens, time and estimated cost:

![The AI calls page with tokens, cost and time of each call](images/dashboard-calls.png)

Click a call to read exactly what was sent and what came back. An answer here is not a confirmed problem; those
are only in the scan.

![One AI call with its numbers and the raw response](images/dashboard-call.png)

### Exceptions

All lines that somebody accepted with a comment, with the reason. If the table is wider than the page, scroll it to
the right.

![The Exceptions page with one accepted line and its reason](images/dashboard-exceptions.png)

### Settings

The settings that a scan really uses, and the files they come from. To change them, edit these files.

![The Settings page with the values for the AI, Odoo, storage and the files](images/dashboard-settings.png)

### Help and About

**Help** works without the internet and has a search. It also explains every rule with a bad and a good example.

![The Help page after a search for commit was blocked](images/dashboard-help.png)

**About** has the versions, the licences, a link to report a bug, and diagnostics without source code.

### Tokens in the terminal

`odwarden stats` shows the token use without the browser. The cost is an estimate from list prices. With a
subscription it is not a separate charge, but the use counts for the limits of your plan.

![odwarden stats shows calls, tokens and cost by day and by check](images/terminal-stats.png)

## 10. AI agents

`odwarden init` also prepares your repository for AI agents:

- Claude Code is stopped when it stages a file with a proven problem, or tries to skip the check with
  `--no-verify`.
- A skill for Claude Code and a part of `AGENTS.md` for other agents tell them to check, repair and check again, at most
  3 times, and then ask you.

If you used `init --no-agents`, add this later with `odwarden agents install`. `odwarden agents uninstall` removes it.
The guard prevents shortcuts, not attacks.

## 11. Try a module in a real Odoo

```
odwarden try bookshop
```

This installs the module in a new, temporary PostgreSQL database, runs its tests, shows the errors and removes the database
again. It finds problems that no text check can see, such as a view that cannot be loaded. It never uses an existing database.

- `--update` installs the version of the last commit first and then updates to your files, as on a customer's
  server.
- `--demo` also loads the demo data.

Tell it once, in `~/.config/odwarden/odwarden.toml`, which Python and which connection to use:

```toml
[try]
python = "~/odoo/20/venv/bin/python"
odoo_conf = "~/odoo/20/odoo.conf"
```

It runs the code of the module with your rights, so use it only with code that you trust.

## 12. Check pull requests

A hook on your computer can be skipped. A required check in CI cannot.

1. Copy the example for [GitHub](../../examples/ci/github.yml) or [GitLab](../../examples/ci/gitlab.yml) into your
   repository. The examples install OdWarden from PyPI, so they work after the first version is published.
2. Make the check required in the settings of your repository.
3. Let somebody approve changes to `odwarden.toml` and to the workflow file, because a pull request can change
   them too.

The local checks need no key. For the AI review in CI, see
[Check pull requests](../../README.md#check-pull-requests) in the README.

## 13. Settings

All settings are optional.

**For the project**, in `odwarden.toml` at the top of the repository:

```toml
odoo_version = "20.0"
addons_paths = ["."]          # folders that contain modules

[policy]
block_on = ["blocker"]        # add "warning" to be strict
stable_policy = false         # true: also check the rules for released versions
```

**For your computer**, in `~/.config/odwarden/odwarden.toml`:

```toml
odoo_path = "~/odoo/20/odoo"
addons_paths = ["~/odoo/20/enterprise"]

[storage]
keep_prompts_days = 90
```

**The AI review**, in either file:

```toml
[ai]
provider = "claude-code"      # "none" switches the AI off
model = "sonnet"
timeout_sec = 90              # for one question
on_ai_error = "warn"          # "block": stop the commit when the AI cannot answer
daily_token_limit = 500000    # then only the local checks run
```

## 14. Privacy

- The local checks and the dashboard send nothing.
- For the AI review, the changed code and a little code around it is sent to the AI provider through your own account.
- Files with a known secret are never sent, and values that look like a password are hidden.
- Prompts, answers and code are kept on your computer for 90 days. Only you can read them.
- To send nothing at all, set `provider = "none"`.

All details are in [Privacy](../privacy.md).

## 15. When something does not work

Start with `odwarden doctor`. It says how to repair most problems.

| What you see | What to do |
| --- | --- |
| `odwarden: command not found` | Add `~/.local/bin` (uv, pipx) or `~/.cargo/bin` (cargo) to your PATH |
| Commits are not checked | `odwarden hook status`, then `odwarden hook install` |
| "Names ... were not checked" | A module is not found. `odwarden doctor` says which one. Add its folder to `addons_paths` |
| "AI review did not run: fix the problems above first" | This is normal. Solve the blocker, or use `odwarden check --full` |
| The AI review is incomplete | Start `claude` once and see if it works and is logged in |
| The dashboard refuses the browser | Every start has a new link. Open the one that the terminal shows now |
| The review uses too many tokens | Set `daily_token_limit`, or use `odwarden check --local` |

To report a bug, open **About** in the dashboard and choose **Copy diagnostics**. They contain no source code.

## 16. Remove OdWarden

```
odwarden uninstall
```

This removes the hook and the files for AI agents from the repository, and asks first. It lists the folders with your
saved scans and settings; delete them yourself if you do not need them.

## 17. All commands

| Command | What it does |
| --- | --- |
| `odwarden init` | Set up a repository |
| `odwarden doctor` | Check the installation |
| `odwarden check` | Check code |
| `odwarden add <paths>` | Check files and stage them when they pass |
| `odwarden commit -m "..."` | Check, show a summary and commit |
| `odwarden fix` | Repair problems together with Claude Code |
| `odwarden undo` | Go back to how it was before `fix` |
| `odwarden explain <id>` | Explain a problem |
| `odwarden wrong <id>` | Remove a wrong report |
| `odwarden watch` | Review staged changes in the background |
| `odwarden dashboard` | Show all scans in the browser |
| `odwarden stats` | Show tokens and cost |
| `odwarden try <module>` | Install and test a module in a temporary database |
| `odwarden message suggest` | Suggest a commit message |
| `odwarden hook install` | Install the Git hook; also `status` and `uninstall` |
| `odwarden agents install` | Add the files for AI agents; also `uninstall` |
| `odwarden rules show` | Show which Odoo rules are used; `rules update` imports newer ones |
| `odwarden eval` | Measure the AI review. For developers of OdWarden; uses many tokens |
| `odwarden uninstall` | Remove OdWarden from a repository |

`odwarden <command> --help` shows all options. Exit codes: 0 passed, 1 blocked, 2 OdWarden itself failed,
130 stopped.
