# OdWarden: product and technical plan

Status: in development. Updated: 2026-12-31.
Current state is in `PROGRESS.md`; detailed work is in `docs/milestones/`.

## 1. What it does

OdWarden reviews staged Odoo code before each commit. If it finds a serious
problem, the commit is stopped and the developer gets a list of required fixes.
Every scan is saved and can be opened in a local dashboard with its findings,
prompts, responses, tokens and cost.

**Main rule: only confirmed problems are reported.** A suspicion that is not
confirmed is deleted. It is not shown as a warning, in the report, in the
dashboard or in statistics.

**First version targets Odoo 20 only.** The official skills describe Odoo 20
(for example `ir.access`, `t-out`, `Domain`). Applying them to older versions
would produce wrong findings. Other versions need their own rule pack.

**Linux only.** macOS and Windows are not supported: no builds, tests, installers
or special code for them.

## 2. How it works

```
git add ----> odwarden watch (optional) --> review early, save result in cache
                                                        |
git commit -> pre-commit hook -> odwarden check --------+
                                   |
      1. Read the STAGED content (not the working tree)
      2. Fact checks: syntax, merge markers, secrets       (no tokens)
             problem found? -> stop here, no tokens spent
         Hints: suspicious lines, passed privately to the AI
      3. Pick only the skill sections that match the files
      4. AI review, up to 3 passes in parallel
      5. Second AI call tries to disprove each finding
             not confirmed? -> deleted
      6. Save to SQLite, write report.md, print the list
                                   |
                     exit 0 = commit    exit 1 = blocked
```

### Ways to run it

| When | How | What runs |
| --- | --- | --- |
| Any time, by hand | `odwarden check` (`--working`, `--files`, `--module`) | Full review |
| Before staging, by hand | `odwarden add <paths>` | Full review, then `git add` if it passes |
| Before staging, by an AI agent | Claude Code hook stops a bad `git add` | Fact checks |
| After staging | `odwarden watch` (optional) | Full review early, result saved |
| Before commit | Git hook, or `odwarden commit` | Full review, or the saved result |
| Before merge | CI | Full review |

Git itself has no hook for `git add`, so a plain `git add` typed by a person
cannot be stopped. `odwarden add` is the checked version. When Claude Code runs
`git add`, its own hook system can stop it.

### Features for AI-assisted ("vibe") coding
- **Invented-code detector:** finds models, fields and XML ids that do not exist.
- **`fix` and `undo`:** fix the report with Claude Code, with a restore point.
- **`explain`:** each problem in plain language, with a good example.
- **Commit summary:** what changed and which risky areas were touched.
- **Agent guard:** AI agents cannot skip the check with `--no-verify`.
- **Only your changes:** existing problems in old code are not reported.
- **Token budget:** a daily limit, then fact checks only.
- **`try`:** installs the module in a temporary database to prove it loads.

### Limits of a local hook
`git commit --no-verify` skips it, and some Git operations (such as rebase) do
not run it. Real enforcement needs `odwarden check --base <branch>` in CI with
that check marked as required. CI is therefore part of the first full release.

## 3. The checks

| Type | Checks | If it matches | Tokens |
| --- | --- | --- | --- |
| Fact | Syntax, invalid XML, merge markers, known secret formats, leftover debugger | Reported and blocked | 0 |
| Fact | Model, field or XML id that does not exist, when all dependencies are indexed | Reported and blocked | 0 |
| Hint | `sudo`, SQL from strings, `eval`, query in a loop, `csrf=False` and similar | Never reported; the AI is told to look there | 0 |
| AI: security | `odoo-security` | Must be confirmed first | tracked |
| AI: performance and ORM | `performance`, `orm`, `overrides` in `odoo-guidelines` | Must be confirmed first | tracked |
| AI: guidelines and logic | Rest of `odoo-guidelines`, `odoo-web-guidelines`, `odoo-review` | Must be confirmed first | tracked |
| AI: verification | Tries to disprove the findings above | Unconfirmed ones are deleted | tracked |
| Optional | Commit message (`odoo-git`), released versions (`odoo-stable-policy`) | Off by default | varies |

There are no style or lint checks. pylint-odoo and Ruff already do that, and they
would add noise.

- Separate AI passes are what make token use visible **per check type**. One
  call covers many rules, so tokens per individual rule cannot be measured.
- `odoo-stable-policy` is **off by default**. It is written for changes to
  released code and forbids data-model changes, which would block normal
  development of a customer's own module.

### Using the official skills
- The skills total about 123 KB. They are not all sent each time: the tables in
  the skills map file types to sections, and OdWarden follows that mapping.
- The original files stay unmodified in a versioned rule pack, with the source
  commit recorded (currently `fc9151d7`). Each scan stores the pack version.
- `odwarden rules update --from <odoo path>` imports newer skills and shows the
  difference before applying it.
- Extra company rules live in the project, in `.odwarden/rules/*.md`.
- Odoo is LGPLv3. If the skills are shipped with a paid product, keep them as
  separate files with their licence and notices, and get this confirmed by a
  lawyer. Alternative: import them from the customer's own Odoo checkout.

### Code outside the diff
The official review skill also requires checking overrides and other users of
changed code. OdWarden searches the configured addons paths locally and adds a
limited set of matches to the prompt. `odwarden check --deep` additionally lets
the AI read and search files, read-only. It is slower, so it is not used in the
commit hook.

## 4. Running Claude Code

No window needs to open or close. Claude Code has a headless mode that takes a
prompt, returns JSON and exits:

```
claude -p --model sonnet --tools "" --strict-mcp-config --setting-sources "" \
  --no-session-persistence --system-prompt-file <rules> \
  --output-format json --json-schema <findings schema>   < prompt
```

- `--tools ""`: the AI cannot run commands or edit files, even if text inside
  the reviewed code tries to instruct it.
- `--setting-sources ""` and `--strict-mcp-config`: personal settings, plugins
  and MCP servers do not affect the review.
- `--json-schema`: findings arrive as validated data, not text to parse.
- Rules go in the system prompt and the diff in the message, so repeated scans
  can benefit from prompt caching.
- `--bare` is not used by default: it ignores the normal Claude Code login and
  needs an API key.
- Only `check --deep` uses `--tools Read,Grep,Glob`, in a temporary copy of the project.

**Test already done** on this computer (Claude Code 2.1.358, Sonnet, one
6-line diff, no skill text included):

| Measure | Result |
| --- | --- |
| Total time | 5.5 s |
| Tokens | 1,536 input, 547 output |
| Reported cost at list price | $0.0116 |
| Findings | SQL injection, unsafe `sudo().write()`, write in a loop |

Real scans will be larger and slower because they include rules and context.
Milestones 4 and 5 measure this on real commits before speed targets are fixed.

The AI connection sits behind a small provider interface. Claude Code comes
first. The Claude API with a key is there for CI, with a spending limit; Codex can be added later.

## 5. Only confirmed problems are reported

An AI finding must pass both steps:
1. **Automatic validation:** it names a real rule or concrete failure, points to
   a changed line, and quotes code that exists in the staged file.
2. **AI verification:** a separate call tries to disprove it using the
   surrounding code, and confirms that it can really fail.

Anything else is deleted. It is not turned into a warning.

| Confirmed severity | Examples | Result |
| --- | --- | --- |
| Blocker | SQL injection, exposed secret, access bypass, crash, data loss, query in an unbounded loop | Commit stopped |
| Warning | A real but smaller problem, such as a missing index on a searched field | Shown, commit allowed |

No tool can promise zero false positives. If one gets through,
`odwarden wrong <id>` removes it everywhere and it does not return for the same
code. The raw AI response stays on the "AI calls" page, because it is the record
of what the tokens were used for, but it is never listed or counted as an issue.

- **Exceptions:** `# odwarden: ignore[rule-id] reason`. The reason is required
  and every exception is listed in the dashboard.
- **AI unavailable** (offline, timeout, usage limit): facts still block. Hints
  are not shown. The scan says "AI review did not run" and the commit is allowed.
  Teams can set `on_ai_error = "block"`.
- **Consistency:** the same staged code, rules and model reuse the saved result,
  so repeating a commit does not give a different answer.

Example output:

```
OdWarden: commit blocked (2 blockers, 1 warning)

BLOCKER  bookshop/models/book.py:12   security/sql-injection
  `name` is inserted directly into the SQL query.
  Fix: self.search([('name', '=', name)])
...
Report for AI agent: .odwarden/report.md
Details: http://127.0.0.1:7420/scans/184
```

## 6. Files for AI agents

1. **`.odwarden/report.md`**, rewritten by every scan and ignored by Git: a task
   list with file, line, problem, failure scenario, rule and suggested fix.
2. **`.claude/skills/odwarden/SKILL.md`**, created by `odwarden agents install` (later also
   by `odwarden init`): tells
   Claude Code to run `odwarden check --format md`, fix the blockers, run it
   again, and never use `--no-verify`. An `AGENTS.md` section does the same for
   other agents.

The normal loop: commit is blocked, the developer tells Claude Code "fix the
OdWarden report", and commits again. `odwarden fix` starts this for the user. Edits are
always made through Claude Code with the user's approval, never by a check.

## 7. Dashboard

Started with `odwarden dashboard`; available only on this computer.

| Page | Shows |
| --- | --- |
| Overview | Scans, pass/block rate, tokens and cost over time, most common issues |
| Scans | Filter by project, branch, date, result |
| Scan details | Diff with findings on their lines, duration, model, rule version |
| AI calls | Per check type: full prompt, full response, input/output/cache tokens, cost, time |
| Exceptions | Every ignored finding, who first scanned it and why |

- Cost is the list-price estimate reported by Claude Code. On a subscription it
  is not an actual charge, but usage still counts toward the plan's limits.
- Prompts contain source code. The database stays local, is readable only by
  the user, and old prompts are deleted after 90 days (configurable).

## 8. Tech stack

| Part | Choice | Why |
| --- | --- | --- |
| Main program | **Rust** | Starts fast on every commit, one file to install, and matches your existing Rust project |
| Command line | clap | Standard and well maintained |
| Syntax checks | `ruff_python_parser` and `roxmltree` | Strict parsers. tree-sitter accepts broken code such as `print "x"` |
| Finding code patterns | tree-sitter (Python, JavaScript), `roxmltree` (XML) | The tree-sitter grammars cover the code; XML is already parsed strictly |
| Storage | SQLite (rusqlite, bundled) | No database server |
| Dashboard | axum + askama templates + htmx, embedded in the program | No Node.js, no separate frontend build |
| Dashboard charts | uPlot | Small and fast |
| Code colours | syntect | Done in Rust, no JavaScript needed |
| File watching | A look at the files of Git four times per second | Only a few files matter, so no library is needed |
| Settings | `odwarden.toml` | Readable, shared with the team through Git |
| Installation | PyPI wheels built with maturin | Odoo developers already have Python tools; Rust is not needed |

Alternatives considered:
- **Python:** easiest for Odoo developers to contribute to, but slower to start
  and more exposed to environment problems inside Git hooks.
- **Go:** also a good fit. Rust wins mainly because you already use it.
- **React dashboard:** adds a second toolchain for pages that are mostly tables.

## 9. Installation for the user

```
uv tool install odwarden      # or: pipx install odwarden
cd my-odoo-addons
odwarden init                 # settings, Git hook, agent files
odwarden doctor               # checks Git, Claude Code login, Odoo path
```

Requirements: Git, plus Claude Code installed and logged in for AI review.
Without it, fact checks still work. `init` keeps existing hooks (including
the pre-commit framework and custom `core.hooksPath`) and never overwrites them.

```toml
# odwarden.toml
odoo_version = "20.0"
addons_paths = ["."]
odoo_path    = "/path/to/odoo"      # better in ~/.config/odwarden/odwarden.toml

[ai]
provider    = "claude-code"
model       = "sonnet"
timeout_sec = 90
on_ai_error = "warn"                # or "block"

[policy]
block_on = ["blocker"]
stable_policy = false
```

## 10. Code layout

```
odwarden/
  src/
    main.rs  cli/       commands
    git/                staged files, diff, hooks
    rules/              rule packs, file-to-section mapping
    checks/             facts and hints
    index/              models, fields and XML ids of all modules
    ai/                 provider interface, Claude Code, prompts, validation, verification
    policy/             what blocks, exceptions, ids of findings
    eval/               measures the AI review
    store/              SQLite, migrations, cache
    report/             terminal, Markdown, JSON
    web/                dashboard, templates
  evaluation/           changes with and without problems, for `odwarden eval`
  rulepacks/odoo-20/    official skills + licence + source commit
  packaging/            builds and tests the Linux packages
  tests/fixtures/       good and bad Odoo code samples
```

Main tables: `projects`, `scans`, `findings`, `ai_calls` (check type, model,
prompt, response, token counts, cost, duration), `exceptions`, `cache`.

## 11. Milestones

| # | Milestone | What you can use afterwards |
| --- | --- | --- |
| 1 | Commit guard | Blocks secrets, syntax errors and merge markers |
| 2 | Fact checks and hints | Blocks certain problems; prepares hints for the AI |
| 3 | Invented-code detector | Finds names that do not exist in Odoo |
| 4 | AI review | Skill-based review with saved prompts and tokens |
| 5 | Confirmed findings only | Removes false positives; measured results |
| 6 | Manual and AI-agent workflow | `add`, `commit`, `fix`, `undo`, `explain`, agent guard |
| 7 | Dashboard | All scans, prompts, responses and tokens in the browser |
| 8 | Easy installation | `init`, `doctor`, `watch`, published packages |
| 9 | CI and deep checks | Enforcement before merge, test install in Odoo |

Each milestone has its own file with scope, tests and "Done when" checks. After
one is finished: `/clear`, then say "start the next milestone". `CLAUDE.md` and
`PROGRESS.md` give the new session what it needs.

Do not sell before the wrong-finding rate from milestone 5 is acceptable: a guard
that blocks good code gets uninstalled.

### Running milestones automatically
An autopilot script, kept on the developer's computer, works like the OdHive one:
for each milestone it opens a pull request, runs the checks, merges when they
pass and goes on. It waits out usage limits. Publishing, repository visibility,
API keys and other "Owner steps" are always left to the owner.

### Brand and web design
- Logo: same family as OdHive and OdPulse, a hexagon "O" with a shield inside.
  Files and rules are in `assets/logo/`.
- Theme: `design/theme.css`, light and dark. Ink and neutral greys with one violet
  accent; red, amber and green are only for results.
- Dashboard design: `design/preview.html`, including Help and About.
- A public website is separate and comes after milestone 8, using the same theme.

## 12. Main risks

| Risk | Answer |
| --- | --- |
| Commits feel slow | Fact checks first, small prompts, parallel passes, `watch`, cache, timeout |
| False positives | Two-step confirmation in section 5, `odwarden wrong`, measured test set |
| Strict filtering hides a real problem | Measure missed problems too; keep raw AI responses for checking |
| High token use | Send only matching sections, stop early on local blockers, show usage |
| Customer code sent to an AI provider | State it clearly, scan for secrets first, offer local-only mode |
| Claude Code changes its options or output | Provider interface, version check in `doctor`, tests |
| Commercial use | Each customer uses their own Claude account; check Anthropic's terms before selling |
| Free alternatives (pylint-odoo, OCA hooks) | Compete on Odoo 20 rules, logic review, fix guidance and dashboard |

## 13. Licence

OdWarden's own code is Apache 2.0, the same as OdHive and OdPulse.

The official Odoo skills have no licence of their own, so Odoo's LGPLv3 covers
them. They are not relicensed. When OdWarden ships them in `rulepacks/`:
- Keep them as separate, unmodified files.
- Include Odoo's `LICENSE` and `COPYRIGHT` files, the source link and commit.
- Mention them in `NOTICE` and the README as LGPLv3 material from Odoo S.A.
- If a file is ever changed, mark it as changed, with the date, and keep it LGPLv3.
- Write OdWarden's own rules and help in original words, not copied skill text.
- Do not suggest that Odoo S.A. made or endorses OdWarden.
