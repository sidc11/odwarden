# Progress

**Next: milestone 4**

| # | Milestone | Status |
| --- | --- | --- |
| 1 | [Commit guard](docs/milestones/01-commit-guard.md) | Done |
| 2 | [Fact checks and hints](docs/milestones/02-facts-and-hints.md) | Done |
| 3 | [Invented-code detector](docs/milestones/03-invented-code.md) | Done |
| 4 | [AI review](docs/milestones/04-ai-review.md) | Not started |
| 5 | [Confirmed findings only](docs/milestones/05-accuracy.md) | Not started |
| 6 | [Manual and AI-agent workflow](docs/milestones/06-workflow.md) | Not started |
| 7 | [Dashboard](docs/milestones/07-dashboard.md) | Not started |
| 8 | [Easy installation](docs/milestones/08-install.md) | Not started |
| 9 | [CI and deep checks](docs/milestones/09-ci-deep.md) | Not started |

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
- 2026-12-31: GitHub repository `sidc11/odwarden`, private until the owner
  decides to make it public.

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

## Open questions
- When to make the repository public.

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

## Known problems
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
  public methods. Milestone 4 should send only those on changed lines.
- Extreme nesting (about 300,000 brackets) crashes the parser; the commit is then
  blocked.
- If the pre-commit framework is installed again, it replaces our block. Run
  `odwarden hook install` again.

## Session notes
- Checks see only `Snapshot` (`src/git/snapshot.rs`); add new facts in `src/checks/`.
- All output goes through `Report::render`, which masks secrets.
- `checks::run` gives facts and `checks::hints::find` gives hints. `Hint` has no
  `Serialize` and no way to become a `Finding`; keep it so. `odwarden check` does not
  compute hints yet, milestone 4 should call `hints::find`. Their text is already masked.
- `odwarden debug hints` takes the same scopes as `check` and is hidden from the help.
- `src/index/` reads the modules, `Registry` answers questions for one module, and
  `src/checks/names/` uses it. Raise `VERSION` in `src/index/store.rs` whenever the saved
  data or the way it is read changes, or old caches give wrong answers.
- `odwarden debug index` shows the size and time of the index. `checks::hints::find` takes the
  doubts from `names::check`.
- `tests/names.rs` has a small pretended Odoo source; add new samples there.
- Tests build fake secrets from parts, so that no file contains one.
