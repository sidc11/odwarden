<picture><source media="(prefers-color-scheme: dark)" srcset="assets/logo/odwarden-wordmark-dark.svg"><img src="assets/logo/odwarden-wordmark.svg" alt="OdWarden" width="320"></picture>

Checks Odoo code before it is committed, and reports only confirmed problems.

**Platform:** Linux only.

**Status:** in development. The commit guard, the AI review and the commands around them
work, and the dashboard shows every scan.

## What works today

`git commit` is stopped when the changes contain:
- a secret with a known format, such as a private key or a GitHub token;
- Python or XML that cannot be parsed;
- an unresolved merge conflict;
- a forgotten debugger stop: `breakpoint()`, `pdb.set_trace()` or `debugger`;
- `t-raw` in a template, which no longer exists in Odoo 20;
- a model, field or XML id that does not exist, with the closest real name:
  "Field `partner_ids` on model `sale.order` does not exist. Did you mean `partner_id`?";
- a name from a module that is missing from `depends`;
- a new model that has an action but no access rights;
- a new XML, CSV or Python file that Odoo never loads;
- syntax that Odoo 20 removed, such as `attrs`, `<tree>`, `name_get` or `@api.multi`.

Names are only reported when the Odoo source and every module in `depends` can be
read. Otherwise OdWarden says which module is missing and reports none.

Only your own changes are reported, not problems that were already in the file.
These checks run on your computer, without a network connection.

If a finding is correct but intended, such as a key made for a test, accept it
with its rule in a comment on the same line or the line above. The reason is required:

```python
# odwarden: ignore[security/exposed-secret] test key, not used anywhere
```

## AI review

When the checks above pass, [Claude Code](https://code.claude.com/docs) reviews the
change with the official Odoo 20 rules: security, performance and ORM, and
guidelines and logic. You only see a finding when it passed two steps:

1. OdWarden checks that it names a real rule and a concrete failure, and quotes code
   that exists on a changed line.
2. A second, separate question tries to disprove it with more of the code.

Everything else is deleted. It is not shown as a warning, saved as a problem or counted.
A confirmed blocker stops the commit. The same staged code gives the same answer again,
from a cache, without using tokens.

In our [evaluation set](evaluation) of 44 small changes, Sonnet found 22 of 23 serious problems
and reported nothing wrong, in about 16 seconds per change. That set is small, so the AI can
still be wrong in your code. `odwarden wrong <id>` removes such a finding from all scans of
the project. It is not reported again until somebody changes that code, and it is an
example for the AI in later scans. `--reason "..."` makes the example better,
`odwarden wrong` lists everything that is marked, and `--undo` takes a mark away.

- It needs Claude Code, installed and logged in, and uses your own account.
- **The changed code, and a little code around it, is sent to the AI provider.** Files
  with a known secret are never sent, and values that look like a password are hidden.
- The AI gets no tools: it cannot run commands or change files.
- Every prompt, answer, token count and cost is saved in
  `~/.local/share/odwarden/odwarden.db`, which only you can read.
- If the AI cannot answer, the commit is allowed with a note. Ctrl+C stops the review and the commit.
- `odwarden check --local` works without AI. To always do so, set `provider = "none"`.

```toml
[ai]                          # in odwarden.toml, or for all projects in
provider = "claude-code"      # ~/.config/odwarden/odwarden.toml; or "none"
model = "sonnet"
timeout_sec = 90              # for one question; a small change needs three or four
on_ai_error = "warn"          # or "block"
daily_token_limit = 500000    # optional; then only the local checks run
```

## Fix problems

| Command | What it does |
| --- | --- |
| `odwarden add <paths>` | Checks the files, and stages them only when they pass |
| `odwarden commit -m "..."` | Checks, says in simple words what the commit does and which sensitive areas it touches (access rights, `sudo`, deleting data), then runs `git commit`. The hook does not check twice |
| `odwarden explain <id>` | Why it is a problem, what could go wrong, and a bad and a good example. Uses no AI |
| `odwarden fix` | Saves a restore point and opens Claude Code with the report. You approve every edit. Then it checks again. It never stages or commits |
| `odwarden undo` | Shows what will change, asks, and brings staged, changed and new files back exactly. A second `undo` takes that back; `--list` shows all restore points |

Restore points are in the `.git` folder. Files that Git ignores are not saved and not changed.

## Dashboard

```
odwarden dashboard            # prints a link and opens it in the browser
```

It shows every scan with its changes and the confirmed problems on their lines, every AI call with the
full prompt, response, tokens and list price, all exceptions, the settings, and a help that works
offline. You can start a scan, copy a prompt that repairs a problem, mark a finding as "Not a
problem", and export a scan as Markdown.

Only this computer can reach it, and only with the link of this start. It loads nothing from the
internet. Prompts, responses and the code of scans are deleted after 90 days; findings and token counts
stay. To change that, write in `~/.config/odwarden/odwarden.toml`:

```toml
[storage]
keep_prompts_days = 30
```

## AI agents

Every check writes the confirmed problems to `.odwarden/report.md`, as a list of tasks. Git
ignores that folder. To make AI agents use OdWarden by themselves:

```
odwarden agents install       # `uninstall` removes it again
```

This keeps everything that is already in these files, and adds:
- a guard to `.claude/settings.json`. It stops Claude Code when `git add` would stage a file with a
  proven problem, and when a command skips the check (`--no-verify`, `core.hooksPath`);
- a skill for Claude Code, and a part of `AGENTS.md` for other agents: check, fix, check again,
  at most 3 times, then ask you.

`odwarden` must be in your PATH for the guard. The guard prevents shortcuts, not attacks: a
program can hide what it runs.

## Try it

Needs Git and [Rust](https://rustup.rs) 1.98 or newer.

```
cargo install --path .        # in this repository
cd /path/to/my-odoo-addons
odwarden hook install         # an existing pre-commit hook keeps running
```

| Command | Checks |
| --- | --- |
| `odwarden check` | What is staged |
| `odwarden check --working` | All changes since the last commit, and new files |
| `odwarden check --files <paths>` | Whole files or folders |
| `odwarden check --module <name>` | One whole module |
| `odwarden check --base <ref>` | The commits of this branch, for example `--base main` |

- `--local` runs no AI; `--full` runs it even when a local check already blocks.
- `odwarden wrong <id>` removes a wrong finding for good.
- `odwarden eval` measures the AI review with the prepared changes in `evaluation/`. It uses
  many tokens, so it shows how many and asks first.
- `odwarden dashboard` shows all scans in the browser; `--no-open` only prints the link.
- `odwarden stats` shows tokens and cost by day and by type of check.
- `odwarden rules show` tells which rules are used. `odwarden rules update --from <odoo path>`
  imports newer ones after showing the difference.
- `--format text`, `json` or `md` selects the output.
- Exit code 0 means passed, 1 blocked, 2 that OdWarden itself failed, 130 stopped.
- `odwarden doctor` shows which modules are found and which are missing.
- `odwarden hook status` and `odwarden hook uninstall` do what they say.

Settings are optional, in `odwarden.toml` at the root of the repository:

```toml
addons_paths = ["."]          # folders that contain modules

[policy]
block_on = ["blocker"]
```

To check names, tell OdWarden where Odoo is. These paths differ per computer, so
put them in `~/.config/odwarden/odwarden.toml`. They are used in all repositories:

```toml
odoo_path = "~/odoo/20/odoo"               # the Odoo source code
addons_paths = ["~/odoo/20/enterprise"]    # other folders with modules
```

The first check reads all modules, which takes about a second. The result is
kept in `~/.cache/odwarden`, and later only changed files are read again.

## More

- [Plan](PLAN.md)
- [Progress](PROGRESS.md)
- [Design preview](design/preview.html) (download and open in a browser)

Released under the [Apache License 2.0](LICENSE). The rules in
[rulepacks/odoo-20](rulepacks/odoo-20) are unmodified files from Odoo, Copyright Odoo S.A.,
under the [LGPLv3](rulepacks/odoo-20/LICENSE); see [NOTICE](NOTICE). Developed by [Siddharth Chaudhari](https://github.com/sidc11). Not affiliated with Odoo S.A.
