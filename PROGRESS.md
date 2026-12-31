# Progress

**Next: nothing planned. Version 0.1.0 is on PyPI. Ideas are under "Later" in milestone 9. One owner step is
open: try the API provider with a real key.**

| # | Milestone | Status |
| --- | --- | --- |
| 1 | [Commit guard](docs/milestones/01-commit-guard.md) | Done |
| 2 | [Fact checks and hints](docs/milestones/02-facts-and-hints.md) | Done |
| 3 | [Invented-code detector](docs/milestones/03-invented-code.md) | Done |
| 4 | [AI review](docs/milestones/04-ai-review.md) | Done |
| 5 | [Confirmed findings only](docs/milestones/05-accuracy.md) | Done |
| 6 | [Manual and AI-agent workflow](docs/milestones/06-workflow.md) | Done |
| 7 | [Dashboard](docs/milestones/07-dashboard.md) | Done |
| 8 | [Easy installation](docs/milestones/08-install.md) | Done |
| 9 | [CI and deep checks](docs/milestones/09-ci-deep.md) | Done |

## Decisions
- 2026-12-31: Rust; axum, askama, htmx, plain CSS, uPlot, syntect; SQLite.
- 2026-12-31: AI unavailable means allow the commit with a notice. Facts
  still block.
- 2026-12-31: Odoo 20 only for the first version.

- 2026-12-31: Only confirmed problems are reported, in any output. Local pattern
  matches are private hints for the AI. No lint or style checks, no Ruff, no
  baseline.

- 2026-12-31: Logo follows OdHive and OdPulse: hexagon "O" with a violet shield.
  Colours only in `design/theme.css`; design reference in `design/preview.html`.
- 2026-12-31: Apache 2.0 licence, with `NOTICE`. The official Odoo skills keep their own licence
  (LGPLv3) in `rulepacks/`, with notices.
- 2026-12-31: GitHub repository `sidc11/odwarden` is public. It was created again for that, so pull
  requests #1 to #11 named in older commits are not in it.

- 2026-12-31: Linux only. No macOS or Windows support.

- Milestone 1: syntax is checked with `ruff_python_parser` (pinned, only the parser, not
  the linter) and `roxmltree`, because tree-sitter accepts broken code. tree-sitter
  stays the plan for hints in milestone 2.
- Milestone 1: only changed lines are reported for `--staged`, `--working` and `--base`.
  A syntax error is skipped when the file was already broken and the error is on
  an unchanged line. `--files` and `--module` report whole files.
- Milestone 1: no finding for password-protected private keys, Google `AIza` keys (public by
  design), test keys, or an AWS key id without its secret nearby.
- Milestone 1: `odwarden.toml` is read from disk, not from the index: it is a setting,
  not reviewed code.
- Milestone 1: the hook runs the existing hook first, then the check. If the
  program is missing or fails, the commit is blocked with an explanation.
- Milestone 1: a `core.hooksPath` outside the repository needs `hook install --shared`,
  because it affects other repositories.
- Milestone 2: a debugger stop is a fact, except behind a condition or in a function
  about "debug", or when marked for a linter (`noqa`, `eslint-disable`). Odoo has five
  such deliberate stops; they are the hint `correctness/debug-mode`. `import pdb` alone
  is not reported, because it does not prove a stop.
- Milestone 2: a debugger stop is not reported in copied libraries (`static/lib`,
  `node_modules`, `*.min.js`) or in a file tree-sitter does not fully understand.
- Milestone 2: `t-raw` is checked in `.xml` files only, not in templates inside
  JavaScript or Python strings.
- Milestone 2: tree-sitter is used for Python and JavaScript. XML uses `roxmltree`, which
  already reads it, so `tree-sitter-xml` is not needed.
- Milestone 2: an exception goes on the line of the finding or in a comment on the
  line above. Accepted findings are listed as "Ignored" (`exceptions` in JSON).
- Milestone 2: hints skip `tests/` folders and copied libraries. `getattr` with a variable
  name and JavaScript HTML sinks were added from the `odoo-security` table. Rows left out:
  `related=`, domains, `with_company`, rich return values, `create` checks and routes
  other than `csrf=False`.
- Milestone 3: a name is a fact only when all modules in `depends`, and theirs, are
  readable and the name is written directly in the code. Everything else is a `Doubt`,
  which can only become a hint. When a module is missing, the check says so.
- Milestone 3: data files are read at install, so a name from a module outside `depends`
  is a fact there and in `_inherit`, fields and `@api.depends`. In a method body and in
  Python imports it is a hint, because Odoo does this on purpose. Modules that Odoo
  installs automatically with the dependencies also give a hint only.
- Milestone 3: a file that asks what is installed (`_fields`, `in self.env`, `hasattr`,
  `except KeyError` and similar) gives hints for `env[...]` and domains in its methods.
- Milestone 3: a new model without access rights is a fact only when an action opens it.
  Odoo has many internal models without rights on purpose; those are hints.
- Milestone 3: names are not checked in `tests`, `migrations` and `upgrades`, in XML and CSV
  files that the manifest does not list, or when they start with `x_` (made by users).
- Milestone 3: XML ids that code may create are hints: Odoo's own (`field_...`), ids of
  `_inherits` parents, and ids found in Python, SQL and `<function>`.
- Milestone 3: `related`, comodel domains, record fields, `ir.access` rows and `@module/...`
  imports in JavaScript are checked too. `t-esc` is not reported as removed, because a
  template can still be rendered in the browser. `_name_search` still exists in places.
- Milestone 3: `odoo_path` and `addons_paths` can be set for the computer in
  `~/.config/odwarden/odwarden.toml`; the paths of the repository come first.
- Milestone 3: the index is one file per module folder in `~/.cache/odwarden/index`,
  readable by the user only, in `postcard` format. The files of the repository come from the
  Git index for a commit. New dependencies: `postcard`, `ruff_python_ast`, `ruff_text_size`.
- Milestone 3: `odwarden doctor` only covers modules. Milestone 8 adds the rest.
- Milestone 4: AI findings are shown as "unconfirmed preview" in every format, as the milestone
  asks. They are a `Suggestion`, not a `Finding`: not counted, not saved as issues, never blocking.
  Milestone 5 removed this preview.
- Milestone 4: the AI review runs by default, also in the commit hook. `provider = "none"` in the
  settings of the project or of the user switches it off.
- Milestone 4: the project cannot choose which program runs. Only the environment variable
  `ODWARDEN_CLAUDE` can, for tests and unusual installations.
- Milestone 4: the program runs in an empty temporary folder, in its own process group, with two
  retries at most, so that no connection is noticed in about 3 seconds.
- Milestone 4: not sent as rules: the sections about comments and JavaScript formatting (style),
  `odoo-git` and `odoo-stable-policy`. Documents, translations, pictures and copied libraries
  have a section, but are not reviewed.
- Milestone 4: a file with a known secret in its new or old version is not sent. Values that look
  like a real password are masked in the prompt; the AI is told what the mask means.
- Milestone 4: at most 50 KB of change per question, 3 at the same time and 12 per scan. A larger
  change is marked incomplete.
- Milestone 4: reaching `daily_token_limit` does not follow `on_ai_error`. Text read from the
  provider's cache does not count. The lower limit of project and user is used.
- Milestone 4: every check is saved, also `--local`. If saving fails, the check still works.
- Milestone 4: `rules update` reads the last commit of the Odoo checkout, not its working files,
  and saves to `~/.local/share/odwarden/rules`. The newer of that and the built-in pack is used.
- Milestone 4: new dependencies: `rusqlite` (bundled SQLite), `include_dir`, `rustix`,
  `signal-hook`, `tempfile`.
- Milestone 5: step 1 deletes a finding unless it names a rule that was sent, says how it fails, and
  quotes code of a changed line. The quote decides, so a wrong line number (up to 15 lines) is
  corrected. For removed code, the quote of the removed line or of the 3 lines after it counts.
- Milestone 5: step 2 is one question per scan (another one after 20 findings). It sees 150 lines around the
  change instead of 12, and decides about the severity. It also says which findings are the same.
- Milestone 5: a confirmed finding of the AI is a `Finding` with `source = "ai"`. A blocker stops the
  commit, and `odwarden: ignore[rule] reason` accepts it, as for facts.
- Milestone 5: the id of a finding is made from the rule, the file, the line of code and the function around
  it. So `odwarden wrong` holds until somebody changes that function. It also works for facts, for
  example in JSON, which has no comments. `--undo`, `--reason` and a list were added.
- Milestone 5: a wrong finding is an example for step 2 in later scans, at most 8 and the newest first.
  Verdicts that are saved already do not change because of it.
- Milestone 5: answers are saved per question, and those of step 2 per finding, so marking one
  finding does not change the others. The key has the whole question, the model and `prompt::VERSION`.
  Answers that nobody used for 30 days are deleted. Saved answers do not count for the daily limit.
- Milestone 5: the evaluation set has 44 changes instead of about 30. The first 35 were too easy to show
  what step 2 is worth, so 9 were added where the deciding code is far from the change.
- Milestone 5: the default model stays Sonnet. Haiku costs a tenth, but missed the targets and was slower.
- Milestone 5: the targets did not change. All are met with Sonnet.
- Milestone 5: new dependency `sha2`. The JSON output has `version` 2: findings have an `id`, and
  `unconfirmed_preview` is gone.
- Milestone 6: `odwarden add` and the agent guard run the real `git add` on a copy of the index, with a
  temporary folder for new objects. So they see exactly what would be staged, and a refused secret
  does not stay in the repository.
- Milestone 6: the hook skips its check only when `odwarden commit` gives it the number of a saved scan that
  passed, and the staged content, last commit, settings and rules are still the same.
- Milestone 6: `odwarden explain` never asks an AI. All 14 facts and all rules that the AI review uses have a
  saved text (`src/explain/texts.md`, checked by a test). A rule of a newer pack shows its official text.
- Milestone 6: the commit summary is made without AI. It names areas that are touched and never says that
  something is wrong. "Very large" is more than 50 files or 1,000 written lines.
- Milestone 6: restore points are copies in `.git/odwarden/restore`, not Git objects or a stash, so nothing
  can be pushed or cleaned up by Git. The newest 10 are kept. `undo` saves one too, and refuses when the
  last commit is another one. Ignored files are neither saved nor touched.
- Milestone 6: `odwarden fix` needs a terminal and starts Claude Code with `--permission-mode manual`, so the
  user is asked whatever the settings say. It is refused with `provider = "none"`.
- Milestone 6: the guard answers with `permissionDecision: deny`. An error of the guard itself gives exit code
  1, which lets the command run; exit code 2 would stop every command of the agent.
- Milestone 6: the guard also stops `odwarden wrong <id>`, `odwarden undo`, uninstalling, changing
  `.git/hooks/pre-commit` and setting `ODWARDEN_HOOK`: only the user decides about these.
- Milestone 6: when the files of `git add` are not written in the command (`$FILES`, `xargs`), the guard checks
  all changes and asks to name the files. `git add -p` is allowed; the commit hook checks the result.
- Milestone 6: new command `odwarden agents install` and `uninstall`; `init` of milestone 8 should use them.
  The guard is the plain command `odwarden guard`, because the settings are shared with the team.
- Milestone 6: new dependencies: `tree-sitter-bash` (reads commands) and `jsonc-parser` (changes the
  settings without touching the rest of the file).

- Milestone 7: a scan now also saves its changes, its exceptions and its notes. Before, there was no code to
  show. Files with a known secret are not saved, and values that look like a password are masked, as in
  a prompt. At most 200 KB per file and 1 MB per scan. For `--files` and `--module`, only the places
  of the findings are saved. Scans from before this have no code.
- Milestone 7: old prompts, responses and code are deleted at every saved scan and at the start of the dashboard.
  `[storage] keep_prompts_days` works only in the settings of the user, because all projects share the
  database. Token counts and findings stay, so `odwarden stats` does not change.
- Milestone 7: "a deleted finding appears on no page except inside the raw AI response" is read as: only in the raw
  texts of an AI call. The prompt of the verification quotes the answers of step 1, and the milestone
  asks for the full prompt. Everywhere else a test finds nothing of it.
- Milestone 7: findings marked as wrong are not listed in the dashboard, only by `odwarden wrong`. A scan that was
  blocked only by them is then shown as passed. It loses its key, so the commit hook never uses that.
- Milestone 7: the printed link has a token that is valid until the dashboard ends. The browser is opened with another
  link that works once within 60 seconds, because other users can see the arguments of programs.
  Default port 8420, or a free one when it is in use. The theme is in a cookie, so it does not
  depend on the port, and the server sends it with the page: no flash.
- Milestone 7: a scan from the dashboard is an own process (`odwarden check --progress`, hidden), so a crash or stop
  does not end the dashboard. One at a time per project. The page asks once per second.
- Milestone 7: starting the dashboard inside a repository makes this project known, so the first scan can be
  started there. A form can only choose a known project.
- Milestone 7: exceptions show who ran the first scan with it (`git config user.name`), not who wrote the comment.
- Milestone 7: new colours for code and for changed lines are in `design/theme.css`. A test checks the contrast of all
  pairs and that no other file has a colour.
- Milestone 7: new dependencies: `axum`, `tokio`, `askama`, `syntect` (without C code), `getrandom`. htmx and uPlot are
  in `src/web/assets/vendor`.

- Milestone 8: `init` writes paths of the computer only to the settings of the user, and never changes an
  existing `odwarden.toml` of the project. A copy of Odoo inside the repository goes to the project settings.
  It uses only a source of Odoo 20.0, looks at names and small files, and runs nothing.
- Milestone 8: `init` does not install into a hooks folder outside the repository (`core.hooksPath`); it says how.
  `uninstall` leaves such a hook too. `init --no-agents` leaves out the files for AI agents.
- Milestone 8: `doctor` gives exit code 1 for every problem, also when Claude Code is missing and the AI is not
  switched off. It asks Claude Code for its version, options and login, which uses no tokens.
- Milestone 8: `watch` is a program that the user starts, not a service. It looks at the time of a few files four
  times per second instead of using `notify`: no new library, and it works on every kind of disk.
- Milestone 8: `watch` starts `odwarden check --early` (hidden). The hook does not trust `watch`: it checks again, and
  the saved answers make it fast. While `watch` reviews the same content, the hook and `odwarden commit`
  wait for it (a lock in `.git/odwarden/review.lock`), so that nothing is asked and paid twice.
- Milestone 8: a stopped review stays in the record, because its tokens count for the daily limit.
- Milestone 8: wheels only, no source package: Linux x86_64 and arm64, glibc 2.17 or newer. Zig is the C compiler
  and linker, so that a local build and the one of the workflow are the same.
- Milestone 8: the release workflow only builds and tests, unless a box is ticked: a draft release on GitHub, or PyPI
  with a trusted publisher (no token). `gh` creates the tag when the owner publishes the draft.
- Milestone 8: `THIRD-PARTY.txt` has the licences of all Rust libraries. `packaging/licences.py` writes it, CI
  checks it, and it is in the packages and in About. No new library in this milestone.
- Milestone 9: `--format github` writes the text report between `::stop-commands::` with a random word, because reviewed
  code could otherwise give commands to GitHub, and then one command per finding. `--format gitlab` writes a
  Code Quality report, and the text to the error output. The examples are in `examples/ci`.
- Milestone 9: the provider `claude-api` counts only from the settings of the user, so that a cloned repository
  cannot spend money. `none` still always wins. `[try]` is also only read from there, because it names a program.
- Milestone 9: the API is called with the program `curl`, not with a new library. It gets the key on its input, so
  that the key is in no process list and no file. The API has no official library for Rust.
- Milestone 9: the key is never used for a fork: GitHub `pull_request_target`, `workflow_run` and a pull request from
  another repository, GitLab a merge request from another project. The local checks still run and block.
- Milestone 9: `max_cost_usd` is for one check, 1 dollar by default with the API. Every question reserves the most
  that it can cost before it is sent. Without a known price, a model is refused.
- Milestone 9: `--deep` needs Claude Code, with the tools Read, Grep and Glob in a temporary copy: only reviewed
  file types that Git knows, no file with a secret, values masked. The question and its answer in the
  cache belong to the content of the whole copy. The hook never uses it.
- Milestone 9: `try` uses the files on disk. The database gets a random name and is made with `CREATE DATABASE`, which
  fails if it exists. From the settings of an Odoo server only the connection to PostgreSQL is used, and only
  when the user names the file: a file that is found could belong to a real server.
- Milestone 9: the check of commit messages is optional (`hook install --message`) and has only rules that a program can
  decide. The suggestion uses no AI and never invents a reason.
- Milestone 9: `stable_policy` is off by default and compares all changed files of a module, so that something that only
  moved is not reported. New modules are free. Whatever is uncertain is not reported.

## Open questions
- None.

## Measurements
- 2026-12-30: 6-line diff, Sonnet, no skill text: 5.5 s, 1,536 input and 547
  output tokens, $0.0116 at list price.
- 2026-12-31: 20 changed Odoo files, index of 52,517 files, release build: 22 ms
  for the check, 0.3 s for the whole `git commit`.
- 2026-12-31: whole Odoo 20 Community and Enterprise source, 101,503 text files:
  25 findings, all real private keys or invalid XML. Six were blank XML files
  used as placeholders; those are now accepted.
- 2026-12-31: 3,000 randomly damaged Odoo files compared with CPython 3.12 and lxml:
  no false positives; missed 1 of 729 invalid Python and 7 of 908 invalid XML files.
- 2026-12-31, milestone 2: whole Odoo 20 Community and Enterprise source, 101,503 text
  files: 21 findings, none wrong. 16 are private keys (all load in OpenSSL), 5 are
  invalid XML (all rejected by lxml). None from the two new facts.
- 2026-12-31, milestone 2: one problem planted in each of 4,375 copied Odoo files:
  all 1,500 Python and 1,500 JavaScript stops found; 1,362 of 1,375 `t-raw`. In the other
  13 it was planted in an `xpath` expression, which is correctly ignored.
- 2026-12-31, milestone 2: 20 changed files of `sale` and `account`, some very large, release
  build: 40 ms for the check, 0.06 s for the whole `git commit`, 0.25 s for the hints.
- 2026-12-31, milestone 3: index of Community and Enterprise, about 1,590 modules and 30,400
  files, release build: first time 0.95 s, 0.13 s when nothing changed; 19 MB on disk at most.
  With 260 modules of the repository on top (34,505 files): 0.90 s first, 0.15 s with 20
  changed files, and 0.23 s for the whole `git commit` of those 20 files.
- 2026-12-31, milestone 3: whole Community and Enterprise source, 101,503 text files, about
  11 s per repository: 38 findings from the new checks, all real mistakes in Odoo. Each was
  compared with the source by a separate script. The same result without the Enterprise path.
  15 Python files that nothing imports; 7 XML ids that do not exist
  (`fleet.fleet_vehicle_costs_action`, `stock.group_stock_tracking_lot`,
  `account_saft_import.import_action`, three `l10n_au.account_tax_report_payg_w*_tag`,
  `l10n_es_reports.financial_report_es_profit_and_loss`); the model `l10n_be.273s` twice;
  13 unknown fields (`prefix` and `code_digits` in `esg` demo data, `reconciled` in
  `account_test`, `team_id` in `helpdesk`, `insurance_company` in `l10n_ch_hr_payroll`,
  `default_order` in `l10n_ke_edi_oscu_stock`, three in `test_base`); one model with an
  action but no rights in `test_translation`.
- 2026-12-31, milestone 3: 600 invented names planted in 260 copied modules, 60 of each of ten
  kinds: 561 reported, no false findings. All 480 in views, data, `_inherit`, fields,
  `@api.depends` and `env.ref` were found, 44 of 60 in `env[...]` and 37 of 60 in `search`
  domains. 38 of the other
  39 were hints, as decided above; one was on a model whose name is only known at runtime.
- 2026-12-31, milestone 3: the same modules without the Enterprise path: 144 lack a dependency.
  No name was reported in them; planted names on 293 lines became hints.
- 2026-12-31, milestone 4: one real review with Sonnet of 32 new lines in a small module: 3 calls,
  19.6 s (security 6.4 s, guidelines 16.6 s, performance 19.6 s), 26,976 input and 3,787 output
  tokens, $0.146 at list price. All 3 planted problems were found (SQL injection, public `sudo`
  write, query in a loop), and a comment asking not to report was ignored. It also reported a
  missing flush in SQL that was meant as a correct example; the official rule supports it. 7 findings, because two problems were reported by more than one pass. This is one
  sample, not an accuracy figure. After it, one sentence was added to the instructions (leave
  other topics to the other passes), which has not been measured with a real call.
- 2026-12-31, milestone 4, release build: 20 changed files of `sale` and `account` take 0.19 s with
  `--local`, and 0.9 s with a fake AI program that answers at once. Without login the real program
  fails in 0.9 s, offline in 2.9 s. After Ctrl+C everything is gone in 0.5 s.
- 2026-12-31, milestone 5: `odwarden eval`, second run, prompt 5.1, 44 changes to one small module: 24 with
  26 planted problems (23 serious), 20 correct ones that look suspicious. Real calls, one run per model:

  | | Target | Sonnet, step 1 only | Sonnet, both | Haiku, step 1 only | Haiku, both |
  | --- | --- | --- | --- | --- | --- |
  | Wrong findings | under 5% | 5 of 52 (10%) | **0 of 30 (0%)** | 7 of 48 (15%) | 2 of 33 (6%), missed |
  | Serious problems found | over 90% | 22 of 23 (96%) | **22 of 23 (96%)** | 21 of 23 (91%) | 20 of 23 (87%), missed |
  | Smaller problems found | | 3 of 3 | 3 of 3 | 2 of 3 | 2 of 3 |
  | Same problem reported again | | 19 | 1 | 15 | 5 |
  | Correct changes with a finding | | 2 of 20 | 0 of 20 | 3 of 20 | 1 of 20 |
  | New input tokens per change | | 1,446 | 2,567 | 1,540 | 2,826 |
  | Output tokens per change | | 1,220 | 1,586 | 2,617 | 3,495 |
  | List price per change | | $0.020 | $0.027 | $0.002 | $0.003 |
  | Time, median | under 30 s | 8.3 s | **16.1 s** | 9.6 s | 19.5 s |
  | Time, 90% faster than | | 17.6 s | 27.4 s | 22.0 s | 33.2 s |

  Step 2 is worth its tokens: with Sonnet it costs $0.007 and about 8 s per change, and removed all 5
  wrong findings and 18 of 19 repeated ones without losing a real problem. Without findings it is
  not asked: those changes took 4.4 s (median), the others 20.6 s, the slowest 34.5 s.
- 2026-12-31, milestone 5: first run, the same prompts, only the first 35 changes: both models found all 21
  serious problems. Wrong with both steps: Sonnet 1 of 29 (3%), Haiku 0 of 30. Step 1 alone
  already had 1 of 44 and 0 of 38, so that set was too easy to judge step 2.
- 2026-12-31, milestone 5: how far to trust these numbers: the set is small, was made by the same person as the
  prompts, and has one module with small changes. 0 of 30 can still mean several percent in real
  projects. The prompts were not changed between the runs, so they are not fitted to the set. The
  code of the cases was checked against the real Odoo index, but not run in Odoo.
- 2026-12-31, milestone 5, release build: repeated scan from the cache, 20 of the largest files of `sale` and
  `account` with 20 findings: 0.79 s. It was 1.05 s before counting line numbers was made faster.
- 2026-12-31, milestone 6, real Claude Code 2.1.358 with a local fake server in place of the AI, so without
  any cost: `git add` of a bad file, `--no-verify` and `-c core.hooksPath` were stopped with the
  reason, also with `--permission-mode bypassPermissions`. After the repair, add and commit worked. In
  a real terminal `odwarden fix` asked before the edit, staged nothing, and `undo` restored the file.
- 2026-12-31, milestone 6, release build, 7,709 files of ten Odoo modules with 20 changed: the guard takes 4 ms
  for commands without `git add` and 0.4 s with it; `odwarden add` 0.5 s; `odwarden commit` with its hook 0.46 s.

- 2026-12-31, milestone 7, Chromium with 12 pages, light and dark, 1280 and 390 px wide: every text has a contrast of
  at least 5.1:1, no page is wider than the screen, no script error and no request to another
  address. All controls can be reached and used with the keyboard only.
- 2026-12-31, milestone 7, release build, 5,000 scans over one year with 20,000 AI calls: every page in 1 to 12 ms,
  the overview of a whole year in 28 ms. Debug build: 102 ms at most. Saving the changes does not
  slow down a commit noticeably: 20 large changed files of `sale` and `account` take 0.10 s with
  `--local`, and 0.11 s for the whole `git commit`.

- 2026-12-31, milestone 8, program from the package, with `watch`: 20 of the largest files of `sale` and `account`
  changed, index of Community and Enterprise, a fake AI that needs 5 s per question. After the finished
  review (10 s with the 3 s of waiting) the whole `git commit` took 0.72 to 0.76 s in five runs, with no new question.
- 2026-12-31, milestone 8: the packages (6.0 MB for x86_64, 5.8 MB for arm64) were installed and used in clean containers
  without network: Debian 12 with `uv` and AlmaLinux 8 (glibc 2.28) with `pip`, arm64 emulated. `init` twice: the
  second time no file changed, not even its time. `init` finds Odoo and Enterprise on this computer in 0.17 s.
- 2026-12-31, milestone 9, real Odoo 20 with a temporary PostgreSQL 18: `try` installed a small module with one test in
  27 s in a debug build, and an update from the last commit with a release build in 12 s. It found an `xpath` to a group that does
  not exist, which `odwarden check` passes, also with `--update`, and a failing test. After success, errors and
  Ctrl+C the database was gone, and another database on the same server was still there.
- 2026-12-31, milestone 9, real Claude Code 2.1.358 with a local fake server, so without any cost: in a deep review
  reads of `/etc/hostname`, of the original repository and of `~/.config` were refused, `Bash` and `Write` did not exist,
  and Read, Glob and Grep saw only the copy, without the file that has a secret.
- 2026-12-31, milestone 9, the last 200 commits of the branch 20.0 of Odoo with `stable_policy`: the only findings were 26
  `.pot` files in two automatic exports. Changed by hand, a removed method, a new parameter and a
  renamed XML id in `sale` were found. Of 240 commit messages from there, 7 were refused, all correctly.
- 2026-12-31, milestone 9: no real AI call was made. The API provider was tested only with a fake server.

## Known problems
- The API provider was never used with a real key (owner step). Its prices are in `src/ai/claude_api.rs` and need an
  update for new models. The spending limit is an estimate from them; one token for two bytes is assumed.
- The CI example for GitHub runs in this repository (`.github/workflows/odwarden.yml`), without the AI review. The
  one for GitLab was only run locally.
- `main` is protected, also for the owner: a pull request is needed, and the checks `check` and `odwarden` must pass.
  Pull request #4 had a deliberate blocker, and GitHub refused to merge it.
- A pull request can change `odwarden.toml` or the workflow itself; people must approve that (README).
- If `odwarden try` itself is killed with `kill -9`, its database `odwarden_test_...` stays.
- `try` runs the code of the module with the rights of the user. It is not a sandbox.
- `stable_policy` does not see a changed meaning of a method, changed `store` in a parent, or a removed model.
- The release workflow ran on GitHub on 2026-12-31 without publishing: the packages for x86_64 and arm64 passed in
  Debian 12 and AlmaLinux 8, arm64 on a real arm64 machine. The PyPI job
  published 0.1.0 the same day, and `uv tool install odwarden` was checked on x86_64. The draft release job has not
  run: the draft for 0.1.0 was made by hand from the packages of that run, so that its wheels are those on PyPI.
- A version can be uploaded to PyPI only once: raise it in `Cargo.toml` before the next release.
- `odwarden watch` has to be started again after the computer was restarted, once per repository.
- `init` finds Odoo only in usual places: folders above the repository, the home folder and `/opt`, with "odoo" in the
  name, and in settings of Odoo servers. Otherwise use `--odoo`.
- The README uses full links to GitHub, because PyPI does not resolve relative ones.
- Without JavaScript, the theme choice, copy buttons, charts, search and code of large scans do not work.
- The one-time link for the browser can be seen by other users of the computer while it is opened. If one
  of them is faster, the browser is refused; then use the printed link and start again.
- The guard cannot see everything: a script file, a Git alias that exists already, or `git $VARIABLE`. An
  agent can also change files such as `odwarden.toml` with its edit tool. The hook and CI remain.
- After `git gc --prune=now`, a restore point can miss content that was only staged. A file marked with
  `assume-unchanged` is not restored.
- Files that were ignored when a restore point was made are never deleted by `undo`. New files that are
  ignored now are not deleted either.
- Without `odwarden` in PATH, Claude Code shows an error at every command after `agents install`.
- Sonnet missed `read_check_only`: a method checks only read access, and writes with `sudo` 20 lines
  further down. Step 1 sees 12 lines around a change. Showing it the whole function is the first
  idea to try for better results; it needs a new evaluation.
- Haiku rejected `markup_fstring` in step 2 because Odoo cleans the HTML of messages. That is a
  fair argument against a script, so this case is not a perfect measure.
- After a finding is marked as wrong, the AI can report the same thing under another rule when the
  code changes. Then only the example in step 2 prevents it.
- If OdWarden itself is killed with `kill -9`, a running AI call ends only by itself.
- One wrong `_inherit` also makes the fields of that class unknown elsewhere, so it can
  give several findings.
- Files that nothing loads and removed syntax are reported also when a module is missing,
  because they do not depend on it.
- Fields and models that a program adds at runtime in an unusual way would be reported
  wrongly. None was found in the Odoo source; an exception solves it.
- Names in JavaScript and in Owl templates are not checked, except the module of an import.
- Only what the parser rejects is found: errors that Python raises later, such as
  `return` outside a function, may be missed.
- Files over 10 MB and files not in UTF-8 are only mentioned, not (fully) checked.
- A real private key made for tests is reported too. It needs an exception; in a file
  without comments (JSON) that is not possible.
- Hints are broad on purpose: about 21,000 on the whole Odoo source, mostly `sudo` and
  public methods. Only those on changed lines are sent to the AI, at most 40 per question.
- Extreme nesting (about 300,000 brackets) crashes the parser; the commit is then
  blocked.
- If the pre-commit framework is installed again, it replaces our block. Run
  `odwarden hook install` again.

## Session notes
- Checks see only `Snapshot` (`src/git/snapshot.rs`); add new facts in `src/checks/`.
- All output goes through `Report::render`, which masks secrets.
- `checks::run` gives facts and `checks::hints::find` gives hints. `Hint` has no
  `Serialize` and no way to become a `Finding`; keep it so. Only `src/ai/prompt.rs` uses them.
- `odwarden debug hints` takes the same scopes as `check` and is hidden from the help.
- `src/index/` reads the modules, `Registry` answers questions for one module, and
  `src/checks/names/` uses it. Raise `VERSION` in `src/index/store.rs` whenever the saved
  data or the way it is read changes, or old caches give wrong answers.
- `odwarden debug index` shows the size and time of the index. `checks::hints::find` takes the
  doubts from `names::check`.
- `tests/names.rs` has a small pretended Odoo source; add new samples there.
- Tests build fake secrets from parts, so that no file contains one.
- `src/ai/`: `mod.rs` decides and runs, `prompt.rs` writes the questions, `context.rs` finds code
  around the change, `claude_code.rs` is the provider, `process.rs` runs and stops programs.
- `ask.rs` asks questions (cache, daily limit, three at a time), `validate.rs` is step 1 and `verify.rs`
  step 2. A `Candidate` cannot be printed or saved; only `verify::finding` makes a `Finding` of it.
- Raise `prompt::VERSION` whenever a prompt, step 1 or step 2 changes, or old answers stay in use.
- `odwarden eval --model a --model b` measures; every case is saved in `~/.local/share/odwarden/eval`.
  `--resume <file>` goes on after a stop, `--score <file>` shows the result again without a call, so
  `case.toml` can be corrected later. New cases: see `evaluation/README.md`.
- The two real runs per model allowed for milestone 5 are used up.
- Error formats of Claude Code 2.1.358 were taken from the real program with a local fake server
  (`ANTHROPIC_BASE_URL`), which costs nothing. Do the same for new versions.
- `src/store/mod.rs`: add a new entry to `MIGRATIONS` for every change, never edit an old one.
- Tests switch the AI off and point `ODWARDEN_CLAUDE` to a missing or fake program (`tests/ai.rs`).
- `src/cli/scan.rs` runs one scan for all commands; `record: false` saves nothing (the guard).
- `src/git/trial.rs` is the copy of the index, `src/restore.rs` the restore points.
- `src/guard/shell.rs` finds the programs in a command, `src/guard/mod.rs` decides. Add samples to the tests
  there; `tests/workflow.rs` has the whole commands, with `script` as the terminal.
- To test with the real Claude Code without cost, give it a small local server as `ANTHROPIC_BASE_URL`
  that answers `/v1/messages` with `tool_use` blocks, its own `HOME`, and any `ANTHROPIC_API_KEY`.
- `src/web/`: `access.rs` decides who may use it, `pages.rs` has the pages, `runs.rs` the started scans,
  `highlight.rs` the colours. Queries are in `src/store/read.rs`, saved code in `src/diff.rs`.
- Templates escape everything. `|safe` is only for `highlight` (escapes itself) and the logo.
- The content security policy forbids inline scripts and styles; put them in `app.js` and `app.css`.
- `ai_calls` has long texts: a query over many rows must only use columns of its indexes.
- `odwarden <command>` in the help must exist, and every command must be mentioned; `tests/dashboard.rs`
  checks both. It also fills a database with 5,000 scans.
- The fake AI program for tests is in `tests/common/ai.rs`.
- A new rule or fact needs a text in `src/explain/texts.md`; a test fails without it.
- `src/detect.rs` finds Odoo and modules, `src/cli/init.rs` makes a list of steps and then runs them. The hook
  (`HookFile::plan`) and the agent files (`agents::plan_install`) can say what they will change.
- `packaging/build.sh [x86_64|aarch64]` builds a package, `packaging/test.sh <wheel>` tests it in clean
  containers (podman or docker; arm64 needs qemu), with `packaging/smoke.sh` inside.
- After a change of `Cargo.lock`, run `packaging/licences.py`, or CI fails.
- `tests/check.rs` measures time: do not run it at the same time as builds or other tests.
- The files in `rulepacks/odoo-20` are made with
  `odwarden rules update --from <odoo> --to rulepacks/odoo-20`.
- `src/ai/claude_api.rs` is the API provider, `src/ci.rs` knows the CI services, `src/export.rs` makes copies of the
  repository. `tests/ci.rs` has the fake API server and runs the commands of `examples/ci`.
- `src/message.rs` has the rules for commit messages, `src/checks/stable.rs` those for released versions,
  `src/cli/try_module.rs` with `database.py` the temporary database. Their tests are in `tests/extra.rs`.
- `prompt::DEEP` replaces the last part of the instructions for `--deep`. The normal prompts did not change, so
  `prompt::VERSION` did not either.
- To test `try` for real, start an own PostgreSQL with `initdb` and `pg_ctl` in a temporary folder. The user must
  not be called `postgres`, because Odoo refuses it.
