<picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/sidc11/odwarden/main/assets/logo/odwarden-wordmark-dark.svg"><img src="https://raw.githubusercontent.com/sidc11/odwarden/main/assets/logo/odwarden-wordmark.svg" alt="OdWarden" width="320"></picture>

Checks Odoo code before it is committed, and reports only confirmed problems.

**Platform:** Linux only.

**Status:** version 0.1.0, the first public version.

```
$ git commit -m "Show the email of the customer"
OdWarden: commit blocked (1 blocker, 1 file checked)

BLOCKER  shop/models/sale_order.py:7   odoo/unknown-field   [9dc8657f]
  Field `partner_ids` on model `sale.order` does not exist. Did you mean `partner_id`?
  Fix: Use `partner_id` if that is what you meant, or define the missing name.

$ sed -i s/partner_ids/partner_id/ shop/models/sale_order.py && git add .
$ git commit -m "Show the email of the customer"
OdWarden: passed (1 file checked)
```

## Install

```
uv tool install odwarden      # or: pipx install odwarden
cd /path/to/my-odoo-addons
odwarden init                 # settings, Git hook, files for AI agents
odwarden doctor               # says how to repair whatever is missing
```

`init` finds the Odoo source and Enterprise on your computer, shows every change and asks first. It
keeps your own hooks, settings and texts, and `odwarden uninstall` takes everything back.

You need Linux (x86_64 or arm64), Git, the source code of Odoo 20 to check names, and
[Claude Code](https://code.claude.com/docs) for the AI review. Without the last two, the other
checks still work.

To build it from the source code instead, use `cargo install --path .` in this repository with
[Rust](https://rustup.rs) 1.98 or newer, or `packaging/build.sh` with Rust and
[uv](https://docs.astral.sh/uv/), then `uv tool install target/package/*.whl`.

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

In our [evaluation set](https://github.com/sidc11/odwarden/tree/main/evaluation) of 44 small changes, Sonnet found 22 of 23 serious problems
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

## Commit without waiting

`odwarden watch` in a second terminal reviews what you stage, when nothing changed for 3 seconds
(`--wait`). A review that is outdated is stopped. The commit then uses the saved answers: it takes less
than a second. A commit during the review waits for it and does not ask again.

It is off until you start it, and ends with Ctrl+C. It reviews every state that you stage, so it can use
more tokens than one check at the commit; `daily_token_limit` counts here too.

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

## Check pull requests

A hook can be skipped, a check in CI cannot. Copy [the example for GitHub](https://github.com/sidc11/odwarden/blob/main/examples/ci/github.yml) or
[for GitLab](https://github.com/sidc11/odwarden/blob/main/examples/ci/gitlab.yml). It checks all commits of the branch with
`odwarden check --base`, and shows problems on the changed lines. Then make the check required
in the settings of your repository. A pull request can also change `odwarden.toml` or the workflow
itself, so let somebody approve changes to these files, for example with `CODEOWNERS`.

GitHub shows at most 10 errors and 10 warnings on the lines; the log and the summary have all.

The local checks need no key. For the AI review, use the Claude API with a key:

```toml
[ai]                          # only in ~/.config/odwarden/odwarden.toml: a repository
provider = "claude-api"       # cannot choose to spend your money
max_cost_usd = 1.0            # the most that one check may cost, at list price
```

- The key is read from the variable `ANTHROPIC_API_KEY`. It is never saved or shown.
- It is not used for code from a fork, also when the CI service is set up wrongly. The local checks
  still run there.
- Before each question, OdWarden counts what the answer can cost at most. When that does not fit in
  the limit, the question is not sent and the report says so. The limit is an estimate from list prices, so
  set one at the provider too.
- It needs the program `curl`.

## Deeper checks

`odwarden check --deep` lets the AI follow the code: who calls a changed method, what an overridden
method does. It gets a temporary copy of the files that Git knows, without files that have a secret, and
can only read and search there. It takes longer and uses more tokens, so the hook never does it. The AI
then reads, and so sends to the provider, more than the changed code. It needs Claude Code.

`odwarden try <module>` installs a module in a new PostgreSQL database, runs its tests, shows the errors
without the call stack, and removes the database again, also after an error or Ctrl+C. It finds
what no text check can, such as a view that cannot be combined with the one it inherits.

- `--update` first installs the version of the last commit (or `--update=<commit>`), then
  updates to your current files, as on a customer's server. `--demo` loads the demo data too.
- It never uses an existing database: the name is new and random, `odwarden_test_...`.
- It runs the code of the module with your rights, so use it only with code that you trust.

```toml
[try]                         # only in ~/.config/odwarden/odwarden.toml
python = "~/odoo/20/venv/bin/python"       # the Python with the libraries of Odoo
odoo_conf = "~/odoo/20/odoo.conf"          # only its connection to PostgreSQL is used
```

## Commit messages

`odwarden hook install --message` also checks that a commit message has
[the format of Odoo](https://github.com/sidc11/odwarden/blob/main/rulepacks/odoo-20/skills/odoo-git/SKILL.md): `[FIX] sale: keep the discount`, an empty
line, and why the change is made. `odwarden message suggest "keep the discount"` writes the tag and the
module for what is staged. It uses no AI and leaves the reason to you.

## Released versions

For modules that customers already use, switch on the rules of `odoo-stable-policy` in `odwarden.toml`. They
stop a changed public method, new models and stored fields, removed XML ids and `.pot` files:

```toml
[policy]
stable_policy = true
```

## AI agents

Every check writes the confirmed problems to `.odwarden/report.md`, as a list of tasks. Git
ignores that folder. `odwarden init` also makes AI agents use OdWarden by themselves. Without it, or after
`init --no-agents`, use `odwarden agents install`; `uninstall` removes it again. This keeps everything that is already in these files, and adds:
- a guard to `.claude/settings.json`. It stops Claude Code when `git add` would stage a file with a
  proven problem, and when a command skips the check (`--no-verify`, `core.hooksPath`);
- a skill for Claude Code, and a part of `AGENTS.md` for other agents: check, fix, check again,
  at most 3 times, then ask you.

`odwarden` must be in your PATH for the guard. The guard prevents shortcuts, not attacks: a
program can hide what it runs.

## Commands and settings

| Command | Checks |
| --- | --- |
| `odwarden check` | What is staged |
| `odwarden check --working` | All changes since the last commit, and new files |
| `odwarden check --files <paths>` | Whole files or folders |
| `odwarden check --module <name>` | One whole module |
| `odwarden check --base <ref>` | The commits of this branch, for example `--base main` |

- `--deep` lets the AI read and search the project; see below.
- `--local` runs no AI; `--full` runs it even when a local check already blocks.
- `odwarden wrong <id>` removes a wrong finding for good.
- `odwarden eval` measures the AI review with the prepared changes in `evaluation/`. It uses
  many tokens, so it shows how many and asks first.
- `odwarden dashboard` shows all scans in the browser; `--no-open` only prints the link.
- `odwarden stats` shows tokens and cost by day and by type of check.
- `odwarden rules show` tells which rules are used. `odwarden rules update --from <odoo path>`
  imports newer ones after showing the difference.
- `--format text`, `json`, `md`, `github` or `gitlab` selects the output.
- Exit code 0 means passed, 1 blocked, 2 that OdWarden itself failed, 130 stopped.
- `odwarden doctor` checks Git, the hook, Claude Code, the Odoo source, the rules and the modules.
- `odwarden hook install`, `status` and `uninstall` change only the Git hooks.

Settings are in `odwarden.toml` at the root of the repository. All of them are optional:

```toml
addons_paths = ["."]          # folders that contain modules

[policy]
block_on = ["blocker"]
```

To check names, OdWarden must know where Odoo is. These paths differ per computer, so
`init` puts them in `~/.config/odwarden/odwarden.toml`. They are used in all repositories:

```toml
odoo_path = "~/odoo/20/odoo"               # the Odoo source code
addons_paths = ["~/odoo/20/enterprise"]    # other folders with modules
```

The first check reads all modules, which takes about a second. The result is
kept in `~/.cache/odwarden`, and later only changed files are read again.

## More

- [User manual](https://github.com/sidc11/odwarden/blob/main/docs/manual/README.md): step by step, with pictures
- [Privacy](https://github.com/sidc11/odwarden/blob/main/docs/privacy.md): what is sent, what is saved, and how to delete it
- [Plan](https://github.com/sidc11/odwarden/blob/main/PLAN.md)
- [Progress](https://github.com/sidc11/odwarden/blob/main/PROGRESS.md)
- [Design preview](https://github.com/sidc11/odwarden/blob/main/design/preview.html) (download and open in a browser)

Released under the [Apache License 2.0](https://github.com/sidc11/odwarden/blob/main/LICENSE). The rules in
[rulepacks/odoo-20](https://github.com/sidc11/odwarden/tree/main/rulepacks/odoo-20) are unmodified files from Odoo, Copyright Odoo S.A.,
under the [LGPLv3](https://github.com/sidc11/odwarden/blob/main/rulepacks/odoo-20/LICENSE); see [NOTICE](https://github.com/sidc11/odwarden/blob/main/NOTICE). The licences of
the Rust libraries in the program are in [THIRD-PARTY.txt](https://github.com/sidc11/odwarden/blob/main/THIRD-PARTY.txt). Developed by [Siddharth Chaudhari](https://github.com/sidc11). Not affiliated with Odoo S.A.
